//! Drives the plug-in through the same function table coreaudiod uses.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering::*};
use std::sync::{Mutex, MutexGuard};

use straightwire::driver::{DEVICE_UID, Straightwire_Create};
use straightwire::ffi::*;

unsafe extern "C" {
    fn CFUUIDCreateFromUUIDBytes(allocator: *const c_void, bytes: Uuid) -> CFTypeRef;
}

const PLUGIN: u32 = 1;
/// launchd, which stands in for the agent: a client that is not an ordinary app.
const PRIVILEGED: i32 = 1;
const OBJECTS: [u32; 4] = [1, 2, 3, 4];

static REQUESTED: AtomicU64 = AtomicU64::new(0);
/// coreaudiod loads one driver per process, so these tests share one.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

extern "C" fn changed(_: HostRef, _: u32, _: u32, _: *const PropertyAddress) -> OSStatus {
    0
}
extern "C" fn copy(_: HostRef, _: CFStringRef, _: *mut CFTypeRef) -> OSStatus {
    0
}
extern "C" fn write(_: HostRef, _: CFStringRef, _: CFTypeRef) -> OSStatus {
    0
}
extern "C" fn delete(_: HostRef, _: CFStringRef) -> OSStatus {
    0
}
extern "C" fn request(_: HostRef, _: u32, action: u64, _: *mut c_void) -> OSStatus {
    REQUESTED.store(action, SeqCst);
    0
}

static HOST: HostInterface = HostInterface {
    properties_changed: changed,
    copy_from_storage: copy,
    write_to_storage: write,
    delete_from_storage: delete,
    request_configuration_change: request,
};

struct Plugin {
    driver: DriverRef,
    _guard: MutexGuard<'static, ()>,
}

impl Drop for Plugin {
    fn drop(&mut self) {
        while self.stop() == 0 {}
        ((unsafe { &**self.driver }).perform_configuration_change)(self.driver, 2, 48_000, null_mut());
        self.set(2, selector::STRAIGHTWIRE_CLOCK, cfstring("48000 1"));
    }
}

fn at(selector: u32, scope: u32) -> PropertyAddress {
    PropertyAddress::new(selector, scope)
}

impl Plugin {
    fn load() -> Self {
        let guard = ONE_AT_A_TIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        unsafe {
            let driver = Straightwire_Create(null(), CFUUIDCreateFromUUIDBytes(null(), PLUGIN_TYPE));
            let mut interface = null();
            assert_eq!(((**driver).query_interface)(driver, DRIVER_INTERFACE, &mut interface), 0);
            let driver: DriverRef = interface.cast();
            assert_eq!(((**driver).initialize)(driver, &HOST), 0);
            Plugin { driver, _guard: guard }
        }
    }

    fn has(&self, object: u32, address: PropertyAddress) -> bool {
        unsafe { ((**self.driver).has_property)(self.driver, object, 0, &address) != 0 }
    }

    fn size(&self, object: u32, address: PropertyAddress) -> Result<usize, OSStatus> {
        let mut size = 0;
        match unsafe {
            ((**self.driver).get_property_data_size)(self.driver, object, 0, &address, 0, null(), &mut size)
        } {
            0 => Ok(size as usize),
            status => Err(status),
        }
    }

    fn get_with(
        &self,
        object: u32,
        address: PropertyAddress,
        qualifier: Option<CFStringRef>,
        capacity: usize,
    ) -> Result<Vec<u8>, OSStatus> {
        let (mut data, mut size) = (vec![0xAAu8; capacity + 8], 0);
        let (qualifier_size, qualifier) = qualifier.as_ref().map_or((0, null()), |q| (8, (&raw const *q).cast()));
        let status = unsafe {
            ((**self.driver).get_property_data)(
                self.driver,
                object,
                0,
                &address,
                qualifier_size,
                qualifier,
                capacity as u32,
                &mut size,
                data.as_mut_ptr().cast(),
            )
        };
        assert!(data[size as usize..].iter().all(|byte| *byte == 0xAA), "wrote past the reported size");
        data.truncate(size as usize);
        if status == 0 { Ok(data) } else { Err(status) }
    }

