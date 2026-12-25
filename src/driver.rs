//! The `AudioServerPlugIn` that coreaudiod loads.

use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, Ordering::*};
use std::sync::{LazyLock, Mutex, MutexGuard};

use crate::clock::{Clock, PERIOD_FRAMES};
use crate::ffi::*;
use crate::ring::{Frame, RING_FRAMES, Ring};

pub const DEVICE_UID: &str = "Straightwire_UID";
pub const DEVICE_NAME: &str = "Straightwire";
const BUNDLE_ID: &str = "dev.lucasbarake.straightwire";
const MANUFACTURER: &str = "Straightwire";

pub const RATES: [f64; 6] = [44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0];

/// Crystal oscillators stay well inside this. A larger correction means the
/// measurement was wrong, not the clock.
pub const MAX_DEVIATION: f64 = 500e-6;

const PLUGIN: ObjectId = 1;
const DEVICE: ObjectId = 2;
const INPUT: ObjectId = 3;
const OUTPUT: ObjectId = 4;

struct Config {
    clients: u32,
    nominal_rate: f64,
    /// The rate the device really runs at, over `nominal_rate`.
    rate_scalar: f64,
}

impl Config {
    fn ticks_per_frame(&self) -> f64 {
        host_ticks_per_second() / (self.nominal_rate * self.rate_scalar)
    }
}

struct Driver {
    host: AtomicPtr<HostInterface>,
    /// Never taken on the audio thread.
    config: Mutex<Config>,
    clock: Clock,
    ring: Ring,
}

static DRIVER: LazyLock<Driver> = LazyLock::new(|| {
    let config = Config { clients: 0, nominal_rate: 48_000.0, rate_scalar: 1.0 };
    Driver {
        host: AtomicPtr::new(std::ptr::null_mut()),
        clock: Clock::new(unsafe { mach_absolute_time() }, config.ticks_per_frame()),
        config: Mutex::new(config),
        ring: Ring::new(),
    }
});

impl Driver {
    fn config(&self) -> MutexGuard<'_, Config> {
        self.config.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// An app that switched the rate would restart the device for every other
    /// app too, so apps are only offered the rate it already has.
    fn accept_rate(&self, rate: f64) -> Result<(), OSStatus> {
        if self.config().nominal_rate == rate { Ok(()) } else { Err(error::UNSUPPORTED_FORMAT) }
    }

    /// Takes `nominal_rate rate_scalar` from the agent.
    fn set_clock(&self, text: &str) -> Result<(), OSStatus> {
        let (rate, scalar) = text.split_once(' ').ok_or(error::ILLEGAL)?;
        let rate: f64 = rate.parse().map_err(|_| error::ILLEGAL)?;
        let scalar: f64 = scalar.parse().map_err(|_| error::ILLEGAL)?;
        if !RATES.contains(&rate) {
            return Err(error::UNSUPPORTED_FORMAT);
        }
        self.set_rate_scalar(scalar)?;
        if self.accept_rate(rate).is_ok() {
            return Ok(());
        }
        // CoreAudio stops IO, calls `perform_configuration_change`, and starts it again.
        let host = unsafe { self.host.load(Acquire).as_ref() }.ok_or(error::ILLEGAL)?;
        match (host.request_configuration_change)(host, DEVICE, rate as u64, std::ptr::null_mut()) {
            0 => Ok(()),
            status => Err(status),
        }
    }

    fn set_rate_scalar(&self, scalar: f64) -> Result<(), OSStatus> {
        if !((1.0 - MAX_DEVIATION)..=(1.0 + MAX_DEVIATION)).contains(&scalar) {
            return Err(error::ILLEGAL);
        }
        let mut config = self.config();
        config.rate_scalar = scalar;
        if config.clients > 0 {
            self.clock.set_rate(unsafe { mach_absolute_time() }, config.ticks_per_frame());
        }
        Ok(())
    }
}

enum Value {
    U32(u32),
    F64(f64),
    Text(String),
    U32s(Vec<u32>),
    Ranges(Vec<ValueRange>),
    Format(StreamFormat),
    Formats(Vec<RangedFormat>),
    CustomProperties(Vec<CustomProperty>),
}

fn bytes_of<T: Copy>(items: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(items.as_ptr().cast(), size_of_val(items)) }
}

