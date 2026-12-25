//! Plays a counter into a virtual device from one process and records it from
//! another, so every frame that is lost, repeated or altered on the way
//! through coreaudiod is counted.
//!
//! Recording needs microphone permission, so run it with `scripts/loopback.sh`.
//!
//!     loopback <device uid> <seconds> <buffer frames> <report file>

use std::ffi::c_void;
use std::process::{Child, Command, Stdio};
use std::ptr::null;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use straightwire::ffi::*;

type Callback = unsafe extern "C" fn(
    ObjectId,
    *const TimeStamp,
    *const BufferList,
    *const TimeStamp,
    *mut BufferList,
    *const TimeStamp,
    *mut c_void,
) -> OSStatus;

#[repr(C)]
struct BufferList {
    count: u32,
    buffer: Buffer,
}

#[repr(C)]
struct Buffer {
    channels: u32,
    bytes: u32,
    data: *mut [f32; 2],
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> OSStatus;
    fn AudioObjectSetPropertyData(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: u32,
        data: *const c_void,
    ) -> OSStatus;
    fn AudioDeviceCreateIOProcID(
        device: u32,
        callback: Callback,
        context: *mut c_void,
        id: *mut *const c_void,
    ) -> OSStatus;
    fn AudioDeviceStart(device: u32, id: *const c_void) -> OSStatus;
    fn AudioDeviceStop(device: u32, id: *const c_void) -> OSStatus;
}

const CYCLE: u64 = 1 << 20;

fn encode(n: u64) -> [f32; 2] {
    let value = (n % CYCLE + 1) as f32 / CYCLE as f32;
    [value, -value]
}

/// `None` for silence, `Some(None)` for a frame that was altered.
fn decode(frame: [f32; 2]) -> Option<Option<u64>> {
    if frame == [0.0; 2] {
        return None;
    }
    let n = (frame[0] * CYCLE as f32) as u64;
    Some((n >= 1 && encode(n - 1) == frame).then(|| n - 1))
}

static NEXT: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" fn play(
    _: ObjectId,
    _: *const TimeStamp,
    _: *const BufferList,
    _: *const TimeStamp,
    output: *mut BufferList,
    _: *const TimeStamp,
    _: *mut c_void,
) -> OSStatus {
    let output = &(*output).buffer;
    let frames = std::slice::from_raw_parts_mut(output.data, output.bytes as usize / 8);
    let first = NEXT.fetch_add(frames.len() as u64, Relaxed);
    for (n, frame) in (first..).zip(frames) {
        *frame = encode(n);
    }
    0
}

const WAITING: u64 = u64::MAX;
static EXPECTED: AtomicU64 = AtomicU64::new(WAITING);
static CORRECT: AtomicU64 = AtomicU64::new(0);
static SILENT: AtomicU64 = AtomicU64::new(0);
static ALTERED: AtomicU64 = AtomicU64::new(0);
static JUMPS: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" fn record(
    _: ObjectId,
    _: *const TimeStamp,
    input: *const BufferList,
    _: *const TimeStamp,
    _: *mut BufferList,
    _: *const TimeStamp,
    _: *mut c_void,
) -> OSStatus {
    let input = &(*input).buffer;
    let mut expected = EXPECTED.load(Relaxed);
    for frame in std::slice::from_raw_parts(input.data, input.bytes as usize / 8) {
        match decode(*frame) {
            None if expected == WAITING => {}
            None => _ = SILENT.fetch_add(1, Relaxed),
            Some(None) => _ = ALTERED.fetch_add(1, Relaxed),
            Some(Some(n)) => {
                if expected != WAITING && n != expected {
                    JUMPS.fetch_add(1, Relaxed);
                }
                CORRECT.fetch_add(1, Relaxed);
                expected = (n + 1) % CYCLE;
            }
        }
    }
    EXPECTED.store(expected, Relaxed);
    0
}

fn find(uid: &str) -> ObjectId {
    let uid = cfstring(uid);
    let (mut device, mut size) = (0u32, 4u32);
    let address = PropertyAddress::new(selector::UID_TO_DEVICE, scope::GLOBAL);
    let status = unsafe {
        AudioObjectGetPropertyData(1, &address, 8, (&raw const uid).cast(), &mut size, (&raw mut device).cast())
    };
    assert!(status == 0 && device != 0, "no such device");
    device
}

fn run(uid: &str, buffer: u32, callback: Callback, wait: impl FnOnce()) {
    let device = find(uid);
    let address = PropertyAddress::new(selector::BUFFER_FRAMES, scope::GLOBAL);
    unsafe {
        assert_eq!(AudioObjectSetPropertyData(device, &address, 0, null(), 4, (&raw const buffer).cast()), 0);
        let mut id = null();
        assert_eq!(AudioDeviceCreateIOProcID(device, callback, std::ptr::null_mut(), &mut id), 0);
        assert_eq!(AudioDeviceStart(device, id), 0);
        wait();
        AudioDeviceStop(device, id);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["play", uid, buffer] => run(uid, buffer.parse().unwrap(), play, || {
            // The recorder holds the other end, so this returns when it dies.
            _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        }),
        [uid, seconds, buffer, report] => {
            let length = Duration::from_secs(seconds.parse().unwrap());
            let mut player: Child = Command::new(std::env::current_exe().unwrap())
                .args(["play", uid, buffer])
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            std::thread::sleep(Duration::from_secs(1));
            run(uid, buffer.parse().unwrap(), record, || std::thread::sleep(length));
            player.kill().unwrap();
            player.wait().unwrap();
            let count = |counter: &AtomicU64| counter.load(Relaxed);
            let line = format!(
                "{uid} buffer {buffer}, {seconds} s: {} frames exact, {} silent, {} altered, {} jumps\n",
                count(&CORRECT),
                count(&SILENT),
                count(&ALTERED),
                count(&JUMPS)
            );
            std::fs::write(report, line).unwrap();
        }
        _ => panic!("usage: loopback <device uid> <seconds> <buffer frames> <report file>"),
    }
}
