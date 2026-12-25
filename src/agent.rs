//! Runs as a system service without privileges. Does nothing until CoreAudio
//! reports a change, except while Straightwire is in use, when it compares two
//! clocks every two seconds.

use std::error::Error;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use straightwire::driver::DEVICE_UID;
use straightwire::ffi::*;

use crate::follow::{Follower, Reading, Step};
use crate::hal::{self, RunningClock, Watch};

const COMPARE_EVERY: Duration = Duration::from_secs(2);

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
    source: ObjectId,
    rates: (f64, f64),
    seed: u64,
    follower: Follower,
}

struct Agent {
    options: Options,
    changed: Sender<()>,
    ticks_per_second: f64,
    cable: Option<Cable>,
    following: Option<Following>,
}

pub fn run(options: Options) -> Result<(), Box<dyn Error>> {
    let (changed, changes) = channel();
    let _devices = Watch::new(hal::SYSTEM, selector::DEVICES, changed.clone())?;
    let _input = Watch::new(hal::SYSTEM, selector::DEFAULT_INPUT, changed.clone())?;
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

    let mut agent = Agent { options, changed, ticks_per_second: host_ticks_per_second(), cable: None, following: None };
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
        last_error = error;
        if !wait(&changes, tick) {
            return Ok(());
        }
    }
}

fn wait(changes: &Receiver<()>, tick: bool) -> bool {
    let received = if tick {
        changes.recv_timeout(COMPARE_EVERY)
    } else {
        changes.recv().map_err(|_| RecvTimeoutError::Disconnected)
    };
    while changes.try_recv().is_ok() {}
    received != Err(RecvTimeoutError::Disconnected)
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
                source,
                rates,
                seed,
                follower: Follower::new(rates.0, rates.1),
            },
        };
        // The source's clock cannot be read until its first buffer has gone by.
        if let Ok((source_frames, now)) = following.clock.now() {
            let reading = Reading {
                host_seconds: now as f64 / self.ticks_per_second,
                source_frames,
                cable_frames: sample + (now as f64 - host as f64) / ticks_per_frame,
            };
            match following.follower.step(reading) {
                Step::Locked { scalar, error_seconds } => {
                    hal::set_text(device, selector::STRAIGHTWIRE_CLOCK, &format!("{} {scalar}", rates.0))?;
                    if std::env::var_os("STRAIGHTWIRE_TRACE").is_some() {
                        eprintln!("{:+.2} ppm, {:+.1} us apart", (scalar - 1.0) * 1e6, error_seconds * 1e6);
                    }
                }
                Step::Relocked => eprintln!("following {}", self.options.follow),
            }
        }
        self.following = Some(following);
        Ok(())
    }
}
