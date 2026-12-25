//! Works out how fast Straightwire has to run to stay in step with a real device.

use std::collections::VecDeque;

use straightwire::driver::MAX_DEVIATION;

/// How long a position error takes to be worked off.
const SETTLE_SECONDS: f64 = 20.0;
const HISTORY_SECONDS: f64 = 64.0;
/// Readings jitter by tens of microseconds, which is a huge rate error over a
/// few milliseconds.
const SHORTEST_SECONDS: f64 = 1.0;

/// Readings from both clocks at the same host time.
#[derive(Debug, Clone, Copy)]
pub struct Reading {
    pub host_seconds: f64,
    pub source_frames: f64,
    pub cable_frames: f64,
}

/// A phase lock: match the source's measured rate, and lean slightly towards
/// closing whatever gap has built up since the lock began.
pub struct Follower {
    source_rate: f64,
    cable_rate: f64,
    readings: VecDeque<Reading>,
    origin: Option<Reading>,
}

pub enum Step {
    Locked { scalar: f64, error_seconds: f64 },
    Relocked,
    TooSoon,
}

impl Follower {
    pub fn new(source_rate: f64, cable_rate: f64) -> Self {
        Self { source_rate, cable_rate, readings: VecDeque::new(), origin: None }
    }

    pub fn step(&mut self, reading: Reading) -> Step {
        let (Some(origin), Some(last)) = (self.origin, self.readings.back()) else {
            return self.relock(reading);
        };
        let elapsed = reading.host_seconds - last.host_seconds;
        let source_jump = (reading.source_frames - last.source_frames) / self.source_rate - elapsed;
        let cable_jump = (reading.cable_frames - last.cable_frames) / self.cable_rate - elapsed;
        // A clock that restarted, or slept, is not where the last reading says.
        if elapsed <= 0.0 || source_jump.abs().max(cable_jump.abs()) > 0.002 + elapsed * MAX_DEVIATION {
            return self.relock(reading);
        }
        if elapsed < SHORTEST_SECONDS {
            return Step::TooSoon;
        }

        self.readings.push_back(reading);
        while self.readings.len() > 2 && reading.host_seconds - self.readings[1].host_seconds >= HISTORY_SECONDS {
            self.readings.pop_front();
        }
        let oldest = self.readings[0];
        let measured = (reading.source_frames - oldest.source_frames)
            / self.source_rate
            / (reading.host_seconds - oldest.host_seconds);
        let error_seconds = (reading.source_frames - origin.source_frames) / self.source_rate
            - (reading.cable_frames - origin.cable_frames) / self.cable_rate;
        let scalar = (measured + error_seconds / SETTLE_SECONDS).clamp(1.0 - MAX_DEVIATION, 1.0 + MAX_DEVIATION);
        Step::Locked { scalar, error_seconds }
    }

    fn relock(&mut self, reading: Reading) -> Step {
        self.readings.clear();
        self.readings.push_back(reading);
        self.origin = Some(reading);
        Step::Relocked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use straightwire::clock::Clock;
    use straightwire::driver::DEVICE_NAME;

    const TICKS: f64 = 24_000_000.0;

    /// Runs the follower against the driver's real clock for `seconds`, with a
    /// source that is `ppm` off and readings that jitter by up to 30 µs.
    fn run(ppm: f64, seconds: u32) -> (f64, f64) {
        let clock = Clock::new(0, TICKS / 48_000.0);
        let mut follower = Follower::new(48_000.0, 48_000.0);
        let mut worst_late = 0.0f64;
        let mut scalar = 1.0;
        for step in 0..seconds / 2 {
            let host = f64::from(step) * 2.0 + 1.0;
            let ticks = (host * TICKS) as u64;
            let jitter = (f64::from(step * 7919 % 61) - 30.0) * 1e-6;
            let (at, _) = clock.zero_timestamp(ticks);
            let reading = Reading {
                host_seconds: host,
                source_frames: (host + jitter) * 48_000.0 * (1.0 + ppm * 1e-6),
                cable_frames: at.sample as f64 + (ticks - at.host) as f64 / at.ticks_per_frame,
            };
            if let Step::Locked { scalar: next, error_seconds } = follower.step(reading) {
                clock.set_rate(ticks, TICKS / (48_000.0 * next));
                scalar = next;
                if host > 120.0 {
                    worst_late = worst_late.max(error_seconds.abs());
                }
            }
        }
        (scalar, worst_late)
    }

    #[test]
    fn stays_within_a_few_samples_for_a_whole_day() {
        for ppm in [-38.0, 120.0, 0.0] {
            let (scalar, worst) = run(ppm, 86_400);
            assert!((scalar - (1.0 + ppm * 1e-6)).abs() < 5e-6, "{DEVICE_NAME} at {ppm} ppm ended at {scalar}");
            assert!(worst < 100e-6, "{ppm} ppm drifted {worst} s");
        }
    }

    #[test]
    fn a_clock_that_restarts_is_locked_again_not_chased() {
        let mut follower = Follower::new(48_000.0, 48_000.0);
        let at =
            |host: f64, source: f64| Reading { host_seconds: host, source_frames: source, cable_frames: host * 48e3 };
        assert!(matches!(follower.step(at(0.0, 0.0)), Step::Relocked));
        assert!(matches!(follower.step(at(2.0, 96_000.0)), Step::Locked { .. }));
        assert!(matches!(follower.step(at(4.0, 500.0)), Step::Relocked));
        let Step::Locked { scalar, .. } = follower.step(at(6.0, 96_500.0)) else { panic!("did not lock") };
        assert!((scalar - 1.0).abs() < 1e-9);
    }
}
