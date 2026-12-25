//! The device's timeline: which sample is playing at a given host time.
//!
//! It is a function of the current time over a published pair of segments, so a
//! late or skipped call never puts it behind. A new rate takes over at the next
//! period boundary, which keeps every timestamp already handed out true.

use std::sync::atomic::{AtomicU64, Ordering::*, fence};

pub const PERIOD_FRAMES: u64 = 16384;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    pub sample: u64,
    pub host: u64,
    pub ticks_per_frame: f64,
}

impl Segment {
    fn period_ticks(&self) -> f64 {
        self.ticks_per_frame * PERIOD_FRAMES as f64
    }

    /// The last period boundary at or before `now`.
    fn boundary(&self, now: u64) -> Segment {
        let mut periods = (now.saturating_sub(self.host) as f64 / self.period_ticks()) as u64;
        if self.nth(periods).host > now {
            periods = periods.saturating_sub(1);
        }
        self.nth(periods)
    }

    fn nth(&self, periods: u64) -> Segment {
        Segment {
            sample: self.sample + periods * PERIOD_FRAMES,
            host: self.host + (periods as f64 * self.period_ticks()).round() as u64,
            ticks_per_frame: self.ticks_per_frame,
        }
    }
}

#[derive(Default)]
struct Slot {
    words: [AtomicU64; 7],
}

const SLOTS: u64 = 4;

/// Readers never wait: a slot is complete before `state` points at it, and is
/// not reused until three newer versions exist.
pub struct Clock {
    slots: [Slot; SLOTS as usize],
    /// The version in the upper half, and in the lower half the last period any
    /// reader was given. In one word, so a rate change cannot be published over
    /// a period handed out while its thread was off the CPU.
    state: AtomicU64,
}

fn version(state: u64) -> u64 {
    state >> 32
}

fn given(state: u64) -> u64 {
    state & 0xffff_ffff
}

#[derive(Debug, Clone, Copy)]
struct Timeline {
    current: Segment,
    next: Segment,
    seed: u64,
}

impl Timeline {
    fn at(&self, now: u64) -> Segment {
        if now >= self.next.host { self.next } else { self.current }
    }
}

impl Clock {
    pub fn new(now: u64, ticks_per_frame: f64) -> Self {
        let clock = Self { slots: Default::default(), state: AtomicU64::new(0) };
        clock.start(now, ticks_per_frame);
        clock
    }

    fn load(&self) -> (u64, Timeline) {
        loop {
            let state = self.state.load(Acquire);
            let words = self.slots[(version(state) % SLOTS) as usize].words.each_ref().map(|w| w.load(Relaxed));
            fence(Acquire);
            if version(self.state.load(Relaxed)) == version(state) {
                let [seed, sample, host, tpf, next_sample, next_host, next_tpf] = words;
                let timeline = Timeline {
                    current: Segment { sample, host, ticks_per_frame: f64::from_bits(tpf) },
                    next: Segment { sample: next_sample, host: next_host, ticks_per_frame: f64::from_bits(next_tpf) },
                    seed,
                };
                return (state, timeline);
            }
        }
    }

    /// Fills the slot after `state`'s and returns the state that points at it.
    fn prepare(&self, state: u64, timeline: Timeline) -> u64 {
        let version = version(state) + 1;
        let Timeline { current, next, seed } = timeline;
        let words = [
            seed,
            current.sample,
            current.host,
            current.ticks_per_frame.to_bits(),
            next.sample,
            next.host,
            next.ticks_per_frame.to_bits(),
        ];
        fence(Release);
        for (slot, word) in self.slots[(version % SLOTS) as usize].words.iter().zip(words) {
            slot.store(word, Relaxed);
        }
        version << 32
    }

    /// Starts a new timeline at sample zero. Callers must not run this or
    /// `set_rate` concurrently with each other.
    pub fn start(&self, now: u64, ticks_per_frame: f64) {
        let first = Segment { sample: 0, host: now, ticks_per_frame };
        let (state, timeline) = self.load();
        let state = self.prepare(state, Timeline { current: first, next: first, seed: timeline.seed + 1 });
        self.state.store(state, Release);
    }

    pub fn set_rate(&self, now: u64, ticks_per_frame: f64) {
        loop {
            let (state, timeline) = self.load();
            let latest = timeline.at(now).boundary(now).sample.max(given(state) * PERIOD_FRAMES);
            let (current, handover) = if latest >= timeline.next.sample {
                (timeline.next, timeline.next.nth((latest - timeline.next.sample) / PERIOD_FRAMES + 1))
            } else {
                (timeline.current, timeline.next)
            };
            let next = Segment { ticks_per_frame, ..handover };
            let new = self.prepare(state, Timeline { current, next, seed: timeline.seed }) | given(state);
            if self.state.compare_exchange(state, new, Release, Relaxed).is_ok() {
                return;
            }
        }
    }