    fn get(&self, object: u32, address: PropertyAddress) -> Vec<u8> {
        self.get_with(object, address, None, self.size(object, address).unwrap()).unwrap()
    }

    fn u32(&self, object: u32, selector: u32) -> u32 {
        u32::from_ne_bytes(self.get(object, at(selector, scope::GLOBAL)).try_into().unwrap())
    }

    fn text(&self, object: u32, selector: u32) -> String {
        let pointer = usize::from_ne_bytes(self.get(object, at(selector, scope::GLOBAL)).try_into().unwrap());
        unsafe { string_from_cf(pointer as CFStringRef).unwrap() }
    }

    fn rate(&self) -> f64 {
        f64::from_ne_bytes(self.get(self.device(), at(selector::NOMINAL_RATE, scope::GLOBAL)).try_into().unwrap())
    }

    fn device(&self) -> u32 {
        self.u32(PLUGIN, selector::DEVICES)
    }

    fn set<T>(&self, object: u32, selector: u32, value: T) -> OSStatus {
        let address = at(selector, scope::GLOBAL);
        let size = size_of::<T>() as u32;
        unsafe {
            ((**self.driver).set_property_data)(
                self.driver,
                object,
                PRIVILEGED,
                &address,
                0,
                null(),
                size,
                (&raw const value).cast(),
            )
        }
    }

    fn start(&self) {
        assert_eq!(((unsafe { &**self.driver }).start_io)(self.driver, self.device(), 1), 0);
    }

    fn stop(&self) -> OSStatus {
        ((unsafe { &**self.driver }).stop_io)(self.driver, self.device(), 1)
    }

    fn zero_timestamp(&self) -> (f64, u64, u64) {
        let (mut sample, mut host, mut seed) = (0.0, 0, 0);
        unsafe {
            ((**self.driver).get_zero_timestamp)(self.driver, self.device(), 1, &mut sample, &mut host, &mut seed)
        };
        (sample, host, seed)
    }

    fn io(&self, operation: u32, start: f64, frames: &mut [[f32; 2]]) -> OSStatus {
        let direction = if operation == OPERATION_READ_INPUT { scope::INPUT } else { scope::OUTPUT };
        let stream = self.get(self.device(), at(selector::STREAMS, direction));
        let mut cycle = CycleInfo::default();
        let (used, unused) = if operation == OPERATION_READ_INPUT {
            (&mut cycle.input_time, &mut cycle.output_time)
        } else {
            (&mut cycle.output_time, &mut cycle.input_time)
        };
        used.sample_time = start;
        unused.sample_time = start + 4096.0;
        unsafe {
            ((**self.driver).do_io_operation)(
                self.driver,
                self.device(),
                u32::from_ne_bytes(stream.try_into().unwrap()),
                1,
                operation,
                frames.len() as u32,
                &cycle,
                frames.as_mut_ptr().cast(),
                null_mut(),
            )
        }
    }
}

#[test]
fn every_property_answers_consistently() {
    let plugin = Plugin::load();
    let mut found = 0;
    for object in OBJECTS {
        for selector in ALL_SELECTORS {
            for scope in [scope::GLOBAL, scope::INPUT, scope::OUTPUT] {
                let address = at(*selector, scope);
                match plugin.size(object, address) {
                    Ok(size) => {
                        assert!(plugin.has(object, address));
                        assert_eq!(plugin.get_with(object, address, None, size).unwrap().len(), size);
                        let element = match *selector {
                            selector::AVAILABLE_RATES => Some(16),
                            selector::VIRTUAL_FORMATS | selector::PHYSICAL_FORMATS => Some(56),
                            selector::CUSTOM_PROPERTIES => Some(12),
                            selector::OWNED_OBJECTS
                            | selector::CONTROL_LIST
                            | selector::DEVICES
                            | selector::BOXES
                            | selector::CLOCK_DEVICES
                            | selector::RELATED_DEVICES
                            | selector::STREAMS
                            | selector::STEREO_CHANNELS
                            | selector::CHANNEL_LAYOUT => Some(4),
                            _ => None,
                        };
                        let short = plugin.get_with(object, address, None, size.saturating_sub(1));
                        match element {
                            Some(element) => {
                                assert_eq!(short.unwrap().len(), size.saturating_sub(1) / element * element)
                            }
                            None => assert_eq!(short, Err(error::BAD_SIZE)),
                        }
                        found += 1;
                    }
                    Err(status) => {
                        assert_eq!(status, error::UNKNOWN_PROPERTY);
                        assert!(!plugin.has(object, address));
                    }
                }
            }
        }
    }
    assert!(found > 100);
    assert_eq!(plugin.size(99, at(selector::CLASS, scope::GLOBAL)), Err(error::BAD_OBJECT));
}

