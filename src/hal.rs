//! A thin client for CoreAudio's device API.

use std::ffi::c_void;
use std::ptr::null;
use std::sync::mpsc::Sender;

use straightwire::ffi::*;

pub const SYSTEM: ObjectId = 1;

type CallbackId = *const c_void;
type Callback = extern "C" fn(
    ObjectId,
    *const TimeStamp,
    *const c_void,
    *const TimeStamp,
    *mut c_void,
    *const TimeStamp,
    *mut c_void,
) -> OSStatus;
type Listener = extern "C" fn(ObjectId, u32, *const PropertyAddress, *mut c_void) -> OSStatus;

#[cfg_attr(not(test), link(name = "CoreAudio", kind = "framework"))]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: ObjectId,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> OSStatus;
    fn AudioObjectGetPropertyData(
        object: ObjectId,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> OSStatus;
    fn AudioObjectSetPropertyData(
        object: ObjectId,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: u32,
        data: *const c_void,
    ) -> OSStatus;
    fn AudioObjectAddPropertyListener(
        object: ObjectId,
        address: *const PropertyAddress,
        listener: Listener,
        context: *mut c_void,
    ) -> OSStatus;
    fn AudioObjectRemovePropertyListener(
        object: ObjectId,
        address: *const PropertyAddress,
        listener: Listener,
        context: *mut c_void,
    ) -> OSStatus;
    fn AudioDeviceCreateIOProcID(
        device: ObjectId,
        callback: Callback,
        context: *mut c_void,
        id: *mut CallbackId,
    ) -> OSStatus;
    fn AudioDeviceDestroyIOProcID(device: ObjectId, id: CallbackId) -> OSStatus;
    fn AudioDeviceStart(device: ObjectId, id: CallbackId) -> OSStatus;
    fn AudioDeviceStop(device: ObjectId, id: CallbackId) -> OSStatus;
    fn AudioDeviceGetCurrentTime(device: ObjectId, time: *mut TimeStamp) -> OSStatus;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error {
    status: OSStatus,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let code = self.status.to_be_bytes();
        match std::str::from_utf8(&code) {
            Ok(text) if text.chars().all(|c| c.is_ascii_graphic() || c == ' ') => {
                write!(f, "CoreAudio error '{text}'")
            }
            _ => write!(f, "CoreAudio error {}", self.status),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

fn check(status: OSStatus) -> Result<()> {
    if status == 0 { Ok(()) } else { Err(Error { status }) }
}

fn global(selector: u32) -> PropertyAddress {
    PropertyAddress::new(selector, scope::GLOBAL)
}

unsafe fn get<T: Copy>(object: ObjectId, address: PropertyAddress, mut value: T) -> Result<T> {
    let mut size = size_of::<T>() as u32;
    check(AudioObjectGetPropertyData(object, &address, 0, null(), &mut size, (&raw mut value).cast()))?;
    Ok(value)
}

pub fn text(object: ObjectId, selector: u32) -> Result<String> {
    unsafe {
        let value: CFStringRef = get(object, global(selector), null())?;
        let text = string_from_cf(value).unwrap_or_default();
        if !value.is_null() {
            release(value);
        }
        Ok(text)
    }
}

pub fn set_text(object: ObjectId, selector: u32, text: &str) -> Result<()> {
    let value = cfstring(text);
    let status = unsafe {
        AudioObjectSetPropertyData(
            object,
            &global(selector),
            0,
            null(),
            size_of::<CFStringRef>() as u32,
            (&raw const value).cast(),
        )
    };
    unsafe { release(value) };
    check(status)
}

pub fn number(object: ObjectId, selector: u32) -> Result<u32> {
    unsafe { get(object, global(selector), 0u32) }
}

pub fn nominal_rate(device: ObjectId) -> Result<f64> {
    unsafe { get(device, global(selector::NOMINAL_RATE), 0f64) }
}

pub fn devices() -> Result<Vec<ObjectId>> {
    let address = global(selector::DEVICES);
    let mut size = 0;
    unsafe {
        check(AudioObjectGetPropertyDataSize(SYSTEM, &address, 0, null(), &mut size))?;
        let mut devices = vec![0u32; size as usize / 4];
        check(AudioObjectGetPropertyData(SYSTEM, &address, 0, null(), &mut size, devices.as_mut_ptr().cast()))?;
        devices.truncate(size as usize / 4);
        Ok(devices)
    }
}

pub fn has_input(device: ObjectId) -> bool {
    has_streams(device, scope::INPUT)
}

fn has_streams(device: ObjectId, scope: u32) -> bool {
    let mut size = 0;
    let address = PropertyAddress::new(selector::STREAMS, scope);
    unsafe { AudioObjectGetPropertyDataSize(device, &address, 0, null(), &mut size) == 0 && size > 0 }
}

pub fn find(uid: &str) -> Result<Option<ObjectId>> {
    Ok(devices()?.into_iter().find(|device| text(*device, selector::UID).is_ok_and(|found| found == uid)))
}

pub fn set_default_input(device: ObjectId) -> Result<()> {
    let address = global(selector::DEFAULT_INPUT);
    check(unsafe { AudioObjectSetPropertyData(SYSTEM, &address, 0, null(), 4, (&raw const device).cast()) })
}

extern "C" fn notify(_: ObjectId, _: u32, _: *const PropertyAddress, context: *mut c_void) -> OSStatus {
    // The receiver only goes away when the process exits.
    let _ = unsafe { &*context.cast::<Sender<()>>() }.send(());
    0
}

/// Sends a message each time a property changes, until dropped.
pub struct Watch {
    object: ObjectId,
    address: PropertyAddress,
    sender: *mut Sender<()>,
}

impl Watch {
    pub fn new(object: ObjectId, selector: u32, sender: Sender<()>) -> Result<Self> {
        let watch = Watch { object, address: global(selector), sender: Box::into_raw(Box::new(sender)) };
        check(unsafe { AudioObjectAddPropertyListener(object, &watch.address, notify, watch.sender.cast()) })?;
        Ok(watch)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // CoreAudio may still be inside `notify` on another thread, so the
        // sender is left allocated. A watch ends only when a device goes away.
        unsafe { AudioObjectRemovePropertyListener(self.object, &self.address, notify, self.sender.cast()) };
    }
}

extern "C" fn ignore(
    _: ObjectId,
    _: *const TimeStamp,
    _: *const c_void,
    _: *const TimeStamp,
    _: *mut c_void,
    _: *const TimeStamp,
    _: *mut c_void,
) -> OSStatus {
    0
}

/// Keeps a device's clock readable without opening its microphone or its
/// output. A device started with its streams on makes macOS list this process
/// as using the microphone.
pub struct RunningClock {
    device: ObjectId,
    id: CallbackId,
}

impl RunningClock {
    pub fn start(device: ObjectId) -> Result<Self> {
        let frames_per_callback = 4096u32;
        let mut id = null();
        check(unsafe { AudioDeviceCreateIOProcID(device, ignore, std::ptr::null_mut(), &mut id) })?;
        let clock = Self { device, id };
        clock.switch_streams_off(scope::INPUT)?;
        clock.switch_streams_off(scope::OUTPUT)?;
        // Only makes the callback rarer, so a device that refuses is still usable.
        let _ = unsafe {
            AudioObjectSetPropertyData(
                device,
                &global(selector::BUFFER_FRAMES),
                0,
                null(),
                4,
                (&raw const frames_per_callback).cast(),
            )
        };
        check(unsafe { AudioDeviceStart(device, id) })?;
        Ok(clock)
    }

    fn switch_streams_off(&self, scope: u32) -> Result<()> {
        let address = PropertyAddress::new(selector::STREAM_USAGE, scope);
        let mut size = 0;
        if !has_streams(self.device, scope) {
            return Ok(());
        }
        check(unsafe { AudioObjectGetPropertyDataSize(self.device, &address, 0, null(), &mut size) })?;
        // An AudioHardwareIOProcStreamUsage: the callback, the number of
        // streams, then a 32-bit switch for each.
        let mut usage = vec![0u64; (size as usize).div_ceil(8).max(2)];
        usage[0] = self.id as u64;
        unsafe {
            check(AudioObjectGetPropertyData(self.device, &address, 0, null(), &mut size, usage.as_mut_ptr().cast()))?;
            let words = std::slice::from_raw_parts_mut(usage.as_mut_ptr().cast::<u32>(), usage.len() * 2);
            words[3..].fill(0);
            check(AudioObjectSetPropertyData(self.device, &address, 0, null(), size, usage.as_ptr().cast()))
        }
    }

    /// The device's sample position and the host time it was at.
    pub fn now(&self) -> Result<(f64, u64)> {
        let mut time = TimeStamp { flags: 3, ..Default::default() };
        check(unsafe { AudioDeviceGetCurrentTime(self.device, &mut time) })?;
        Ok((time.sample_time, time.host_time))
    }
}

impl Drop for RunningClock {
    fn drop(&mut self) {
        unsafe {
            AudioDeviceStop(self.device, self.id);
            AudioDeviceDestroyIOProcID(self.device, self.id);
        }
    }
}

pub fn default_input() -> Result<ObjectId> {
    number(SYSTEM, selector::DEFAULT_INPUT)
}