impl Value {
    fn with_bytes<R>(&self, f: impl FnOnce(&[u8]) -> R) -> R {
        match self {
            Value::U32(value) => f(bytes_of(&[*value])),
            Value::F64(value) => f(bytes_of(&[*value])),
            Value::Text(text) => f(bytes_of(&[cfstring(text)])),
            Value::Format(format) => f(bytes_of(&[*format])),
            Value::U32s(items) => f(bytes_of(items)),
            Value::Ranges(items) => f(bytes_of(items)),
            Value::Formats(items) => f(bytes_of(items)),
            Value::CustomProperties(items) => f(bytes_of(items)),
        }
    }

    fn size(&self) -> usize {
        match self {
            Value::Text(_) => size_of::<CFStringRef>(),
            other => other.with_bytes(<[u8]>::len),
        }
    }

    /// How much of the value goes into `capacity` bytes. A list may be cut
    /// short between elements, anything else must fit whole.
    fn fitting(&self, capacity: usize) -> Option<usize> {
        let element = match self {
            Value::U32s(_) => size_of::<u32>(),
            Value::Ranges(_) => size_of::<ValueRange>(),
            Value::Formats(_) => size_of::<RangedFormat>(),
            Value::CustomProperties(_) => size_of::<CustomProperty>(),
            _ => return (self.size() <= capacity).then(|| self.size()),
        };
        Some(self.size().min(capacity / element * element))
    }
}

fn plugin_property(address: &PropertyAddress, qualifier: Option<&str>) -> Option<Value> {
    use selector::*;
    Some(match address.selector {
        BASE_CLASS => Value::U32(class::OBJECT),
        CLASS => Value::U32(class::PLUGIN),
        OWNER => Value::U32(0),
        MANUFACTURER => Value::Text(self::MANUFACTURER.into()),
        BUNDLE_ID => Value::Text(self::BUNDLE_ID.into()),
        RESOURCE_BUNDLE => Value::Text(String::new()),
        OWNED_OBJECTS | DEVICES => Value::U32s(vec![DEVICE]),
        BOXES | CLOCK_DEVICES => Value::U32s(vec![]),
        UID_TO_DEVICE => Value::U32(if qualifier == Some(DEVICE_UID) { DEVICE } else { 0 }),
        UID_TO_BOX | UID_TO_CLOCK_DEVICE => Value::U32(0),
        _ => return None,
    })
}

fn device_property(address: &PropertyAddress) -> Option<Value> {
    use selector::*;
    let driver = &*DRIVER;
    let streams = || match address.scope {
        scope::INPUT => vec![INPUT],
        scope::OUTPUT => vec![OUTPUT],
        _ => vec![INPUT, OUTPUT],
    };
    Some(match address.selector {
        BASE_CLASS => Value::U32(class::OBJECT),
        CLASS => Value::U32(class::DEVICE),
        OWNER => Value::U32(PLUGIN),
        NAME => Value::Text(DEVICE_NAME.into()),
        MANUFACTURER => Value::Text(self::MANUFACTURER.into()),
        UID => Value::Text(DEVICE_UID.into()),
        MODEL_UID => Value::Text("Straightwire_ModelUID".into()),
        OWNED_OBJECTS | STREAMS => Value::U32s(streams()),
        CONTROL_LIST => Value::U32s(vec![]),
        RELATED_DEVICES => Value::U32s(vec![DEVICE]),
        // WhatsApp, for one, leaves devices that say they are virtual out of its
        // list and falls back to the hardware microphone.
        TRANSPORT => Value::U32(TRANSPORT_USB),
        CLOCK_DOMAIN | LATENCY | SAFETY_OFFSET | IS_HIDDEN => Value::U32(0),
        IS_ALIVE | CLOCK_IS_STABLE | CAN_BE_DEFAULT => Value::U32(1),
        CAN_BE_SYSTEM_DEFAULT => Value::U32(0),
        IS_RUNNING => Value::U32((driver.config().clients > 0).into()),
        NOMINAL_RATE => Value::F64(driver.config().nominal_rate),
        AVAILABLE_RATES => {
            let rate = driver.config().nominal_rate;
            Value::Ranges(vec![ValueRange { minimum: rate, maximum: rate }])
        }
        STEREO_CHANNELS if address.scope != scope::GLOBAL => Value::U32s(vec![1, 2]),
        // An AudioChannelLayout that is only a tag still has room for one
        // channel description, which is 20 bytes.
        CHANNEL_LAYOUT if address.scope != scope::GLOBAL => Value::U32s(vec![LAYOUT_TAG_STEREO, 0, 0, 0, 0, 0, 0, 0]),
        ZERO_TIMESTAMP_PERIOD => Value::U32(PERIOD_FRAMES as u32),
        CLOCK_ALGORITHM => Value::U32(CLOCK_ALGORITHM_RAW),
        CUSTOM_PROPERTIES => Value::CustomProperties(
            [STRAIGHTWIRE_CLOCK, STRAIGHTWIRE_STATS]
                .map(|selector| CustomProperty { selector, data_type: CUSTOM_TYPE_CFSTRING, qualifier_type: 0 })
                .into(),
        ),
        STRAIGHTWIRE_CLOCK => {
            let (at, seed) = driver.clock.zero_timestamp(unsafe { mach_absolute_time() });
            Value::Text(format!("{seed} {} {} {}", at.sample, at.host, at.ticks_per_frame))
        }
        STRAIGHTWIRE_STATS => {
            let stats = driver.ring.stats();
            Value::Text(format!(
                "{} {} {} {} {}",
                stats.frames_written, stats.frames_read, stats.short_reads, stats.write_gaps, stats.late_writes
            ))
        }
        _ => return None,
    })
}

