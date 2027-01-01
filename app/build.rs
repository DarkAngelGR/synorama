fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}\\synorama.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
    println!("cargo:rerun-if-changed=synorama.manifest");

    // The part of Synorama that Explorer loads, built into the program.
    let out = std::env::var("OUT_DIR").unwrap();
    let cargo = std::env::var("CARGO").unwrap();
    let built = std::process::Command::new(cargo)
        .args(["build", "--release", "--manifest-path", &format!("{dir}\\clear\\Cargo.toml"), "--target-dir", &format!("{out}\\clear")])
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .status();
    assert!(built.is_ok_and(|s| s.success()), "the taskbar helper did not build");
    println!("cargo:rerun-if-changed=clear/src");
    println!("cargo:rerun-if-changed=clear/Cargo.toml");
}
