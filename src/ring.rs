//! The audio path: one writer, any number of readers, no locks.

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering::*, fence};

pub const RING_FRAMES: i64 = 32768;
const MASK: i64 = RING_FRAMES - 1;
const EMPTY: i64 = i64::MIN;

pub type Frame = [f32; 2];

fn pack(frame: Frame) -> u64 {
    u64::from(frame[0].to_bits()) | u64::from(frame[1].to_bits()) << 32
}

fn unpack(bits: u64) -> Frame {
    [f32::from_bits(bits as u32), f32::from_bits((bits >> 32) as u32)]
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub frames_written: u64,
    pub frames_read: u64,
    /// Reads that found only the first part of their block written.
    pub short_reads: u64,
    /// Times the writer skipped ahead and left frames that were never written.
    pub write_gaps: u64,
    /// Blocks written after a reader had already played silence in their place.
    pub late_writes: u64,
}

#[derive(Default)]
struct Counters {
    frames_written: AtomicU64,
    frames_read: AtomicU64,
    short_reads: AtomicU64,
    write_gaps: AtomicU64,
    late_writes: AtomicU64,
}

pub struct Ring {
    slots: Box<[AtomicU64]>,
    /// Frames in `valid_from..write_end` hold what the writer put there, or
    /// silence where it skipped.
    valid_from: AtomicI64,
    write_end: AtomicI64,
    /// Where `write_end` will be once the write in progress finishes. Slots up
    /// to here may already have been reused.
    claimed_end: AtomicI64,
    /// The furthest any reader has got.
    read_end: AtomicI64,
    counters: Counters,
}

impl Default for Ring {
    fn default() -> Self {
        Self::new()
    }
}

impl Ring {
    pub fn new() -> Self {
        Self {
            slots: (0..RING_FRAMES).map(|_| AtomicU64::new(0)).collect(),
            valid_from: AtomicI64::new(EMPTY),
            write_end: AtomicI64::new(EMPTY),
            claimed_end: AtomicI64::new(EMPTY),
            read_end: AtomicI64::new(EMPTY),
            counters: Counters::default(),
        }
    }

    /// The slots for `len` frames from `start`, in two parts where the ring wraps.
    fn slots(&self, start: i64, len: usize) -> (&[AtomicU64], &[AtomicU64]) {
        let (before, after) = self.slots.split_at((start & MASK) as usize);
        let first = len.min(after.len());
        (&after[..first], &before[..len - first])
    }

    /// Forgets all audio. Sample times start over when IO restarts, so anything
    /// left from the previous run would otherwise look current.
    pub fn reset(&self) {
        self.write_end.store(EMPTY, Release);
        self.valid_from.store(EMPTY, Release);
        self.claimed_end.store(EMPTY, Release);
        self.read_end.store(EMPTY, Release);
        // Also gives a new ring its memory pages, so the audio thread does not
        // stop to fault them in.
        self.slots.iter().for_each(|slot| slot.store(0, Relaxed));
    }

    /// `frames` must not be longer than the ring.
    pub fn write(&self, start: i64, frames: &[Frame]) {
        let end = start + frames.len() as i64;
        let previous_end = self.write_end.load(Relaxed);
        self.claimed_end.store(end.max(previous_end), Relaxed);
        fence(Release);

        if previous_end == EMPTY || start - previous_end >= RING_FRAMES {
            self.valid_from.store(start, Release);
        } else if start > previous_end {
            let (first, second) = self.slots(previous_end, (start - previous_end) as usize);
            first.iter().chain(second).for_each(|slot| slot.store(0, Relaxed));
            self.counters.write_gaps.fetch_add(1, Relaxed);
        }

        let (first, second) = self.slots(start, frames.len());
        let (head, tail) = frames.split_at(first.len());
        for (slots, frames) in [(first, head), (second, tail)] {
            for (slot, frame) in slots.iter().zip(frames) {
                slot.store(pack(*frame), Relaxed);
            }
        }
        if start < self.read_end.load(Relaxed) {
            self.counters.late_writes.fetch_add(1, Relaxed);
        }
        if end > previous_end {
            self.write_end.store(end, Release);
        }
        self.counters.frames_written.fetch_add(frames.len() as u64, Relaxed);
    }

    /// Fills `out` with every frame that was written, and silence only where
    /// one was not. `out` must not be longer than the ring.
    pub fn read(&self, start: i64, out: &mut [Frame]) {
        let end = start + out.len() as i64;
        let write_end = self.write_end.load(Acquire);
        let from = self.valid_from.load(Acquire).clamp(start, end);
        let to = write_end.clamp(from, end);
        let index = |frame: i64| (frame - start) as usize;

        out[..index(from)].fill([0.0; 2]);
        out[index(to)..].fill([0.0; 2]);
        let written = &mut out[index(from)..index(to)];
        let (first, second) = self.slots(from, written.len());
        let (head, tail) = written.split_at_mut(first.len());
        for (slots, frames) in [(first, head), (second, tail)] {
            for (slot, frame) in slots.iter().zip(frames) {
                *frame = unpack(slot.load(Relaxed));
            }
        }

        // The writer may have lapped this read while it was copying.
        fence(Acquire);
        let lapped = self.claimed_end.load(Relaxed).saturating_sub(RING_FRAMES).clamp(start, end);
        out[..index(lapped)].fill([0.0; 2]);

        self.read_end.fetch_max(end, Relaxed);
        if start < write_end && write_end < end {
            self.counters.short_reads.fetch_add(1, Relaxed);
        }
        self.counters.frames_read.fetch_add(out.len() as u64, Relaxed);
    }