    /// The latest period boundary and the timeline's seed.
    pub fn zero_timestamp(&self, now: u64) -> (Segment, u64) {
        loop {
            let (state, timeline) = self.load();
            let at = timeline.at(now).boundary(now);
            let period = at.sample / PERIOD_FRAMES;
            // Fails only when another thread moved the period or the rate on.
            if period <= given(state)
                || self.state.compare_exchange(state, version(state) << 32 | period, Release, Relaxed).is_ok()
            {
                return (at, timeline.seed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TPF: f64 = 500.0;
    const PERIOD: u64 = PERIOD_FRAMES * 500;

    #[test]
    fn a_long_stall_is_caught_up_in_one_call() {
        let clock = Clock::new(1_000, TPF);
        let (at, _) = clock.zero_timestamp(1_000 + 50 * PERIOD + 7);
        assert_eq!((at.sample, at.host), (50 * PERIOD_FRAMES, 1_000 + 50 * PERIOD));
    }

    #[test]
    fn a_new_rate_never_moves_a_timestamp_already_given() {
        let clock = Clock::new(0, TPF);
        let now = 3 * PERIOD + 10;
        let before = clock.zero_timestamp(now).0;
        clock.set_rate(now, TPF * 1.0001);
        clock.set_rate(now + 5, TPF * 1.0002);
        assert_eq!(clock.zero_timestamp(now).0, before);

        let (handover, _) = clock.zero_timestamp(4 * PERIOD);
        assert_eq!((handover.sample, handover.host), (4 * PERIOD_FRAMES, 4 * PERIOD));
        let (after, _) = clock.zero_timestamp(5 * PERIOD + PERIOD / 2);
        assert_eq!(after.host, 4 * PERIOD + (PERIOD as f64 * 1.0002).round() as u64);
    }

    #[test]
    fn time_only_moves_forward_while_the_rate_changes() {
        let clock = Clock::new(0, TPF);
        let (mut last, mut now) = (clock.zero_timestamp(0).0, 0);
        for step in 0..200_000u64 {
            now += 1 + step * 7919 % (PERIOD / 9);
            if step % 5 == 0 {
                clock.set_rate(now, TPF * (1.0 + ((step % 11) as f64 - 5.0) * 1e-4));
            }
            let (at, _) = clock.zero_timestamp(now);
            assert!(at.host <= now && at.host >= last.host && at.sample >= last.sample);
            assert!((now - at.host) as f64 <= PERIOD as f64 * 1.001);
            assert_eq!(at.sample % PERIOD_FRAMES, 0);
            last = at;
        }
    }

    #[test]
    fn a_rate_change_that_loses_the_cpu_never_changes_the_past() {
        for (pending, periods) in (2..200).flat_map(|periods| [(false, periods), (true, periods)]) {
            let clock = Clock::new(0, TPF);
            if pending {
                clock.set_rate(5, TPF * 0.99991);
            }
            let now = periods * PERIOD + 5;
            let given = clock.zero_timestamp(now).0;
            clock.set_rate(PERIOD - 1000, TPF * 1.0001);
            let again = clock.zero_timestamp(now).0;
            assert_eq!((again.sample, again.host), (given.sample, given.host));
        }
    }

    #[test]
    fn every_start_has_a_new_seed() {
        let clock = Clock::new(0, TPF);
        let first = clock.zero_timestamp(0).1;
        clock.start(PERIOD, TPF);
        let (at, second) = clock.zero_timestamp(PERIOD + 1);
        assert_ne!(first, second);
        assert_eq!(at.sample, 0);
    }

    #[test]
    fn a_reader_racing_a_publisher_gets_whole_timelines() {
        let clock = Clock::new(0, TPF);
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Relaxed) {
                    let (_, timeline) = clock.load();
                    assert_eq!(timeline.current.sample, timeline.seed - 1);
                    assert_eq!(timeline.current.host, timeline.seed - 1);
                    assert_eq!(timeline.next.sample, timeline.seed - 1);
                }
            });
            for seed in 2..2_000_000u64 {
                let at = Segment { sample: seed - 1, host: seed - 1, ticks_per_frame: TPF };
                let state = clock.prepare(clock.state.load(Relaxed), Timeline { current: at, next: at, seed });
                clock.state.store(state, Release);
            }
            done.store(true, Relaxed);
        });
    }
}
