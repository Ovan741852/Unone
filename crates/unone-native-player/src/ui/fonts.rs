//! The fonts UI text is shaped and drawn with.
use resvg::usvg;

use crate::{Package, R};

/// The package's faces and the installed ones, and the family text takes when it names none.
pub(super) struct Fonts {
    options: usvg::Options<'static>,
    family: String,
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
        Ok(Self { options, family })
    }

    /// What SVG is read with: the faces, and no pictures from outside.
    pub(super) fn options(&self) -> &usvg::Options<'static> {
        &self.options
    }

    /// The default font family.
    pub(super) fn family(&self) -> &str {
        &self.family
    }

    pub(super) fn is_empty(&self) -> bool {
        self.options.fontdb.is_empty()
    }
}
