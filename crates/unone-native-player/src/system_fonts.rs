//! The device's own fonts, for text whose package names no font of its own.
use resvg::usvg::fontdb::Database;

#[cfg(not(target_os = "android"))]
pub(crate) fn load(fonts: &mut Database) {
    fonts.load_system_fonts();
}

/// fontdb does not look for Android's fonts. A missing character takes the first face that has it, so their order
/// decides the look: Roboto, the Chinese, Japanese or Korean forms of the phone's language, colour emoji, the rest.
/// Every player of the process shares one reading of the folder.
#[cfg(target_os = "android")]
pub(crate) fn load(fonts: &mut Database) {
    use resvg::usvg::fontdb::{FaceInfo, Source};
    static FACES: std::sync::OnceLock<Vec<FaceInfo>> = std::sync::OnceLock::new();
    let faces = FACES.get_or_init(|| {
        let language = language();
        let cjk = match language.get(..2) {
            Some("ja") => "CJK JP",
            Some("ko") => "CJK KR",
            Some("zh") if !["Hant", "TW", "HK", "MO"].iter().any(|t| language.contains(t)) => "CJK SC",
            _ => "CJK TC",
        };
        let mut all = Database::new();
        all.load_fonts_dir("/system/fonts");
        let mut faces: Vec<_> = all.faces().cloned().map(|face| {
            let file = match &face.source {
                Source::File(path) | Source::SharedFile(path, _) => path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                Source::Binary(_) => String::new(),
            };
            let family = face.families.first().map_or("", |f| f.0.as_str());
            let rank = if file.starts_with("Roboto-") { 0 }
                else if family.contains("Sans") && family.contains(cjk) { 1 }
                else if family.contains("Sans CJK") { 2 }
                else if file.starts_with("NotoColorEmoji") { 3 }
                else if !file.contains("Serif") && !file.contains("Mono") { 4 }
                else { 5 };
            ((rank, file, face.index), face)
        }).collect();
        faces.sort_by(|a, b| a.0.cmp(&b.0));
        faces.into_iter().map(|(_, face)| face).collect()
    });
    for face in faces {
        fonts.push_face_info(face.clone());
    }
    // An unknown family ends at "serif"; a phone shows its plain font then.
    fonts.set_sans_serif_family("Roboto");
    fonts.set_serif_family("Roboto");
    fonts.set_monospace_family("Droid Sans Mono");
}

/// The phone's language, such as zh-Hant-TW.
#[cfg(target_os = "android")]
fn language() -> String {
    use std::ffi::{CStr, c_char, c_int};
    unsafe extern "C" {
        fn __system_property_get(name: *const c_char, value: *mut c_char) -> c_int;
    }
    for name in [c"persist.sys.locale", c"ro.product.locale"] {
        let mut value = [0 as c_char; 92];
        if unsafe { __system_property_get(name.as_ptr(), value.as_mut_ptr()) } > 0 {
            return unsafe { CStr::from_ptr(value.as_ptr()) }.to_string_lossy().into_owned();
        }
    }
    String::new()
}
