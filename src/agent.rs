//! Runs as a system service without privileges. Does nothing until CoreAudio
//! reports a change, except while Straightwire is in use, when it compares two
//! clocks every two seconds.

use std::error::Error;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use straightwire::driver::DEVICE_UID;
use straightwire::ffi::*;

use crate::follow::{Follower, Reading, Step};
use crate::hal::{self, RunningClock, Watch};

const COMPARE_EVERY: Duration = Duration::from_secs(2);
/// Longer than any device takes to deliver its first buffer.
const CLOCK_LOST_AFTER: Duration = Duration::from_secs(6);

pub struct Options {
    /// The UID of the device whose clock is followed.
    pub follow: String,
    pub default_input: bool,
}

struct Cable {
    device: ObjectId,
    _running: Watch,
}

struct Following {
    clock: RunningClock,
    last_read: Instant,
    source: ObjectId,
    rates: (f64, f64),
    seed: u64,
    follower: Follower,
    locked: bool,
}

struct Agent {
    options: Options,
    changed: Sender<()>,
    cable: Option<Cable>,
    following: Option<Following>,
}

pub fn run(options: Options) -> Result<(), Box<dyn Error>> {
    let (changed, changes) = channel();
    // coreaudiod forgets every listener when it restarts. launchd starts the
    // agent again with fresh ones.
    let (restarted, restarts) = channel();
    let _restart = Watch::new(hal::SYSTEM, selector::SERVICE_RESTARTED, restarted)?;
    std::thread::spawn(move || {
        if restarts.recv().is_ok() {
            eprintln!("coreaudiod restarted");
            std::process::exit(0);
        }
    });
    let _devices = Watch::new(hal::SYSTEM, selector::DEVICES, changed.clone())?;
    let _input = Watch::new(hal::SYSTEM, selector::DEFAULT_INPUT, changed.clone())?;

    let mut agent = Agent { options, changed, cable: None, following: None };
    let mut last_error = None;
    loop {
        let error = agent.update().err().map(|error| error.to_string());
        if error.is_some() {
            agent.following = None;
        }
        if error != last_error
            && let Some(error) = &error
        {
            eprintln!("{error}");
        }
        let tick = agent.following.is_some() || error.is_some();
        // Starting the clock again always succeeds at first, so only a lock shows
        // that the last failure is over.
        if error.is_some() || agent.following.as_ref().is_none_or(|f| f.locked) {
            last_error = error;
        }
        wait(&changes, tick);
    }
}

fn wait(changes: &Receiver<()>, tick: bool) {
    if tick {
        let _ = changes.recv_timeout(COMPARE_EVERY);
    } else {
        changes.recv().expect("the agent keeps a sender");
    }
    while changes.try_recv().is_ok() {}
}

impl Agent {
    fn update(&mut self) -> Result<(), Box<dyn Error>> {
        let found = hal::find(DEVICE_UID)?;
        if self.cable.as_ref().map(|cable| cable.device) != found {
            self.following = None;
            self.cable = match found {
                Some(device) => Some(Cable {
                    device,
                    _running: Watch::new(device, selector::IS_RUNNING_SOMEWHERE, self.changed.clone())?,
                }),
                None => None,
            };
        }
        let Some(device) = found else { return Ok(()) };

        if self.options.default_input && hal::default_input()? != device {
            hal::set_default_input(device)?;
            eprintln!("made Straightwire the default input again");
        }

        let source = hal::find(&self.options.follow)?;
        match source {
            Some(source) if hal::number(device, selector::IS_RUNNING_SOMEWHERE)? != 0 => self.follow(device, source),
            _ => {
                self.following = None;
                Ok(())
            }
        }
    }