fn stream_property(stream: ObjectId, address: &PropertyAddress) -> Option<Value> {
    use selector::*;
    let is_input = stream == INPUT;
    Some(match address.selector {
        BASE_CLASS => Value::U32(class::OBJECT),
        CLASS => Value::U32(class::STREAM),
        OWNER => Value::U32(DEVICE),
        OWNED_OBJECTS => Value::U32s(vec![]),
        STREAM_IS_ACTIVE | STARTING_CHANNEL => Value::U32(1),
        DIRECTION => Value::U32(is_input.into()),
        TERMINAL_TYPE => Value::U32(if is_input { TERMINAL_MICROPHONE } else { TERMINAL_LINE }),
        LATENCY => Value::U32(0),
        VIRTUAL_FORMAT | PHYSICAL_FORMAT => Value::Format(StreamFormat::stereo_float(DRIVER.config().nominal_rate)),
        VIRTUAL_FORMATS | PHYSICAL_FORMATS => {
            let rate = DRIVER.config().nominal_rate;
            Value::Formats(vec![RangedFormat {
                format: StreamFormat::stereo_float(rate),
                range: ValueRange { minimum: rate, maximum: rate },
            }])
        }
        _ => return None,
    })
}

fn property(object: ObjectId, address: &PropertyAddress, qualifier: Option<&str>) -> Result<Value, OSStatus> {
    match object {
        PLUGIN => plugin_property(address, qualifier),
        DEVICE => device_property(address),
        INPUT | OUTPUT => stream_property(object, address),
        _ => return Err(error::BAD_OBJECT),
    }
    .ok_or(error::UNKNOWN_PROPERTY)
}

fn is_settable(object: ObjectId, address: &PropertyAddress) -> bool {
    matches!(
        (object, address.selector),
        (DEVICE, selector::NOMINAL_RATE | selector::STRAIGHTWIRE_CLOCK)
            | (INPUT | OUTPUT, selector::VIRTUAL_FORMAT | selector::PHYSICAL_FORMAT)
    )
}

/// Any app can reach every property, but only the agent, which runs as `nobody`,
/// may steer a clock that all apps share.
fn may_set_clock(client: i32) -> bool {
    const ROOT: u32 = 0;
    const NOBODY: u32 = -2i32 as u32;
    client > 0 && matches!(process_user(client), Some(ROOT | NOBODY))
}

fn status(result: Result<(), OSStatus>) -> OSStatus {
    result.err().unwrap_or(0)
}

unsafe fn read<T: Copy>(size: u32, data: *const c_void) -> Result<T, OSStatus> {
    if data.is_null() || (size as usize) < size_of::<T>() {
        return Err(error::BAD_SIZE);
    }
    Ok(data.cast::<T>().read_unaligned())
}

unsafe extern "C" fn has_property(_: DriverRef, object: ObjectId, _: i32, address: *const PropertyAddress) -> u8 {
    property(object, &*address, None).is_ok().into()
}

