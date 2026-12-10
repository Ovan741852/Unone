//! The static, self-contained SVG subset every native image route accepts:
//! UI images, the startup logo and world textures share these checks.
use crate::R;

/// Parse `bytes` as static SVG. Diagnostics start with `code` (`UI_SVG`,
/// `NATIVE_TEXTURE_SVG`) and a kind: `_LIMIT`, `_INVALID`, `_UNSUPPORTED` or
/// `_EXTERNAL_RESOURCE`. Rejects documents over 8 MiB or 10000 XML nodes and
/// features that would otherwise disappear silently or resolve outside the
/// hash-verified content package.
pub(crate) fn parse_static_svg(bytes: &[u8], options: &resvg::usvg::Options<'_>, code: &str) -> R<resvg::usvg::Tree> {
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(format!("{code}_LIMIT: maximum 8 MiB"));
    }
    let source = std::str::from_utf8(bytes).map_err(|e| format!("{code}_INVALID: {e}"))?;
    let doc = roxmltree::Document::parse(source).map_err(|e| format!("{code}_INVALID: {e}"))?;
    if doc.root_element().tag_name().name() != "svg" {
        return Err(format!("{code}_INVALID: expected svg root"));
    }
    if doc.descendants().count() > 10000 {
        return Err(format!("{code}_LIMIT: maximum 10000 XML nodes"));
    }
    for node in doc.descendants().filter(|n| n.is_element()) {
        let name = node.tag_name().name();
        if matches!(
            name,
            "script"
                | "foreignObject"
                | "animate"
                | "animateMotion"
                | "animateTransform"
                | "set"
                | "image"
                | "style"
        ) {
            return Err(format!(
                "{code}_UNSUPPORTED: <{name}>; use static shapes/inline presentation attributes or a PNG companion"
            ));
        }
        for a in node.attributes() {
            check_attribute(a.name(), a.value(), code)?;
        }
    }
    resvg::usvg::Tree::from_data(bytes, options).map_err(|e| format!("{code}_INVALID: {e}"))
}

/// [`parse_static_svg`] with UI diagnostics, keeping no tree.
pub(crate) fn validate_svg(bytes: &[u8], options: &resvg::usvg::Options<'_>) -> R<()> {
    parse_static_svg(bytes, options, "UI_SVG").map(drop)
}

/// No event attributes, and every `href`/`url()` names an internal `#id`.
fn check_attribute(name: &str, value: &str, code: &str) -> R<()> {
    if name.starts_with("on") {
        return Err(format!("{code}_UNSUPPORTED: event attribute {name}"));
    }
    if name == "href" && !value.starts_with('#') {
        return Err(format!("{code}_EXTERNAL_RESOURCE: href must be an internal #id"));
    }
    if value.contains('\\') || value.to_ascii_lowercase().contains("@import") {
        return Err(format!("{code}_UNSUPPORTED: CSS escapes/imports"));
    }
    let mut rest = value;
    while let Some(at) = rest.to_ascii_lowercase().find("url(") {
        rest = &rest[at + 4..];
        let end = rest.find(')').ok_or_else(|| format!("{code}_INVALID: unterminated url()"))?;
        let url = rest[..end].trim().trim_matches(['\'', '"']);
        if !url.starts_with('#') {
            return Err(format!("{code}_EXTERNAL_RESOURCE: url() must reference an internal #id"));
        }
        rest = &rest[end + 1..];
    }
    Ok(())
}
