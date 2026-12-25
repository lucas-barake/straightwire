//! Loads a compiled driver the way coreaudiod does and puts it through the
//! situations that make a virtual cable stutter.
//!
//!     cargo run --release --example compare -- <driver binary> <factory symbol>

use std::ffi::{CString, c_char, c_void};
use std::ptr::{null, null_mut};
use std::time::Instant;

use straightwire::ffi::*;

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn CFUUIDCreateFromUUIDBytes(allocator: *const c_void, bytes: Uuid) -> CFTypeRef;
}

extern "C" fn properties_changed(_: HostRef, _: u32, _: u32, _: *const PropertyAddress) -> OSStatus {
    0
}
extern "C" fn copy(_: HostRef, _: CFStringRef, out: *mut CFTypeRef) -> OSStatus {
    unsafe { *out = null() };
    0
}
extern "C" fn write(_: HostRef, _: CFStringRef, _: CFTypeRef) -> OSStatus {
    0
}
extern "C" fn delete(_: HostRef, _: CFStringRef) -> OSStatus {
    0
}
extern "C" fn request(_: HostRef, _: u32, _: u64, _: *mut c_void) -> OSStatus {
    0
}

static HOST: HostInterface = HostInterface {
    properties_changed,
    copy_from_storage: copy,
    write_to_storage: write,
    delete_from_storage: delete,
    request_configuration_change: request,
};

struct Cable {
    driver: DriverRef,
    device: ObjectId,
    input: ObjectId,
    output: ObjectId,
}

impl Cable {
    fn load(path: &str, factory: &str) -> Self {
        unsafe {
            let handle = dlopen(CString::new(path).unwrap().as_ptr(), 2);
            assert!(!handle.is_null(), "cannot load {path}");
            let symbol = dlsym(handle, CString::new(factory).unwrap().as_ptr());
            assert!(!symbol.is_null(), "{path} has no {factory}");
            let create: extern "C" fn(*const c_void, CFTypeRef) -> DriverRef = std::mem::transmute(symbol);
            let driver = create(null(), CFUUIDCreateFromUUIDBytes(null(), PLUGIN_TYPE));
            assert_eq!(((**driver).initialize)(driver, &HOST), 0);
            let mut cable = Cable { driver, device: 0, input: 0, output: 0 };
            cable.device = cable.objects(1, selector::DEVICES, scope::GLOBAL)[0];
            cable.input = cable.objects(cable.device, selector::STREAMS, scope::INPUT)[0];
            cable.output = cable.objects(cable.device, selector::STREAMS, scope::OUTPUT)[0];
            cable
        }
    }

    fn objects(&self, object: ObjectId, selector: u32, scope: u32) -> Vec<ObjectId> {
        let address = PropertyAddress::new(selector, scope);
        let (mut out, mut size) = ([0u32; 8], 0);
        let status = unsafe {
            ((**self.driver).get_property_data)(
                self.driver,
                object,
                0,
                &address,
                0,
                null(),
                32,
                &mut size,
                out.as_mut_ptr().cast(),
            )
        };
        assert_eq!(status, 0);
        out[..size as usize / 4].to_vec()
    }

    fn start(&self) {
        assert_eq!(unsafe { ((**self.driver).start_io)(self.driver, self.device, 1) }, 0);
    }

    fn stop(&self) {
        assert_eq!(unsafe { ((**self.driver).stop_io)(self.driver, self.device, 1) }, 0);
    }

    fn io(&self, stream: ObjectId, operation: u32, start: i64, frames: &mut [[f32; 2]]) {
        let mut cycle = CycleInfo { nominal_buffer_frames: frames.len() as u32, ..Default::default() };
        cycle.current_time.sample_time = start as f64;
        cycle.input_time.sample_time = start as f64;
        cycle.output_time.sample_time = start as f64;
        let status = unsafe {
            ((**self.driver).do_io_operation)(
                self.driver,
                self.device,
                stream,
                1,
                operation,
                frames.len() as u32,
                &cycle,
                frames.as_mut_ptr().cast(),
                null_mut(),
            )
        };
        assert_eq!(status, 0);
    }

    fn write(&self, start: i64, len: i64) {
        self.io(self.output, OPERATION_WRITE_MIX, start, &mut signal(start, len));
    }

    fn read(&self, start: i64, len: i64) -> Vec<[f32; 2]> {
        let mut out = vec![[f32::NAN; 2]; len as usize];
        self.io(self.input, OPERATION_READ_INPUT, start, &mut out);
        out
    }
}

fn signal(start: i64, len: i64) -> Vec<[f32; 2]> {
    (start..start + len).map(|n| [n as f32 + 1.0, -(n as f32) - 1.0]).collect()
}

fn silent(frames: &[[f32; 2]]) -> usize {
    frames.iter().filter(|frame| **frame == [0.0; 2]).count()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (path, factory) = (args.next().expect("driver binary"), args.next().expect("factory symbol"));
    let cable = Cable::load(&path, &factory);
    const BLOCK: i64 = 512;

    cable.start();
    let mut wrong = 0;
    for block in 0..2_000 {
        cable.write(block * BLOCK, BLOCK);
        wrong += (cable.read(block * BLOCK, BLOCK) != signal(block * BLOCK, BLOCK)) as u32;
    }
    println!("steady stream              {wrong} of 2000 blocks altered");

    // The writer is 12 frames short of a full block when the reader comes.
    let start = 2_000 * BLOCK;
    cable.write(start, BLOCK - 12);
    let lost = silent(&cable.read(start, BLOCK));
    println!("writer 12 frames short     {lost} of 512 frames silenced");
    let kept = cable.read(start - 4 * BLOCK, 4 * BLOCK);
    println!("  audio already buffered   {} of {} frames erased", silent(&kept), 4 * BLOCK);

    cable.write(start + BLOCK, 20 * BLOCK);
    cable.stop();

    // A new run counts from zero. The writer plays briefly, then stalls while
    // the reader carries on for two seconds.
    cable.start();
    cable.write(0, BLOCK);
    let stale: usize = (1..188).map(|block| BLOCK as usize - silent(&cable.read(block * BLOCK, BLOCK))).sum();
    println!("stalled writer, new run    {:.0} ms of old audio replayed", stale as f64 / 48.0);

    let mut buffer = signal(0, BLOCK);
    let rounds = 2_000_000;
    let begin = Instant::now();
    for block in 0..rounds {
        cable.io(cable.output, OPERATION_WRITE_MIX, block * BLOCK, &mut buffer);
        cable.io(cable.input, OPERATION_READ_INPUT, block * BLOCK, &mut buffer);
    }
    println!("copy in and out            {:.0} ns per 512 frames", begin.elapsed().as_nanos() as f64 / rounds as f64);

    let (mut sample, mut host, mut seed) = (0.0, 0, 0);
    let rounds = 20_000_000;
    let begin = Instant::now();
    for _ in 0..rounds {
        unsafe {
            ((**cable.driver).get_zero_timestamp)(cable.driver, cable.device, 1, &mut sample, &mut host, &mut seed)
        };
    }
    println!("clock read                 {:.1} ns", begin.elapsed().as_nanos() as f64 / rounds as f64);
    cable.stop();
}
