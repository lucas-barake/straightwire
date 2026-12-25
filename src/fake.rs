//! Stands in for the CoreAudio framework in unit tests.
#![allow(non_snake_case, clippy::missing_safety_doc)]

use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard};

use straightwire::driver::DEVICE_UID;
use straightwire::ffi::*;

pub const SOURCE_UID: &str = "source";
const SOURCE: u32 = 10;
const CABLE: u32 = 20;
const NOT_RUNNING: OSStatus = fourcc(b"stop") as OSStatus;

pub struct Fake {
    pub stopped: bool,
    pub refuses_clock: bool,
    pub starts: u32,
    pub source_offset_seconds: f64,
    pub scalars: Vec<f64>,
}

const FRESH: Fake =
    Fake { stopped: false, refuses_clock: false, starts: 0, source_offset_seconds: 0.0, scalars: vec![] };
static FAKE: Mutex<Fake> = Mutex::new(FRESH);
static ALONE: Mutex<()> = Mutex::new(());

pub fn with<R>(f: impl FnOnce(&mut Fake) -> R) -> R {
    f(&mut FAKE.lock().unwrap_or_else(|p| p.into_inner()))
}

pub fn reset() -> MutexGuard<'static, ()> {
    let alone = ALONE.lock().unwrap_or_else(|p| p.into_inner());
    with(|f| *f = FRESH);
    alone
}

fn bytes(object: u32, address: &PropertyAddress) -> Option<Vec<u8>> {
    let text = |t: &str| Some((cfstring(t) as usize).to_ne_bytes().to_vec());
    match (object, address.selector) {
        (1, selector::DEVICES) => Some([SOURCE, CABLE].map(u32::to_ne_bytes).concat()),
        (1, selector::DEFAULT_INPUT) => Some(CABLE.to_ne_bytes().to_vec()),
        (SOURCE, selector::UID) => text(SOURCE_UID),
        (CABLE, selector::UID) => text(DEVICE_UID),
        (_, selector::IS_RUNNING_SOMEWHERE) => Some(1u32.to_ne_bytes().to_vec()),
        (_, selector::NOMINAL_RATE) => Some(48_000f64.to_ne_bytes().to_vec()),
        (_, selector::STREAMS) => Some(vec![0; 4]),
        (_, selector::STREAM_USAGE) => Some([0u32, 0, 1, 1].map(u32::to_ne_bytes).concat()),
        (CABLE, selector::STRAIGHTWIRE_CLOCK) => {
            let now = unsafe { mach_absolute_time() };
            let tpf = host_ticks_per_second() / 48_000.0;
            text(&format!("1 {} {now} {tpf}", now as f64 / tpf))
        }
        _ => None,
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn AudioObjectGetPropertyDataSize(
    o: u32,
    a: *const PropertyAddress,
    _: u32,
    _: *const c_void,
    size: *mut u32,
) -> OSStatus {
    match bytes(o, &*a) {
        Some(b) => {
            *size = b.len() as u32;
            0
        }
        None => error::UNKNOWN_PROPERTY,
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn AudioObjectGetPropertyData(
    o: u32,
    a: *const PropertyAddress,
    _: u32,
    _: *const c_void,
    size: *mut u32,
    data: *mut c_void,
) -> OSStatus {
    let Some(b) = bytes(o, &*a) else { return error::UNKNOWN_PROPERTY };
    std::ptr::copy_nonoverlapping(b.as_ptr(), data.cast(), b.len().min(*size as usize));
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn AudioObjectSetPropertyData(
    o: u32,
    a: *const PropertyAddress,
    _: u32,
    _: *const c_void,
    _: u32,
    data: *const c_void,
) -> OSStatus {
    if (o, (*a).selector) == (CABLE, selector::STRAIGHTWIRE_CLOCK) {
        if with(|f| f.refuses_clock) {
            return error::ILLEGAL;
        }
        let text = string_from_cf(*data.cast::<CFStringRef>()).unwrap();
        with(|f| f.scalars.push(text.split(' ').nth(1).unwrap().parse().unwrap()));
    }
    0
}

#[unsafe(no_mangle)]
extern "C" fn AudioObjectAddPropertyListener(_: u32, _: *const c_void, _: *const c_void, _: *mut c_void) -> OSStatus {
    0
}
#[unsafe(no_mangle)]
extern "C" fn AudioObjectRemovePropertyListener(
    _: u32,
    _: *const c_void,
    _: *const c_void,
    _: *mut c_void,
) -> OSStatus {
    0
}
#[unsafe(no_mangle)]
unsafe extern "C" fn AudioDeviceCreateIOProcID(
    _: u32,
    _: *const c_void,
    _: *mut c_void,
    id: *mut *const c_void,
) -> OSStatus {
    *id = std::ptr::dangling::<c_void>();
    0
}
#[unsafe(no_mangle)]
extern "C" fn AudioDeviceDestroyIOProcID(_: u32, _: *const c_void) -> OSStatus {
    0
}
#[unsafe(no_mangle)]
extern "C" fn AudioDeviceStart(_: u32, _: *const c_void) -> OSStatus {
    with(|f| f.starts += 1);
    0
}
#[unsafe(no_mangle)]
extern "C" fn AudioDeviceStop(_: u32, _: *const c_void) -> OSStatus {
    0
}
#[unsafe(no_mangle)]
unsafe extern "C" fn AudioDeviceGetCurrentTime(_: u32, time: *mut TimeStamp) -> OSStatus {
    with(|f| {
        if f.stopped {
            return NOT_RUNNING;
        }
        let now = mach_absolute_time();
        (*time).host_time = now;
        (*time).sample_time = (now as f64 / host_ticks_per_second() + f.source_offset_seconds) * 48_000.0;
        0
    })
}
