//! A thin client for CoreAudio's device API.

use std::ffi::c_void;
use std::ptr::null;
use std::sync::mpsc::Sender;

use straightwire::ffi::*;

pub const SYSTEM: ObjectId = 1;

type Listener = extern "C" fn(ObjectId, u32, *const PropertyAddress, *mut c_void) -> OSStatus;

#[link(name = "CoreAudio", kind = "framework")]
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
    fn AudioDeviceStart(device: ObjectId, callback: *const c_void) -> OSStatus;
    fn AudioDeviceStop(device: ObjectId, callback: *const c_void) -> OSStatus;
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
    let mut size = 0;
    let address = PropertyAddress::new(selector::STREAMS, scope::INPUT);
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

/// Keeps a device's clock readable. No audio is captured or played, so this
/// needs no microphone permission.
pub struct RunningClock {
    device: ObjectId,
}

impl RunningClock {
    pub fn start(device: ObjectId) -> Result<Self> {
        check(unsafe { AudioDeviceStart(device, null()) })?;
        Ok(Self { device })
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
        unsafe { AudioDeviceStop(self.device, null()) };
    }
}

pub fn default_input() -> Result<ObjectId> {
    number(SYSTEM, selector::DEFAULT_INPUT)
}