const ALL_SELECTORS: &[u32] = &[
    selector::BASE_CLASS,
    selector::CLASS,
    selector::OWNER,
    selector::NAME,
    selector::MANUFACTURER,
    selector::OWNED_OBJECTS,
    selector::CONTROL_LIST,
    selector::CUSTOM_PROPERTIES,
    selector::BUNDLE_ID,
    selector::RESOURCE_BUNDLE,
    selector::DEVICES,
    selector::BOXES,
    selector::CLOCK_DEVICES,
    selector::UID,
    selector::MODEL_UID,
    selector::TRANSPORT,
    selector::RELATED_DEVICES,
    selector::CLOCK_DOMAIN,
    selector::IS_ALIVE,
    selector::IS_RUNNING,
    selector::CAN_BE_DEFAULT,
    selector::CAN_BE_SYSTEM_DEFAULT,
    selector::LATENCY,
    selector::STREAMS,
    selector::SAFETY_OFFSET,
    selector::NOMINAL_RATE,
    selector::AVAILABLE_RATES,
    selector::IS_HIDDEN,
    selector::STEREO_CHANNELS,
    selector::CHANNEL_LAYOUT,
    selector::ZERO_TIMESTAMP_PERIOD,
    selector::CLOCK_ALGORITHM,
    selector::CLOCK_IS_STABLE,
    selector::STREAM_IS_ACTIVE,
    selector::DIRECTION,
    selector::TERMINAL_TYPE,
    selector::STARTING_CHANNEL,
    selector::VIRTUAL_FORMAT,
    selector::PHYSICAL_FORMAT,
    selector::VIRTUAL_FORMATS,
    selector::PHYSICAL_FORMATS,
    selector::STRAIGHTWIRE_CLOCK,
    selector::STRAIGHTWIRE_STATS,
];

#[test]
fn the_device_is_found_by_its_uid_and_offers_no_volume() {
    let plugin = Plugin::load();
    assert_eq!(plugin.text(plugin.device(), selector::UID), DEVICE_UID);
    let lookup = |uid| {
        let found = plugin.get_with(PLUGIN, at(selector::UID_TO_DEVICE, scope::GLOBAL), Some(cfstring(uid)), 4);
        u32::from_ne_bytes(found.unwrap().try_into().unwrap())
    };
    assert_eq!(lookup(DEVICE_UID), plugin.device());
    assert_eq!(lookup("BlackHole2ch_UID"), 0);
    assert!(plugin.get(plugin.device(), at(selector::CONTROL_LIST, scope::GLOBAL)).is_empty());
}

#[test]
fn audio_goes_in_and_comes_out_unchanged_and_a_restart_forgets_it() {
    let plugin = Plugin::load();
    plugin.start();
    let mut sent: Vec<[f32; 2]> = (0..512).map(|n| [n as f32 * 0.001 + 0.1, 3.5 - n as f32]).collect();
    let original = sent.clone();
    assert_eq!(plugin.io(OPERATION_WRITE_MIX, 32_500.0, &mut sent), 0);
    let mut heard = vec![[f32::NAN; 2]; 512];
    assert_eq!(plugin.io(OPERATION_READ_INPUT, 32_500.0, &mut heard), 0);
    assert_eq!(heard, original);
    assert_eq!(plugin.stop(), 0);

    plugin.start();
    assert_eq!(plugin.io(OPERATION_READ_INPUT, 32_500.0, &mut heard), 0);
    assert!(heard.iter().all(|frame| *frame == [0.0; 2]));
    assert_eq!(plugin.stop(), 0);
    assert_ne!(plugin.stop(), 0);
}

