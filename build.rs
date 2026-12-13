use std::path::{Path, PathBuf};

/// Source fixes applied to a copy of the vendored header, which itself stays
/// byte-identical to the upstream release (`ci/check-vendor.py` checks it).
/// Each is `(what, from, to)`; one whose `from` is absent is skipped, so a newer
/// upstream release that no longer has the code needs no change here.
const HEADER_FIXES: &[(&str, &str, &str)] = &[(
    // MSVC 14.52 (VS 18) rejects the `[&]` scan_targets lambda reading this
    // automatic constexpr array of the enclosing capture-less lambda (C2326);
    // older MSVC, GCC and Clang accept it. Static storage needs no capture.
    // Upstream rewrote this code after v2.8.2 (NotRequiem/VMAware@50a371ae).
    "hyperv_targets: static storage for MSVC 14.52 (C2326)",
    "constexpr const wchar_t* hyperv_targets[] = {",
    "static constexpr const wchar_t* hyperv_targets[] = {",
)];

/// Writes the vendored header, with [`HEADER_FIXES`] applied, to an include
/// directory under `OUT_DIR` and returns that directory.
fn patched_header(vendor: &Path) -> PathBuf {
    let mut header = std::fs::read_to_string(vendor.join("vmaware.hpp")).unwrap();
    for (what, from, to) in HEADER_FIXES {
        match header.matches(from).count() {
            0 => {}
            1 => header = header.replacen(from, to, 1),
            n => panic!("header fix `{what}`: expected one match, found {n}"),
        }
    }
    let dir = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("vmaware");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("vmaware.hpp"), header).unwrap();
    dir
}

fn main() {
    let root = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let vendor = Path::new(&root).join("vendor");
    let header = patched_header(&vendor);

    println!("cargo:rerun-if-changed=vendor/vmaware.hpp");
    println!("cargo:rerun-if-changed=src/ffi.rs");
    println!("cargo:rerun-if-changed=src/bridge.cpp");
    println!("cargo:rerun-if-changed=bridge.hpp");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();

    cxx_build::bridge("src/ffi.rs")
        .file("src/bridge.cpp")
        .include(&header)
        .include(".")
        .flag_if_supported("/std:c++20")
        .flag_if_supported("/EHsc")
        .flag_if_supported("-std=c++20")
        .compile("vmaware_bridge");

    if target_os == "windows" {
        println!("cargo:rustc-link-lib=advapi32");
        println!("cargo:rustc-link-lib=gdi32");
        println!("cargo:rustc-link-lib=user32");
        println!("cargo:rustc-link-lib=setupapi");
        println!("cargo:rustc-link-lib=dxva2");
        println!("cargo:rustc-link-lib=ole32");
        println!("cargo:rustc-link-lib=oleaut32");
        println!("cargo:rustc-link-lib=wbemuuid");
    }
}