    pub fn stats(&self) -> Stats {
        Stats {
            frames_written: self.counters.frames_written.load(Relaxed),
            frames_read: self.counters.frames_read.load(Relaxed),
            short_reads: self.counters.short_reads.load(Relaxed),
            write_gaps: self.counters.write_gaps.load(Relaxed),
            late_writes: self.counters.late_writes.load(Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(range: std::ops::Range<i64>) -> Vec<Frame> {
        range.map(|n| [n as f32 + 0.25, -(n as f32) - 0.5]).collect()
    }

    fn read(ring: &Ring, start: i64, len: usize) -> Vec<Frame> {
        let mut out = vec![[f32::NAN; 2]; len];
        ring.read(start, &mut out);
        out
    }

    #[test]
    fn audio_survives_bit_for_bit_across_the_wrap() {
        let ring = Ring::new();
        let odd = [[f32::from_bits(1), -0.0], [f32::from_bits(0x7fc0_1234), 1.0e30]];
        for block in 0..400 {
            ring.write(block * 480, &tone(block * 480..(block + 1) * 480));
            assert_eq!(read(&ring, block * 480, 480), tone(block * 480..(block + 1) * 480));
        }
        ring.write(192_000, &odd);
        let bits = |f: &[Frame]| f.iter().map(|f| f.map(f32::to_bits)).collect::<Vec<_>>();
        assert_eq!(bits(&read(&ring, 192_000, 2)), bits(&odd));
    }

    #[test]
    fn a_short_writer_loses_only_the_missing_frames() {
        let ring = Ring::new();
        ring.write(0, &tone(0..500));
        let out = read(&ring, 0, 512);
        assert_eq!(out[..500], tone(0..500));
        assert!(out[500..].iter().all(|f| *f == [0.0; 2]));
        assert_eq!(ring.stats().short_reads, 1);

        ring.write(500, &tone(500..1000));
        assert_eq!(read(&ring, 400, 512), tone(400..912));
    }

    #[test]
    fn a_block_that_comes_after_it_was_read_is_counted() {
        let ring = Ring::new();
        ring.write(0, &tone(0..512));
        read(&ring, 0, 512);
        assert_eq!(ring.stats().late_writes, 0);
        read(&ring, 512, 512);
        ring.write(512, &tone(512..1024));
        assert_eq!(ring.stats().late_writes, 1);
        ring.write(1024, &tone(1024..1536));
        assert_eq!(ring.stats().late_writes, 1);
        ring.reset();
        ring.write(0, &tone(0..512));
        assert_eq!(ring.stats().late_writes, 1);
    }

    #[test]
    fn silence_follows_when_the_writer_stops() {
        let ring = Ring::new();
        ring.write(0, &tone(0..RING_FRAMES));
        for block in 0..200 {
            let out = read(&ring, RING_FRAMES + block * 512, 512);
            assert!(out.iter().all(|f| *f == [0.0; 2]));
        }
    }

    #[test]
    fn nothing_from_an_earlier_run_is_heard_after_a_restart() {
        let ring = Ring::new();
        ring.write(0, &tone(0..RING_FRAMES));
        ring.reset();
        assert!(read(&ring, 0, 512).iter().all(|f| *f == [0.0; 2]));
        ring.write(1024, &tone(1024..1536));
        let out = read(&ring, 512, 1024);
        assert!(out[..512].iter().all(|f| *f == [0.0; 2]));
        assert_eq!(out[512..], tone(1024..1536));
    }

    #[test]
    fn frames_the_writer_skipped_are_silent_not_old() {
        let ring = Ring::new();
        ring.write(0, &tone(0..RING_FRAMES));
        ring.write(RING_FRAMES + 100, &tone(0..100));
        let out = read(&ring, RING_FRAMES, 200);
        assert!(out[..100].iter().all(|f| *f == [0.0; 2]));
        assert_eq!(out[100..], tone(0..100));

        ring.write(5 * RING_FRAMES, &tone(0..100));
        assert!(read(&ring, 5 * RING_FRAMES - 512, 512).iter().all(|f| *f == [0.0; 2]));
    }

    #[test]
    fn a_concurrent_reader_sees_the_right_frame_or_silence() {
        let ring = Ring::new();
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            for behind in [64, 512, RING_FRAMES - 300] {
                let (ring, done) = (&ring, &done);
                scope.spawn(move || {
                    let mut out = vec![[0.0; 2]; 256];
                    while !done.load(Relaxed) {
                        let seen = ring.write_end.load(Acquire).max(0);
                        let start = seen - behind;
                        ring.read(start, &mut out);
                        fence(Acquire);
                        let kept = (ring.claimed_end.load(Relaxed).saturating_sub(RING_FRAMES)).max(0)..seen;
                        for (n, frame) in (start..).zip(&out) {
                            let expected = [(n & 0xffff) as f32 + 1.0, -((n & 0xffff) as f32)];
                            assert!(*frame == expected || (!kept.contains(&n) && *frame == [0.0; 2]), "{n}: {frame:?}");
                        }
                    }
                });
            }
            for block in 0..200_000i64 {
                let start = block * 128;
                let frames: Vec<Frame> =
                    (start..start + 128).map(|n| [(n & 0xffff) as f32 + 1.0, -((n & 0xffff) as f32)]).collect();
                ring.write(start, &frames);
            }
            done.store(true, Relaxed);
        });
    }
}