#[test]
fn a_second_client_does_not_disturb_the_first() {
    let plugin = Plugin::load();
    plugin.start();
    let (_, _, seed) = plugin.zero_timestamp();
    plugin.io(OPERATION_WRITE_MIX, 0.0, &mut [[0.5; 2]; 64]);
    plugin.start();
    assert_eq!(plugin.stop(), 0);
    assert_eq!(plugin.zero_timestamp().2, seed);
    let mut heard = [[0.0; 2]; 64];
    plugin.io(OPERATION_READ_INPUT, 0.0, &mut heard);
    assert_eq!(heard, [[0.5; 2]; 64]);
    assert_eq!(plugin.u32(plugin.device(), selector::IS_RUNNING), 1);
    assert_eq!(plugin.stop(), 0);
    assert_eq!(plugin.u32(plugin.device(), selector::IS_RUNNING), 0);
}

#[test]
fn apps_that_skip_virtual_devices_still_list_it() {
    let plugin = Plugin::load();
    assert_eq!(plugin.u32(plugin.device(), selector::TRANSPORT), fourcc(b"usb "));
}

#[test]
fn an_app_cannot_change_the_sample_rate_but_the_agent_can() {
    let plugin = Plugin::load();
    let device = plugin.device();
    let offered = |plugin: &Plugin| plugin.get(device, at(selector::AVAILABLE_RATES, scope::GLOBAL));
    let only = |rate: f64| [rate.to_ne_bytes(), rate.to_ne_bytes()].concat();
    let perform = |rate: u64| {
        ((unsafe { &**plugin.driver }).perform_configuration_change)(plugin.driver, device, rate, null_mut())
    };
    REQUESTED.store(0, SeqCst);

    assert_eq!(offered(&plugin), only(48_000.0));
    assert_eq!(plugin.set(device, selector::NOMINAL_RATE, 48_000.0f64), 0);
    assert_eq!(plugin.set(device, selector::NOMINAL_RATE, 44_100.0f64), error::UNSUPPORTED_FORMAT);
    let other = StreamFormat::stereo_float(44_100.0);
    assert_eq!(plugin.set(3, selector::PHYSICAL_FORMAT, other), error::UNSUPPORTED_FORMAT);
    let mono = StreamFormat { channels_per_frame: 1, ..StreamFormat::stereo_float(48_000.0) };
    assert_eq!(plugin.set(3, selector::VIRTUAL_FORMAT, mono), error::UNSUPPORTED_FORMAT);
    assert_eq!(REQUESTED.load(SeqCst), 0);

    assert_eq!(plugin.set(device, selector::STRAIGHTWIRE_CLOCK, cfstring("96000 0.99996")), 0);
    assert_eq!(REQUESTED.load(SeqCst), 96_000);
    assert_eq!(plugin.rate(), 48_000.0, "the rate waits for the host to stop IO");
    assert_eq!(perform(96_000), 0);
    assert_eq!(plugin.rate(), 96_000.0);
    assert_eq!(offered(&plugin), only(96_000.0));
    assert_eq!(perform(48_000), 0);
    assert_eq!(plugin.set(device, selector::STRAIGHTWIRE_CLOCK, cfstring("48000 1")), 0);
}

