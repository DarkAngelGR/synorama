fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}\\synorama.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
    // Windows' own libraries come from System32 only, never from beside the program: a download
    // is opened in a folder where anything else may have been saved too.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    // That does not reach what those libraries need themselves, so the ones Windows does not already
    // guard wait until main.rs has said the same for the whole program.
    for name in ["cfgmgr32", "crypt32", "d2d1", "d3d11", "dwmapi", "dwrite", "mfplat", "mfreadwrite", "propsys", "winhttp", "wtsapi32"] {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{name}.dll");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    println!("cargo:rerun-if-changed=synorama.manifest");

    let out = std::env::var("OUT_DIR").unwrap();
    std::fs::write(format!("{out}\\synorama.res"), resources(&format!("{dir}\\..\\Synorama.ico"))).unwrap();
    println!("cargo:rustc-link-arg-bins={out}\\synorama.res");
    println!("cargo:rerun-if-changed=../Synorama.ico");
    println!("cargo:rerun-if-changed=build.rs");

    // The part of Synorama that Explorer loads, built into the program.
    let cargo = std::env::var("CARGO").unwrap();
    let built = std::process::Command::new(cargo)
        .args(["build", "--release", "--locked", "--manifest-path", &format!("{dir}\\clear\\Cargo.toml"), "--target-dir", &format!("{out}\\clear")])
        .status();
    assert!(built.is_ok_and(|s| s.success()), "the taskbar helper did not build");
    println!("cargo:rerun-if-changed=clear/src");
    println!("cargo:rerun-if-changed=clear/Cargo.toml");
}

/// The icon and the details Windows shows about a program, in the form the linker reads (.res).
fn resources(icon: &str) -> Vec<u8> {
    let mut all = Vec::new();
    add(&mut all, 0, 0, &[]);
    let ico = std::fs::read(icon).unwrap();
    let number = |at: usize, bytes: usize| ico[at..at + bytes].iter().rev().fold(0usize, |n, b| n << 8 | *b as usize);
    let count = number(4, 2);
    // The list of sizes says where each picture is in the file; in a program it says which number it has.
    let mut list = ico[..6].to_vec();
    for i in 0..count {
        let entry = 6 + i * 16;
        let (size, start) = (number(entry + 8, 4), number(entry + 12, 4));
        add(&mut all, 3, i as u16 + 1, &ico[start..start + size]);
        list.extend(&ico[entry..entry + 12]);
        list.extend((i as u16 + 1).to_le_bytes());
    }
    add(&mut all, 14, 1, &list);

    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let parts: Vec<u32> = version.split('.').map(|p| p.parse().unwrap()).collect();
    let (high, low) = (parts[0] << 16 | parts[1], parts[2] << 16);
    let fixed: Vec<u8> = [0xfeef04bd, 0x10000, high, low, high, low, 0x3f, 0, 0x40004, 1, 0, 0, 0].iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
    let text = |name: &str, value: &str| {
        let value = wide(value);
        node(name, 1, value.len() / 2, &value, &[])
    };
    let texts = [
        text("CompanyName", "DarkAngelGR"),
        text("FileDescription", "Synorama"),
        text("FileVersion", &version),
        text("InternalName", "Synorama"),
        text("LegalCopyright", "Copyright (c) 2027 DarkAngelGR, MIT licence"),
        text("OriginalFilename", "synorama.exe"),
        text("ProductName", "Synorama"),
        text("ProductVersion", &version),
    ];
    // 0409 is English, 04b0 is Unicode.
    let strings = node("StringFileInfo", 1, 0, &[], &[node("040904b0", 1, 0, &[], &texts)]);
    let language = node("VarFileInfo", 1, 0, &[], &[node("Translation", 0, 4, &[0x09, 0x04, 0xb0, 0x04], &[])]);
    add(&mut all, 16, 1, &node("VS_VERSION_INFO", 0, fixed.len(), &fixed, &[strings, language]));
    all
}

fn pad(v: &mut Vec<u8>) {
    v.resize(v.len().next_multiple_of(4), 0);
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// One resource: its kind, its number, and what it holds.
fn add(all: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    all.extend((data.len() as u32).to_le_bytes());
    all.extend(32u32.to_le_bytes());
    all.extend([0xff, 0xff]);
    all.extend(kind.to_le_bytes());
    all.extend([0xff, 0xff]);
    all.extend(name.to_le_bytes());
    all.extend(0u32.to_le_bytes());
    let (flags, language): (u16, u16) = if kind == 0 { (0, 0) } else { (0x1030, 0x409) };
    all.extend(flags.to_le_bytes());
    all.extend(language.to_le_bytes());
    all.extend([0; 8]);
    all.extend(data);
    pad(all);
}

/// One piece of the version details, with others inside it.
fn node(name: &str, text: u16, length: usize, value: &[u8], inside: &[Vec<u8>]) -> Vec<u8> {
    let mut v = vec![0, 0];
    v.extend((length as u16).to_le_bytes());
    v.extend(text.to_le_bytes());
    v.extend(wide(name));
    pad(&mut v);
    v.extend(value);
    for child in inside {
        pad(&mut v);
        v.extend(child);
    }
    let size = v.len() as u16;
    v[..2].copy_from_slice(&size.to_le_bytes());
    v
}
