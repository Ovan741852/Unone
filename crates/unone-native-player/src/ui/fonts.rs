//! The fonts UI text is shaped and drawn with.
use std::{collections::HashMap, sync::{Arc, Mutex, PoisonError}};

use resvg::usvg::{self, FontResolver, fontdb::{Database, ID, Source}};
use skrifa::MetadataProvider;

use crate::{Package, R};

/// The package's faces and the installed ones, and the family text takes when it names none.
pub(super) struct Fonts {
    options: usvg::Options<'static>,
    open: Open,
    family: String,
}

/// The faces, with the files of those that text was set in kept open. Else a file is opened, mapped and let go four times
/// for every letter that is laid out, which takes ten times as long as the rest of it.
#[derive(Clone)]
struct Open(Arc<Mutex<Arc<Database>>>);

impl Open {
    /// Text is set in `face`, one of `fonts`, which then are these.
    fn keep(&self, face: ID, fonts: &mut Arc<Database>) {
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if open.face(face).is_some_and(|face| matches!(face.source, Source::File(_))) {
            // Sound while nobody writes to the file: an installed font is replaced, not changed.
            unsafe { Arc::make_mut(&mut open).make_shared_face_data(face) };
        }
        *fonts = Arc::clone(&open);
    }

    /// How text finds its faces: the one it names, and others for characters that one lacks.
    fn resolver(&self) -> FontResolver<'static> {
        let (named, missing) = (FontResolver::default_font_selector(), fallback());
        let (open, too) = (self.clone(), self.clone());
        FontResolver {
            select_font: Box::new(move |font, fonts| named(font, fonts).inspect(|face| open.keep(*face, fonts))),
            select_fallback: Box::new(move |letter, tried, fonts| missing(letter, tried, fonts).inspect(|face| too.keep(*face, fonts))),
        }
    }
}

fn load_font(
    options: &mut usvg::Options<'_>,
    package: &Package,
    path: &str,
    alias: Option<(&str, u16)>,
) -> R<()> {
    if !crate::safe_package_path(path) {
        return Err("UI_FONT_PATH_INVALID".into());
    }
    let bytes = package.get(&format!("content/{path}"))?;
    if !(bytes.starts_with(b"\0\x01\0\0")
        || bytes.starts_with(b"OTTO")
        || (alias.is_none() && bytes.starts_with(b"ttcf")))
    {
        return Err(format!(
            "UI_FONT_FORMAT_UNSUPPORTED: {path}; package a TTF or OTF font"
        ));
    }
    let db = options.fontdb_mut();
    let ids = db.load_font_source(usvg::fontdb::Source::Binary(std::sync::Arc::new(
        bytes.to_vec(),
    )));
    if ids.is_empty() {
        return Err(format!("UI_FONT_INVALID: {path}; no readable font faces"));
    }
    if let Some((family, weight)) = alias {
        for id in ids {
            let mut face = db.face(id).expect("just loaded font face").clone();
            face.families = vec![(
                family.to_owned(),
                usvg::fontdb::Language::English_UnitedStates,
            )];
            face.weight = usvg::fontdb::Weight(weight);
            db.remove_face(id);
            db.push_face_info(face);
        }
    }
    Ok(())
}

/// The face for a character that the faces tried so far lack. Each answer is kept: to find it may take opening every
/// font of the device, of which a phone has hundreds, and every text with such a character asks.
fn fallback() -> usvg::FallbackSelectionFn<'static> {
    type Asked = (char, Vec<ID>);
    let known: Mutex<HashMap<Asked, Option<ID>>> = Mutex::default();
    Box::new(move |letter, tried: &[ID], fonts: &mut Arc<Database>| {
        let known = || known.lock().unwrap_or_else(PoisonError::into_inner);
        let asked = (letter, tried.to_vec());
        let found = known().get(&asked).copied();
        found.unwrap_or_else(|| {
            let face = face_with(letter, tried, fonts);
            known().insert(asked, face);
            face
        })
    })
}

