use std::process::Command;

#[test]
fn installing_upgrading_and_uninstalling() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scripts/run.sh");
    let output = Command::new(script).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
}
