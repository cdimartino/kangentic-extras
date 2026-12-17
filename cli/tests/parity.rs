use std::process::Command;

#[test]
fn synthetic_cli_contract() {
    let status = Command::new("python3")
        .arg("../test/contract.py")
        .arg(env!("CARGO_BIN_EXE_kextra"))
        .status()
        .expect("Python 3 required for parity tests");
    assert!(status.success());
}

#[test]
fn synthetic_stdio_contract() {
    let status = Command::new("python3")
        .arg("../test/mcp.py")
        .arg(env!("CARGO_BIN_EXE_kextra"))
        .status()
        .expect("Python 3 required for stdio tests");
    assert!(status.success());
}
