//! Builds the C++ OCCT facade (cpp/) and links against OCCT.
//!
//! OCCT location: `OCCT_DIR` (expects `include/opencascade` and `lib`),
//! defaulting to Homebrew's `/opt/homebrew/opt/opencascade` on macOS and to
//! `/usr` elsewhere (Arch's `opencascade` package).

use std::path::PathBuf;

const OCCT_LIBS: &[&str] = &[
    "TKernel",
    "TKMath",
    "TKG2d",
    "TKG3d",
    "TKGeomBase",
    "TKBRep",
    "TKGeomAlgo",
    "TKTopAlgo",
    "TKPrim",
    "TKBO",
    "TKBool",
    "TKFillet",
    "TKOffset",
    "TKMesh",
    "TKShHealing",
    "TKFeat",
    // STEP export
    "TKXSBase",
    "TKDESTEP",
];

fn main() {
    let default_dir = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") | Ok("ios") => "/opt/homebrew/opt/opencascade",
        _ => "/usr",
    };
    let occt = PathBuf::from(std::env::var("OCCT_DIR").unwrap_or_else(|_| default_dir.into()));
    let include = occt.join("include/opencascade");
    let lib = occt.join("lib");

    cxx_build::bridge("src/ffi.rs")
        .file("cpp/facade.cpp")
        .include(&include)
        .include("cpp")
        .std("c++17")
        .flag_if_supported("-Wno-deprecated-declarations")
        .flag_if_supported("-Wno-unused-parameter")
        .compile("makeshift_occt");

    println!("cargo:rustc-link-search=native={}", lib.display());
    for l in OCCT_LIBS {
        println!("cargo:rustc-link-lib=dylib={l}");
    }
    // Homebrew dylibs carry absolute install names, but add an rpath so a
    // relocated OCCT_DIR also works for tests/examples.
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());

    println!("cargo:rerun-if-env-changed=OCCT_DIR");
    println!("cargo:rerun-if-changed=src/ffi.rs");
    println!("cargo:rerun-if-changed=cpp/facade.cpp");
    println!("cargo:rerun-if-changed=cpp/facade.h");
}
