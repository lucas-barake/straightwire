fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // The default is the path of the build folder on the machine that built it.
    println!("cargo::rustc-cdylib-link-arg=-Wl,-install_name,Straightwire");
}
