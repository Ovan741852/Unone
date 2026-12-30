//! What an id and an asset id of a screen look like.

pub(super) fn ensure_non_empty(label: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("ui.setRoot {label} must not be empty"));
    }
    Ok(())
}

pub(super) fn ensure_asset_id(value: &str) -> Result<(), String> {
    ensure_non_empty("image asset", value)?;
    let Some((scheme, path)) = value.split_once("://") else {
        return Err("ui.setRoot image asset must be a stable id such as asset://ui/logo, not a project path or URL".to_string());
    };
    if scheme.is_empty()
        || !scheme.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.'))
        || path.trim().is_empty()
        || matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https" | "file" | "data")
    {
        return Err("ui.setRoot image asset must be a stable non-URL id such as asset://ui/logo".to_string());
    }
    Ok(())
}