unsafe extern "C" fn is_property_settable(
    _: DriverRef,
    object: ObjectId,
    _: i32,
    address: *const PropertyAddress,
    out: *mut u8,
) -> OSStatus {
    status(property(object, &*address, None).map(|_| *out = is_settable(object, &*address).into()))
}

unsafe extern "C" fn get_property_data_size(
    _: DriverRef,
    object: ObjectId,
    _: i32,
    address: *const PropertyAddress,
    _: u32,
    _: *const c_void,
    out: *mut u32,
) -> OSStatus {
    status(property(object, &*address, None).map(|value| *out = value.size() as u32))
}

unsafe extern "C" fn get_property_data(
    _: DriverRef,
    object: ObjectId,
    _: i32,
    address: *const PropertyAddress,
    qualifier_size: u32,
    qualifier: *const c_void,
    capacity: u32,
    written: *mut u32,
    data: *mut c_void,
) -> OSStatus {
    let address = &*address;
    let qualifier = match address.selector {
        selector::UID_TO_DEVICE => read::<CFStringRef>(qualifier_size, qualifier).ok().and_then(|q| string_from_cf(q)),
        _ => None,
    };
    status(property(object, address, qualifier.as_deref()).and_then(|value| {
        let length = value.fitting(capacity as usize).ok_or(error::BAD_SIZE)?;
        value.with_bytes(|bytes| std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast(), length));
        *written = length as u32;
        Ok(())
    }))
}

unsafe extern "C" fn set_property_data(
    _: DriverRef,
    object: ObjectId,
    client: i32,
    address: *const PropertyAddress,
    _: u32,
    _: *const c_void,
    size: u32,
    data: *const c_void,
) -> OSStatus {
    let address = &*address;
    status(property(object, address, None).and_then(|_| {
        if !is_settable(object, address) {
            return Err(error::UNSUPPORTED);
        }
        match address.selector {
            selector::NOMINAL_RATE => DRIVER.accept_rate(read(size, data)?),
            selector::STRAIGHTWIRE_CLOCK if !may_set_clock(client) => Err(error::ILLEGAL),
            selector::STRAIGHTWIRE_CLOCK => DRIVER.set_clock(&string_from_cf(read(size, data)?).ok_or(error::ILLEGAL)?),
            _ => {
                let format: StreamFormat = read(size, data)?;
                if format != StreamFormat::stereo_float(format.sample_rate) {
                    return Err(error::UNSUPPORTED_FORMAT);
                }
                DRIVER.accept_rate(format.sample_rate)
            }
        }
    }))
}

unsafe extern "C" fn query_interface(driver: DriverRef, uuid: Uuid, out: *mut *const c_void) -> i32 {
    const E_NOINTERFACE: i32 = 0x8000_0004_u32 as i32;
    if uuid == IUNKNOWN || uuid == DRIVER_INTERFACE {
        *out = driver.cast();
        0
    } else {
        *out = std::ptr::null();
        E_NOINTERFACE
    }
}

/// The driver lives as long as the process that loaded it, so references are not counted.
extern "C" fn retain(_: DriverRef) -> u32 {
    1
}

extern "C" fn initialize(_: DriverRef, host: HostRef) -> OSStatus {
    DRIVER.host.store(host.cast_mut(), Release);
    0
}

extern "C" fn create_device(_: DriverRef, _: *const c_void, _: *const c_void, _: *mut ObjectId) -> OSStatus {
    error::UNSUPPORTED
}

extern "C" fn destroy_device(_: DriverRef, _: ObjectId) -> OSStatus {
    error::UNSUPPORTED
}

extern "C" fn device_client(_: DriverRef, device: ObjectId, _: *const c_void) -> OSStatus {
    if device == DEVICE { 0 } else { error::BAD_OBJECT }
}

extern "C" fn perform_configuration_change(_: DriverRef, device: ObjectId, rate: u64, _: *mut c_void) -> OSStatus {
    if device != DEVICE {
        return error::BAD_OBJECT;
    }
    let rate = rate as f64;
    if !RATES.contains(&rate) {
        return error::UNSUPPORTED_FORMAT;
    }
    DRIVER.config().nominal_rate = rate;
    0
}

