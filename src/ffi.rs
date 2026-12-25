//! The parts of CoreAudio and CoreFoundation used here, transcribed from the
//! macOS SDK headers `AudioServerPlugIn.h`, `AudioHardware*.h` and `CoreAudioBaseTypes.h`.

use std::ffi::{CStr, c_char, c_void};

pub type OSStatus = i32;
pub type ObjectId = u32;
pub type CFStringRef = *const c_void;
pub type CFTypeRef = *const c_void;

pub const fn fourcc(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

pub mod selector {
    use super::fourcc;
    pub const BASE_CLASS: u32 = fourcc(b"bcls");
    pub const CLASS: u32 = fourcc(b"clas");
    pub const OWNER: u32 = fourcc(b"stdv");
    pub const NAME: u32 = fourcc(b"lnam");
    pub const MANUFACTURER: u32 = fourcc(b"lmak");
    pub const OWNED_OBJECTS: u32 = fourcc(b"ownd");
    pub const CONTROL_LIST: u32 = fourcc(b"ctrl");
    pub const CUSTOM_PROPERTIES: u32 = fourcc(b"cust");
    pub const BUNDLE_ID: u32 = fourcc(b"piid");
    pub const DEVICES: u32 = fourcc(b"dev#");
    pub const UID_TO_DEVICE: u32 = fourcc(b"uidd");
    pub const BOXES: u32 = fourcc(b"box#");
    pub const UID_TO_BOX: u32 = fourcc(b"uidb");
    pub const CLOCK_DEVICES: u32 = fourcc(b"clk#");
    pub const UID_TO_CLOCK_DEVICE: u32 = fourcc(b"uidc");
    pub const RESOURCE_BUNDLE: u32 = fourcc(b"rsrc");
    pub const UID: u32 = fourcc(b"uid ");
    pub const MODEL_UID: u32 = fourcc(b"muid");
    pub const TRANSPORT: u32 = fourcc(b"tran");
    pub const RELATED_DEVICES: u32 = fourcc(b"akin");
    pub const CLOCK_DOMAIN: u32 = fourcc(b"clkd");
    pub const IS_ALIVE: u32 = fourcc(b"livn");
    pub const IS_RUNNING: u32 = fourcc(b"goin");
    pub const IS_RUNNING_SOMEWHERE: u32 = fourcc(b"gone");
    pub const CAN_BE_DEFAULT: u32 = fourcc(b"dflt");
    pub const CAN_BE_SYSTEM_DEFAULT: u32 = fourcc(b"sflt");
    pub const LATENCY: u32 = fourcc(b"ltnc");
    pub const STREAMS: u32 = fourcc(b"stm#");
    pub const SAFETY_OFFSET: u32 = fourcc(b"saft");
    pub const NOMINAL_RATE: u32 = fourcc(b"nsrt");
    pub const AVAILABLE_RATES: u32 = fourcc(b"nsr#");
    pub const IS_HIDDEN: u32 = fourcc(b"hidn");
    pub const STEREO_CHANNELS: u32 = fourcc(b"dch2");
    pub const CHANNEL_LAYOUT: u32 = fourcc(b"srnd");
    pub const ZERO_TIMESTAMP_PERIOD: u32 = fourcc(b"ring");
    pub const CLOCK_ALGORITHM: u32 = fourcc(b"clok");
    pub const CLOCK_IS_STABLE: u32 = fourcc(b"cstb");
    pub const STREAM_IS_ACTIVE: u32 = fourcc(b"sact");
    pub const DIRECTION: u32 = fourcc(b"sdir");
    pub const TERMINAL_TYPE: u32 = fourcc(b"term");
    pub const STARTING_CHANNEL: u32 = fourcc(b"schn");
    pub const VIRTUAL_FORMAT: u32 = fourcc(b"sfmt");
    pub const PHYSICAL_FORMAT: u32 = fourcc(b"pft ");
    pub const VIRTUAL_FORMATS: u32 = fourcc(b"sfma");
    pub const PHYSICAL_FORMATS: u32 = fourcc(b"pfta");
    pub const DEFAULT_INPUT: u32 = fourcc(b"dIn ");
    pub const BUFFER_FRAMES: u32 = fourcc(b"fsiz");
    pub const STREAM_USAGE: u32 = fourcc(b"suse");
    pub const SERVICE_RESTARTED: u32 = fourcc(b"srst");

    /// Straightwire's own. Reads as `seed sample host_time ticks_per_frame`;
    /// written as `nominal_rate scalar`, where scalar is the
    /// true rate over the nominal rate.
    pub const STRAIGHTWIRE_CLOCK: u32 = fourcc(b"swck");
    /// Straightwire's own. Reads as `frames_written frames_read short_reads write_gaps late_writes`.
    pub const STRAIGHTWIRE_STATS: u32 = fourcc(b"swst");
}

pub mod class {
    use super::fourcc;
    pub const OBJECT: u32 = fourcc(b"aobj");
    pub const PLUGIN: u32 = fourcc(b"aplg");
    pub const DEVICE: u32 = fourcc(b"adev");
    pub const STREAM: u32 = fourcc(b"astr");
}

pub mod scope {
    use super::fourcc;
    pub const GLOBAL: u32 = fourcc(b"glob");
    pub const INPUT: u32 = fourcc(b"inpt");
    pub const OUTPUT: u32 = fourcc(b"outp");
}

pub mod error {
    use super::{OSStatus, fourcc};
    pub const BAD_OBJECT: OSStatus = fourcc(b"!obj") as OSStatus;
    pub const UNKNOWN_PROPERTY: OSStatus = fourcc(b"who?") as OSStatus;
    pub const BAD_SIZE: OSStatus = fourcc(b"!siz") as OSStatus;
    pub const ILLEGAL: OSStatus = fourcc(b"nope") as OSStatus;
    pub const UNSUPPORTED: OSStatus = fourcc(b"unop") as OSStatus;
    pub const UNSUPPORTED_FORMAT: OSStatus = fourcc(b"!dat") as OSStatus;
}

pub const TRANSPORT_USB: u32 = fourcc(b"usb ");
pub const CLOCK_ALGORITHM_RAW: u32 = fourcc(b"raww");
pub const TERMINAL_MICROPHONE: u32 = fourcc(b"micr");
pub const TERMINAL_LINE: u32 = fourcc(b"line");
pub const CUSTOM_TYPE_CFSTRING: u32 = fourcc(b"cfst");
pub const OPERATION_READ_INPUT: u32 = fourcc(b"read");
pub const OPERATION_WRITE_MIX: u32 = fourcc(b"rite");
pub const LAYOUT_TAG_STEREO: u32 = 0x0065_0002;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PropertyAddress {
    pub selector: u32,
    pub scope: u32,
    pub element: u32,
}

impl PropertyAddress {
    pub const fn new(selector: u32, scope: u32) -> Self {
        Self { selector, scope, element: 0 }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StreamFormat {
    pub sample_rate: f64,
    pub format_id: u32,
    pub format_flags: u32,
    pub bytes_per_packet: u32,
    pub frames_per_packet: u32,
    pub bytes_per_frame: u32,
    pub channels_per_frame: u32,
    pub bits_per_channel: u32,
    pub reserved: u32,
}

impl StreamFormat {
    pub const fn stereo_float(sample_rate: f64) -> Self {
        Self {
            sample_rate,
            format_id: fourcc(b"lpcm"),
            format_flags: 9,
            bytes_per_packet: 8,
            frames_per_packet: 1,
            bytes_per_frame: 8,
            channels_per_frame: 2,
            bits_per_channel: 32,
            reserved: 0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ValueRange {
    pub minimum: f64,
    pub maximum: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RangedFormat {
    pub format: StreamFormat,
    pub range: ValueRange,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct CustomProperty {
    pub selector: u32,
    pub data_type: u32,
    pub qualifier_type: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct TimeStamp {
    pub sample_time: f64,
    pub host_time: u64,
    pub rate_scalar: f64,
    pub word_clock_time: u64,
    pub smpte: [u64; 3],
    pub flags: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CycleInfo {
    pub cycle: u64,
    pub nominal_buffer_frames: u32,
    pub current_time: TimeStamp,
    pub input_time: TimeStamp,
    pub output_time: TimeStamp,
    pub main_ticks_per_frame: f64,
    pub device_ticks_per_frame: f64,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Uuid(pub [u8; 16]);

pub const IUNKNOWN: Uuid = Uuid([0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const PLUGIN_TYPE: Uuid = Uuid(0x443ABAB8_E7B3_491A_B985_BEB9187030DB_u128.to_be_bytes());
pub const DRIVER_INTERFACE: Uuid = Uuid(0xEEA5773D_CC43_49F1_8E00_8F96E7D23B17_u128.to_be_bytes());

pub type HostRef = *const HostInterface;

#[repr(C)]
pub struct HostInterface {
    pub properties_changed: extern "C" fn(HostRef, ObjectId, u32, *const PropertyAddress) -> OSStatus,
    pub copy_from_storage: extern "C" fn(HostRef, CFStringRef, *mut CFTypeRef) -> OSStatus,
    pub write_to_storage: extern "C" fn(HostRef, CFStringRef, CFTypeRef) -> OSStatus,
    pub delete_from_storage: extern "C" fn(HostRef, CFStringRef) -> OSStatus,
    pub request_configuration_change: extern "C" fn(HostRef, ObjectId, u64, *mut c_void) -> OSStatus,
}

pub type DriverRef = *const *const DriverInterface;

type Address = *const PropertyAddress;

#[repr(C)]
pub struct DriverInterface {
    pub reserved: *const c_void,
    pub query_interface: unsafe extern "C" fn(DriverRef, Uuid, *mut *const c_void) -> i32,
    pub add_ref: extern "C" fn(DriverRef) -> u32,
    pub release: extern "C" fn(DriverRef) -> u32,
    pub initialize: extern "C" fn(DriverRef, HostRef) -> OSStatus,
    pub create_device: extern "C" fn(DriverRef, *const c_void, *const c_void, *mut ObjectId) -> OSStatus,
    pub destroy_device: extern "C" fn(DriverRef, ObjectId) -> OSStatus,
    pub add_device_client: extern "C" fn(DriverRef, ObjectId, *const c_void) -> OSStatus,
    pub remove_device_client: extern "C" fn(DriverRef, ObjectId, *const c_void) -> OSStatus,
    pub perform_configuration_change: extern "C" fn(DriverRef, ObjectId, u64, *mut c_void) -> OSStatus,
    pub abort_configuration_change: extern "C" fn(DriverRef, ObjectId, u64, *mut c_void) -> OSStatus,
    pub has_property: unsafe extern "C" fn(DriverRef, ObjectId, i32, Address) -> u8,
    pub is_property_settable: unsafe extern "C" fn(DriverRef, ObjectId, i32, Address, *mut u8) -> OSStatus,
    pub get_property_data_size:
        unsafe extern "C" fn(DriverRef, ObjectId, i32, Address, u32, *const c_void, *mut u32) -> OSStatus,
    pub get_property_data: unsafe extern "C" fn(
        DriverRef,
        ObjectId,
        i32,
        Address,
        u32,
        *const c_void,
        u32,
        *mut u32,
        *mut c_void,
    ) -> OSStatus,
    pub set_property_data:
        unsafe extern "C" fn(DriverRef, ObjectId, i32, Address, u32, *const c_void, u32, *const c_void) -> OSStatus,
    pub start_io: extern "C" fn(DriverRef, ObjectId, u32) -> OSStatus,
    pub stop_io: extern "C" fn(DriverRef, ObjectId, u32) -> OSStatus,
    pub get_zero_timestamp: unsafe extern "C" fn(DriverRef, ObjectId, u32, *mut f64, *mut u64, *mut u64) -> OSStatus,
    pub will_do_io_operation: unsafe extern "C" fn(DriverRef, ObjectId, u32, u32, *mut u8, *mut u8) -> OSStatus,
    pub begin_io_operation: extern "C" fn(DriverRef, ObjectId, u32, u32, u32, *const CycleInfo) -> OSStatus,
    pub do_io_operation: unsafe extern "C" fn(
        DriverRef,
        ObjectId,
        ObjectId,
        u32,
        u32,
        u32,
        *const CycleInfo,
        *mut c_void,
        *mut c_void,
    ) -> OSStatus,
    pub end_io_operation: extern "C" fn(DriverRef, ObjectId, u32, u32, u32, *const CycleInfo) -> OSStatus,
}

unsafe impl Sync for DriverInterface {}

const _: () = {
    assert!(size_of::<DriverInterface>() == 184);
    assert!(std::mem::offset_of!(DriverInterface, do_io_operation) == 168);
    assert!(size_of::<CycleInfo>() == 224);
    assert!(std::mem::offset_of!(CycleInfo, output_time) == 144);
    assert!(size_of::<TimeStamp>() == 64);
    assert!(size_of::<StreamFormat>() == 40);
    assert!(size_of::<RangedFormat>() == 56);
};

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithBytes(
        allocator: *const c_void,
        bytes: *const u8,
        length: isize,
        encoding: u32,
        external: u8,
    ) -> CFStringRef;
    fn CFStringGetCString(string: CFStringRef, buffer: *mut c_char, size: isize, encoding: u32) -> u8;
    fn CFGetTypeID(value: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFRelease(value: CFTypeRef);
    fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> u8;
    fn CFUUIDCreateFromUUIDBytes(allocator: *const c_void, bytes: Uuid) -> CFTypeRef;
}

unsafe extern "C" {
    pub fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
    fn proc_pidinfo(pid: i32, flavor: i32, arg: u64, buffer: *mut c_void, size: i32) -> i32;
}

/// The effective user of a running process, from `proc_bsdshortinfo`.
pub fn process_user(pid: i32) -> Option<u32> {
    const PROC_PIDT_SHORTBSDINFO: i32 = 13;
    let mut info = [0u32; 16];
    let size = size_of_val(&info) as i32;
    let read = unsafe { proc_pidinfo(pid, PROC_PIDT_SHORTBSDINFO, 0, info.as_mut_ptr().cast(), size) };
    (read == size).then_some(info[9])
}

const UTF8: u32 = 0x0800_0100;

pub fn host_ticks_per_second() -> f64 {
    let mut info = [0u32; 2];
    unsafe { mach_timebase_info(&mut info) };
    1e9 * f64::from(info[1]) / f64::from(info[0])
}

/// The caller owns the returned string.
pub fn cfstring(text: &str) -> CFStringRef {
    unsafe { CFStringCreateWithBytes(std::ptr::null(), text.as_ptr(), text.len() as isize, UTF8, 0) }
}

/// # Safety
/// `value` must be null or a valid CoreFoundation object.
pub unsafe fn string_from_cf(value: CFTypeRef) -> Option<String> {
    if value.is_null() || CFGetTypeID(value) != CFStringGetTypeID() {
        return None;
    }
    let mut buffer = [0 as c_char; 512];
    if CFStringGetCString(value, buffer.as_mut_ptr(), buffer.len() as isize, UTF8) == 0 {
        return None;
    }
    CStr::from_ptr(buffer.as_ptr()).to_str().ok().map(str::to_owned)
}

/// # Safety
/// `value` must be a CoreFoundation object the caller owns, and is not used again.
pub unsafe fn release(value: CFTypeRef) {
    CFRelease(value)
}

/// # Safety
/// `uuid` must be a valid `CFUUID`.
pub unsafe fn is_uuid(uuid: CFTypeRef, expected: Uuid) -> bool {
    let expected = CFUUIDCreateFromUUIDBytes(std::ptr::null(), expected);
    let equal = CFEqual(uuid, expected) != 0;
    CFRelease(expected);
    equal
}