    fn follow(&mut self, device: ObjectId, source: ObjectId) -> Result<(), Box<dyn Error>> {
        let rates = (hal::nominal_rate(source)?, hal::nominal_rate(device)?);
        if rates.0 != rates.1 {
            hal::set_text(device, selector::STRAIGHTWIRE_CLOCK, &format!("{} 1", rates.0))?;
            eprintln!("changing from {} Hz to {} Hz", rates.1, rates.0);
        }
        let timeline = hal::text(device, selector::STRAIGHTWIRE_CLOCK)?;
        let mut fields = timeline.split(' ');
        let mut field = || fields.next().ok_or("unreadable Straightwire clock");
        let seed: u64 = field()?.parse()?;
        let sample: f64 = field()?.parse()?;
        let host: u64 = field()?.parse()?;
        let ticks_per_frame: f64 = field()?.parse()?;

        let current = self.following.take().filter(|f| f.source == source && f.rates == rates && f.seed == seed);
        let mut following = match current {
            Some(following) => following,
            None => Following {
                clock: RunningClock::start(source)?,
                last_read: Instant::now(),
                source,
                rates,
                seed,
                follower: Follower::new(rates.0, rates.1),
                locked: false,
            },
        };
        // The source's clock cannot be read until its first buffer has gone by.
        let time = following.clock.now();
        if let Err(error) = time
            && following.last_read.elapsed() >= CLOCK_LOST_AFTER
        {
            return Err(format!("{} stopped reporting its clock: {error}", self.options.follow).into());
        }
        if let Ok((source_frames, now)) = time {
            following.last_read = Instant::now();
            let reading = Reading {
                host_seconds: now as f64 / host_ticks_per_second(),
                source_frames,
                cable_frames: sample + (now as f64 - host as f64) / ticks_per_frame,
            };
            match following.follower.step(reading) {
                Step::Locked { scalar, error_seconds } => {
                    hal::set_text(device, selector::STRAIGHTWIRE_CLOCK, &format!("{} {scalar}", rates.0))?;
                    if !following.locked {
                        following.locked = true;
                        eprintln!("following {}", self.options.follow);
                    }
                    if std::env::var_os("STRAIGHTWIRE_TRACE").is_some() {
                        eprintln!("{:+.2} ppm, {:+.1} us apart", (scalar - 1.0) * 1e6, error_seconds * 1e6);
                    }
                }
                Step::TooSoon => {}
                Step::Relocked => following.locked = false,
            }
        }
        self.following = Some(following);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake;
    use std::thread::sleep;

    fn agent() -> (Agent, Receiver<()>) {
        let (changed, changes) = channel();
        let options = Options { follow: fake::SOURCE_UID.into(), default_input: true };
        (Agent { options, changed, cable: None, following: None }, changes)
    }

    #[test]
    fn a_source_clock_that_stops_is_started_again() {
        let _alone = fake::reset();
        let (mut agent, _changes) = agent();
        agent.update().unwrap();
        fake::with(|f| f.stopped = true);
        let failed = (0..6).any(|_| {
            sleep(COMPARE_EVERY);
            agent.update().is_err()
        });
        assert!(failed, "the clock was unreadable for 12 s and nothing was reported");
        agent.following = None;
        agent.update().unwrap();
        assert_eq!(fake::with(|f| f.starts), 2, "the clock was never started again");
        assert_eq!(fake::with(|f| f.scalars.len()), 0);
    }

    #[test]
    fn a_device_change_just_after_locking_does_not_push_a_wild_rate() {
        let _alone = fake::reset();
        let (mut agent, _changes) = agent();
        agent.update().unwrap();
        fake::with(|f| f.source_offset_seconds = 30e-6);
        // Any change to the device list or the default input runs an update.
        sleep(Duration::from_millis(10));
        agent.update().unwrap();
        let wild = fake::with(|f| f.scalars.iter().copied().find(|s| (s - 1.0).abs() > 100e-6));
        assert_eq!(wild, None);
        sleep(COMPARE_EVERY);
        agent.update().unwrap();
        assert!(fake::with(|f| f.scalars.last().is_some_and(|s| (s - 1.0).abs() < 100e-6)));
    }

    /// Runs the whole agent for 20 s in its own process and returns its log.
    fn log_of(case: &str) -> Vec<String> {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "agent::tests::agent_process", "--ignored", "--nocapture"])
            .env("STRAIGHTWIRE_TEST_CASE", case)
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stderr).unwrap().lines().map(str::to_owned).collect()
    }

    #[test]
    #[ignore = "started by the log tests"]
    fn agent_process() {
        let case = std::env::var("STRAIGHTWIRE_TEST_CASE").unwrap();
        fake::with(|f| {
            f.stopped = case == "unreadable";
            f.refuses_clock = case == "refused";
        });
        std::thread::spawn(|| run(Options { follow: fake::SOURCE_UID.into(), default_input: false }).unwrap());
        sleep(Duration::from_secs(20));
    }

    #[test]
    fn a_failure_that_lasts_is_logged_once() {
        std::thread::scope(|scope| {
            for (case, message) in
                [("unreadable", "source stopped reporting its clock"), ("refused", "CoreAudio error 'nope'")]
            {
                scope.spawn(move || {
                    let log = log_of(case);
                    assert_eq!(log.iter().filter(|line| line.contains(message)).count(), 1, "{case}: {log:#?}");
                    assert!(!log.iter().any(|line| line.starts_with("following")), "{case}: {log:#?}");
                });
            }
            assert_eq!(log_of("healthy"), ["following source"]);
        });
    }
}
