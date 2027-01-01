//! The fonts for text whose package names no font of its own, and for characters its own lack: the device's, and those the
//! App around the player lends it.
use std::{path::PathBuf, sync::{Mutex, PoisonError}};

use resvg::usvg::fontdb::{Database, ID};

/// The folder of the App's fonts.
static LENT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Every player that starts from now on may use the fonts in `folder`.
pub(crate) fn lend(folder: Option<PathBuf>) {
    *LENT.lock().unwrap_or_else(PoisonError::into_inner) = folder;
}

/// A missing character takes the first face that has it. iOS keeps its Chinese font in a form nothing but the system reads,
/// and the others it has are Japanese and Korean and lack many a Chinese character: there the App's come first.
pub(crate) fn load(fonts: &mut Database) {
    let lent = LENT.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if cfg!(target_os = "ios") { load_lent(fonts, &lent); }
    load_installed(fonts);
    if !cfg!(target_os = "ios") { load_lent(fonts, &lent); }
    // Apple's last resort "has" every character, as a box: whole words became boxes for one that is missing.
    let boxes: Vec<ID> = fonts.faces().filter(|face| face.families.iter().any(|(family, _)| family == ".LastResort")).map(|face| face.id).collect();
    for face in boxes { fonts.remove_face(face); }
}

fn load_lent(fonts: &mut Database, folder: &Option<PathBuf>) {
    if let Some(folder) = folder { fonts.load_fonts_dir(folder); }
}

#[cfg(not(target_os = "android"))]
fn load_installed(fonts: &mut Database) {
    fonts.load_system_fonts();
}

/// fontdb does not look for Android's fonts. A missing character takes the first face that has it, so their order
/// decides the look: Roboto, the Chinese, Japanese or Korean forms of the phone's language, colour emoji, the rest.
/// Every player of the process shares one reading of the folder.
#[cfg(target_os = "android")]
fn load_installed(fonts: &mut Database) {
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
