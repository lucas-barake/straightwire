//! Builds the bundle that gets installed and loads it with CoreFoundation, as
//! coreaudiod does.

use std::ffi::c_void;
use std::path::Path;
use std::process::Command;
use std::ptr::null;

use straightwire::ffi::*;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFURLCreateFromFileSystemRepresentation(
        allocator: *const c_void,
        path: *const u8,
        length: isize,
        is_directory: u8,
    ) -> CFTypeRef;
    fn CFBundleCreate(allocator: *const c_void, url: CFTypeRef) -> CFTypeRef;
    fn CFBundleGetPlugIn(bundle: CFTypeRef) -> CFTypeRef;
    fn CFBundleLoadExecutableAndReturnError(bundle: CFTypeRef, error: *mut CFTypeRef) -> u8;
    fn CFShow(value: CFTypeRef);
    fn CFUUIDCreateFromUUIDBytes(allocator: *const c_void, bytes: Uuid) -> CFTypeRef;
    fn CFPlugInFindFactoriesForPlugInTypeInPlugIn(plugin_type: CFTypeRef, plugin: CFTypeRef) -> CFTypeRef;
    fn CFArrayGetCount(array: CFTypeRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFTypeRef, index: isize) -> CFTypeRef;
    fn CFPlugInInstanceCreate(allocator: *const c_void, factory: CFTypeRef, plugin_type: CFTypeRef) -> DriverRef;
}

#[test]
fn the_installed_bundle_loads() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(Command::new(root.join("scripts/build.sh")).status().unwrap().success());
    let path = root.join("build/Straightwire.driver");
    let path = path.to_str().unwrap();
    unsafe {
        let url = CFURLCreateFromFileSystemRepresentation(null(), path.as_ptr(), path.len() as isize, 1);
        let bundle = CFBundleCreate(null(), url);
        let mut error = null();
        if CFBundleLoadExecutableAndReturnError(bundle, &mut error) == 0 {
            CFShow(error);
            panic!("the bundle does not load");
        }
        let plugin_type = CFUUIDCreateFromUUIDBytes(null(), PLUGIN_TYPE);
        let factories = CFPlugInFindFactoriesForPlugInTypeInPlugIn(plugin_type, CFBundleGetPlugIn(bundle));
        assert_eq!(CFArrayGetCount(factories), 1);
        assert!(!CFPlugInInstanceCreate(null(), CFArrayGetValueAtIndex(factories, 0), plugin_type).is_null());
    }
}