extern "C" fn abort_configuration_change(_: DriverRef, device: ObjectId, _: u64, _: *mut c_void) -> OSStatus {
    if device == DEVICE { 0 } else { error::BAD_OBJECT }
}

extern "C" fn start_io(_: DriverRef, device: ObjectId, _: u32) -> OSStatus {
    if device != DEVICE {
        return error::BAD_OBJECT;
    }
    let mut config = DRIVER.config();
    if config.clients == 0 {
        DRIVER.ring.reset();
        DRIVER.clock.start(unsafe { mach_absolute_time() }, config.ticks_per_frame());
    }
    config.clients += 1;
    0
}

extern "C" fn stop_io(_: DriverRef, device: ObjectId, _: u32) -> OSStatus {
    if device != DEVICE {
        return error::BAD_OBJECT;
    }
    let mut config = DRIVER.config();
    if config.clients == 0 {
        return error::ILLEGAL;
    }
    config.clients -= 1;
    0
}

unsafe extern "C" fn get_zero_timestamp(
    _: DriverRef,
    device: ObjectId,
    _: u32,
    sample_time: *mut f64,
    host_time: *mut u64,
    seed: *mut u64,
) -> OSStatus {
    if device != DEVICE {
        return error::BAD_OBJECT;
    }
    let (at, timeline) = DRIVER.clock.zero_timestamp(mach_absolute_time());
    *sample_time = at.sample as f64;
    *host_time = at.host;
    *seed = timeline;
    0
}

unsafe extern "C" fn will_do_io_operation(
    _: DriverRef,
    device: ObjectId,
    _: u32,
    operation: u32,
    will_do: *mut u8,
    in_place: *mut u8,
) -> OSStatus {
    if device != DEVICE {
        return error::BAD_OBJECT;
    }
    *will_do = matches!(operation, OPERATION_READ_INPUT | OPERATION_WRITE_MIX).into();
    *in_place = 1;
    0
}

extern "C" fn io_operation_boundary(
    _: DriverRef,
    device: ObjectId,
    _: u32,
    _: u32,
    _: u32,
    _: *const CycleInfo,
) -> OSStatus {
    if device == DEVICE { 0 } else { error::BAD_OBJECT }
}

unsafe extern "C" fn do_io_operation(
    _: DriverRef,
    device: ObjectId,
    stream: ObjectId,
    _: u32,
    operation: u32,
    frames: u32,
    cycle: *const CycleInfo,
    buffer: *mut c_void,
    _: *mut c_void,
) -> OSStatus {
    if device != DEVICE {
        return error::BAD_OBJECT;
    }
    if i64::from(frames) > RING_FRAMES {
        return error::BAD_SIZE;
    }
    let frames = std::slice::from_raw_parts_mut(buffer.cast::<Frame>(), frames as usize);
    match (stream, operation) {
        (INPUT, OPERATION_READ_INPUT) => DRIVER.ring.read((*cycle).input_time.sample_time.round() as i64, frames),
        (OUTPUT, OPERATION_WRITE_MIX) => DRIVER.ring.write((*cycle).output_time.sample_time.round() as i64, frames),
        _ => return error::UNSUPPORTED,
    }
    0
}

static INTERFACE: DriverInterface = DriverInterface {
    reserved: std::ptr::null(),
    query_interface,
    add_ref: retain,
    release: retain,
    initialize,
    create_device,
    destroy_device,
    add_device_client: device_client,
    remove_device_client: device_client,
    perform_configuration_change,
    abort_configuration_change,
    has_property,
    is_property_settable,
    get_property_data_size,
    get_property_data,
    set_property_data,
    start_io,
    stop_io,
    get_zero_timestamp,
    will_do_io_operation,
    begin_io_operation: io_operation_boundary,
    do_io_operation,
    end_io_operation: io_operation_boundary,
};

struct Interface(*const DriverInterface);
unsafe impl Sync for Interface {}
static INTERFACE_REF: Interface = Interface(&INTERFACE);

/// The factory named in the bundle's `Info.plist`.
///
/// # Safety
/// `plugin_type` must be a valid `CFUUID`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Straightwire_Create(_: *const c_void, plugin_type: CFTypeRef) -> DriverRef {
    if !is_uuid(plugin_type, PLUGIN_TYPE) {
        return std::ptr::null();
    }
    LazyLock::force(&DRIVER);
    (&raw const INTERFACE_REF.0).cast()
}