#[test]
fn the_clock_takes_a_measured_rate_and_refuses_nonsense() {
    let plugin = Plugin::load();
    let device = plugin.device();
    let ticks = |plugin: &Plugin| -> f64 {
        plugin.text(device, selector::STRAIGHTWIRE_CLOCK).rsplit(' ').next().unwrap().parse().unwrap()
    };
    let nominal = host_ticks_per_second() / 48_000.0;
    let measured = |plugin: &Plugin| (ticks(plugin) - nominal / 0.99996).abs() < 1e-6;
    plugin.start();
    assert_eq!(plugin.set(device, selector::STRAIGHTWIRE_CLOCK, cfstring("48000 0.99996")), 0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !measured(&plugin) {
        assert!(std::time::Instant::now() < deadline, "the running clock never took the rate");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    for bad in ["48000 0.5", "48000 NaN", "48000 inf", "", "fast", "0.99996", "12345 1", "48000 1 1"] {
        assert_ne!(plugin.set(device, selector::STRAIGHTWIRE_CLOCK, cfstring(bad)), 0, "{bad:?} was accepted");
    }
    assert_ne!(plugin.set(device, selector::STRAIGHTWIRE_CLOCK, null::<c_void>()), 0);
    assert_eq!(plugin.stop(), 0);
    plugin.start();
    assert!(measured(&plugin), "a refused rate was kept");
    assert_eq!(plugin.stop(), 0);
}

#[test]
fn only_the_agent_may_write_the_clock() {
    let plugin = Plugin::load();
    let device = plugin.device();
    let write_as = |client: i32, text: &str| unsafe {
        let value = cfstring(text);
        ((**plugin.driver).set_property_data)(
            plugin.driver,
            device,
            client,
            &at(selector::STRAIGHTWIRE_CLOCK, scope::GLOBAL),
            0,
            null(),
            8,
            (&raw const value).cast(),
        )
    };
    assert_ne!(unsafe { libc_getuid() }, 0, "this test plays an ordinary app");
    let app = std::process::id() as i32;
    REQUESTED.store(0, SeqCst);
    let before = plugin.text(device, selector::STRAIGHTWIRE_CLOCK);
    let rate_of = |text: &str| text.rsplit(' ').next().unwrap().to_owned();
    plugin.start();
    let status = write_as(app, "192000 1.0005");
    let after = plugin.text(device, selector::STRAIGHTWIRE_CLOCK);
    plugin.stop();
    assert_eq!(REQUESTED.load(SeqCst), 0, "an ordinary app made the host restart the device (status {status})");
    assert_ne!(status, 0);
    assert_eq!(rate_of(&after), rate_of(&before));
}

unsafe extern "C" {
    #[link_name = "getuid"]
    fn libc_getuid() -> u32;
}

#[test]
fn crafted_property_calls_stay_inside_their_buffers() {
    let plugin = Plugin::load();
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut selectors = ALL_SELECTORS.to_vec();
    selectors.extend([selector::UID_TO_DEVICE, selector::UID_TO_BOX, selector::UID_TO_CLOCK_DEVICE, 0, u32::MAX]);
    let number = unsafe { CFUUIDCreateFromUUIDBytes(null(), PLUGIN_TYPE) };
    let long = cfstring(&"9".repeat(5000));
    for object in [0, 1, 2, 3, 4, 5, u32::MAX] {
        for selector in &selectors {
            for scope in [scope::GLOBAL, scope::INPUT, scope::OUTPUT, 0, u32::MAX] {
                for size in 0..=80usize {
                    let address = PropertyAddress { selector: *selector, scope, element: next() as u32 };
                    let mut out = vec![0u8; size].into_boxed_slice();
                    let mut written = 0;
                    for qualifier in [null(), number, long] {
                        let status = unsafe {
                            ((**plugin.driver).get_property_data)(
                                plugin.driver,
                                object,
                                0,
                                &address,
                                8,
                                (&raw const qualifier).cast(),
                                size as u32,
                                &mut written,
                                out.as_mut_ptr().cast(),
                            )
                        };
                        assert!(status != 0 || written as usize <= size);
                    }
                    if *selector == selector::STRAIGHTWIRE_CLOCK && object == 2 && size >= 8 {
                        for value in [number, long, null()] {
                            assert_ne!(plugin.set(2, *selector, value), 0);
                        }
                        continue;
                    }
                    let input: Box<[u8]> = (0..size).map(|_| next() as u8).collect();
                    unsafe {
                        ((**plugin.driver).set_property_data)(
                            plugin.driver,
                            object,
                            0,
                            &address,
                            0,
                            null(),
                            size as u32,
                            input.as_ptr().cast(),
                        )
                    };
                }
            }
        }
    }
}
