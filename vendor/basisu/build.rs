//! Compiles the vendored Basis Universal 2.50 sources (see UNONE.md). No bindgen:
//! `src/lib.rs` declares the few functions of its C API that Unone calls.
use std::path::{Path, PathBuf};

// Transcode targets nobody uploads in WebGL or wgpu stay out of the build.
const DEFINES: &[(&str, &str)] = &[
    ("BASISD_SUPPORT_PVRTC1", "0"),
    ("BASISD_SUPPORT_ATC", "0"),
    ("BASISD_SUPPORT_FXT1", "0"),
    ("BASISD_SUPPORT_PVRTC2", "0"),
    ("BASISU_SUPPORT_OPENCL", "0"),
];

fn sources(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).expect("read basis_universal").flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sources(&path, extension, out);
        } else if path.extension().is_some_and(|e| e == extension) {
            out.push(path);
        }
    }
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("basis_universal");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut cpp = Vec::new();
    sources(&root.join("encoder"), "cpp", &mut cpp);
    cpp.push(root.join("transcoder/basisu_transcoder.cpp"));
    for (is_cpp, files) in [(true, cpp), (false, vec![root.join("zstd/zstd.c")])] {
        let mut build = cc::Build::new();
        build.cpp(is_cpp).std(if is_cpp { "c++17" } else { "c17" }).files(&files).warnings(false).cargo_warnings(false);
        for flag in ["-fno-strict-aliasing", "-Wno-unused-parameter", "/wd4189", "/wd4244", "/wd4267", "/EHsc"] {
            build.flag_if_supported(flag);
        }
        for (name, value) in DEFINES {
            build.define(name, *value);
        }
        build.compile(if is_cpp { "unone_basisu_cpp" } else { "unone_basisu_c" });
    }
}