/// The first family that has the letter, in the weight nearest to the text's own.
fn face_with(letter: char, tried: &[ID], fonts: &Database) -> Option<ID> {
    let has = |face: ID| fonts.with_face_data(face, |data, at| Some(skrifa::FontRef::from_index(data, at).ok()?.charmap().map(letter)?.to_u32() != 0)).flatten() == Some(true);
    let fits = |face: ID| !tried.contains(&face) && has(face);
    let first = fonts.faces().find(|face| fits(face.id))?;
    let text = fonts.face(*tried.first()?)?.weight.0;
    let family = fonts.faces().filter(|face| face.families.first().map(|family| &family.0) == first.families.first().map(|family| &family.0) && face.style == first.style && face.stretch == first.stretch);
    family.filter(|face| fits(face.id)).min_by_key(|face| face.weight.0.abs_diff(text)).map(|face| face.id)
}

impl Fonts {
    /// Load the package's UI fonts, then the installed ones.
    pub(super) fn new(package: &Package) -> R<Self> {
        let mut options = usvg::Options::default();
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let presentation: serde_json::Value =
            serde_json::from_slice(&package.get("content/presentation.json")?)
                .map_err(|e| e.to_string())?;
        if let Some(path) = presentation["ui"]["font_source"].as_str() {
            load_font(&mut options, package, path, None)?;
        }
        if let Some(fonts) = presentation["ui"]["fonts"].as_array() {
            let mut pairs = std::collections::BTreeSet::new();
            for font in fonts {
                let family = font["family"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("UI_FONT_INVALID: fonts[].family is required")?;
                let source = font["source"]
                    .as_str()
                    .ok_or("UI_FONT_INVALID: fonts[].source is required")?;
                let weight = font
                    .get("weight")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(400);
                if !(100..=900).contains(&weight) || !pairs.insert((family.to_owned(), weight)) {
                    return Err("UI_FONT_INVALID: catalog family/weight pairs must be unique; weights are integers from 100 to 900".into());
                }
                load_font(&mut options, package, source, Some((family, weight as u16)))?;
            }
        }
        // Project faces take precedence over installed fonts with the same name.
        crate::system_fonts::load(options.fontdb_mut());
        let family = presentation["ui"]["font_family"]
            .as_str()
            .or_else(|| presentation["ui"]["fonts"][0]["family"].as_str())
            .unwrap_or("sans-serif")
            .to_owned();
        let open = Open(Arc::new(Mutex::new(Arc::clone(&options.fontdb))));
        options.font_resolver = open.resolver();
        Ok(Self { options, open, family })
    }

    /// What SVG is read with: the faces, and no pictures from outside.
    pub(super) fn options(&self) -> &usvg::Options<'static> {
        &self.options
    }

    /// The faces that letters were laid out with.
    pub(super) fn faces(&self) -> Arc<Database> {
        Arc::clone(&self.open.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The default font family.
    pub(super) fn family(&self) -> &str {
        &self.family
    }

    pub(super) fn is_empty(&self) -> bool {
        self.options.fontdb.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_character_takes_the_first_family_that_has_it_in_the_weight_of_the_text() {
        let mut fonts = Database::new();
        let mut load = |file: &str| {
            fonts.load_font_file(format!("../../_Games/observatory-settings/fonts/{file}")).unwrap();
            fonts.faces().last().unwrap().id
        };
        let [thin, bold, _, chinese, strong] = ["BarlowCondensed-Regular.ttf", "BarlowCondensed-Bold.ttf", "ShareTechMono-Regular.ttf", "NotoSansTC-Regular.ttf", "NotoSansTC-Bold.ttf"].map(&mut load);
        let (ask, mut fonts) = (fallback(), Arc::new(fonts));
        for _ in 0..2 {
            assert_eq!([thin, bold].map(|text| ask('中', &[text], &mut fonts)), [Some(chinese), Some(strong)]);
            assert_eq!(ask('中', &[thin, chinese, strong], &mut fonts), None, "the others lack it");
            assert_eq!(ask('a', &[chinese], &mut fonts), Some(thin));
        }
    }
}
