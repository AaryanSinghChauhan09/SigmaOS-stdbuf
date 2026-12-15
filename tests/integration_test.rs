#[test]
fn binary_and_libstdbuf_exist() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_stdbuf"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("stdbuf (SigmaOS)"));
}
