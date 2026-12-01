//! Links the prebuilt libghostty static library and generates bindings from `ghostty.h`.
//! Run `scripts/build-ghostty.sh` first (or `make ghostty`). See SPEC §4.2.1.

use std::env;
use std::path::{Path, PathBuf};

/// System frameworks libghostty needs on macOS. Mirrors Ghostty's own Xcode project.
const FRAMEWORKS: &[&str] = &[
    "AppKit",
    "Carbon",
    "CoreFoundation",
    "CoreGraphics",
    "CoreText",
    "CoreVideo",
    "Foundation",
    "IOSurface",
    "Metal",
    "MetalKit",
    "QuartzCore",
    "UniformTypeIdentifiers",
];

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let workspace = manifest.parent().unwrap().parent().unwrap();

    let xcframework = env::var_os("GHOSTTY_XCFRAMEWORK")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace.join("vendor/.build/ghostty/GhosttyKit.xcframework"));
    println!("cargo:rerun-if-env-changed=GHOSTTY_XCFRAMEWORK");

    if !xcframework.is_dir() {
        panic!(
            "libghostty not found at {}.\nRun `./scripts/build-ghostty.sh` first.",
            xcframework.display()
        );
    }

    let lib = find(&xcframework, &|p| {
        p.extension().is_some_and(|e| e == "a")
            && p.file_name()
                .is_some_and(|n| n.to_string_lossy().contains("ghostty"))
    })
    .expect("no libghostty static library (*.a) inside the xcframework");
    let header = find(&xcframework, &|p| {
        p.file_name().is_some_and(|n| n == "ghostty.h")
    })
    .expect("no ghostty.h inside the xcframework");

    println!("cargo:rerun-if-changed={}", lib.display());
    println!("cargo:rerun-if-changed={}", header.display());

    // Link: static lib (name derived from file, e.g. libghostty-fat.a -> ghostty-fat).
    let lib_dir = lib.parent().unwrap();
    let stem = lib.file_stem().unwrap().to_string_lossy();
    let lib_name = stem.strip_prefix("lib").unwrap_or(&stem);
    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=static={lib_name}");
    for fw in FRAMEWORKS {
        println!("cargo:rustc-link-lib=framework={fw}");
    }
    println!("cargo:rustc-link-lib=c++");

    // Expose paths to dependents (DEP_GHOSTTY_INCLUDE etc.).
    println!("cargo:include={}", header.parent().unwrap().display());

    let bindings = bindgen::Builder::default()
        .header(header.to_string_lossy())
        .allowlist_function("ghostty_.*")
        .allowlist_type("ghostty_.*")
        .allowlist_var("GHOSTTY_.*")
        // C enums cross FFI as plain ints; constants are safest.
        .default_enum_style(bindgen::EnumVariation::Consts)
        .prepend_enum_name(false)
        .derive_debug(true)
        .derive_default(true)
        .layout_tests(false)
        .generate()
        .expect("bindgen failed on ghostty.h");

    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("bindings.rs");
    bindings.write_to_file(out).expect("write bindings");
}

fn find(dir: &Path, pred: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in &entries {
        if p.is_file() && pred(p) {
            return Some(p.clone());
        }
    }
    entries
        .iter()
        .filter(|p| p.is_dir())
        .find_map(|p| find(p, pred))
}
