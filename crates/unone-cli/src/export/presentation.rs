//! The presentation every player export ships: renderer files, fonts, the
//! startup logo and the error policy the player runs.
use anyhow::{Context, Result, ensure};
use std::{fs, path::Path};

use super::{content::push_unique_content_file, inside, replace_required};

/// Write the error policy a player runs into its presentation.json, so the
/// exported player never guesses its own variant. A development player fails
/// fast like every CLI run; a production Web or native player recovers by
/// default.
pub(crate) fn resolve_error_policy(
    presentation: &mut crate::hosts::PresentationSettings,
    files: &mut [(String, Vec<u8>)],
    development: bool,
) -> Result<unone_engine::ErrorPolicy> {
    let policy = if development {
        unone_engine::ErrorPolicy::strict()
    } else {
        presentation.error_policy.unwrap_or(unone_engine::ErrorPolicy::release())
    };
    presentation.error_policy = Some(policy);
    let file = files.iter_mut().find(|(path, _)| path == "content/presentation.json").context("content/presentation.json missing")?;
    file.1 = serde_json::to_vec(&*presentation)?;
    Ok(policy)
}

/// Shared validated host payload and asset bytes for all player exporters.
pub(crate) fn append_presentation(project: &Path, files: &mut Vec<(String, Vec<u8>)>) -> Result<crate::hosts::PresentationSettings> {
    let presentation = crate::hosts::load_presentation(project)?.unwrap_or_default();
    presentation.validate_renderer()?;
    presentation.ui.validate_fonts()?;
    for path in &presentation.renderer_files {
        validate_renderer_file_path(path)?;
        push_unique_content_file(files, format!("content/{path}"), fs::read(inside(project, path)?)?)?;
    }
    for extension in &presentation.render_extensions {
        for path in std::iter::once(&extension.module).chain(&extension.files) {
            validate_renderer_file_path(path)?;
            push_unique_content_file(files, format!("content/{path}"), fs::read(inside(project, path)?)?)?;
        }
    }
    for path in presentation.without_gpu.iter().flat_map(|declared| declared.paths()) {
        validate_renderer_file_path(path)?;
        push_unique_content_file(files, format!("content/{path}"), fs::read(inside(project, path)?)?)?;
    }
    ensure!(
        presentation.job_policy.max_workers <= 4 && presentation.job_policy.memory_budget_mb <= 1024,
        coded!("JOB_POLICY_INVALID", "max_workers must be 0..4 and memory_budget_mb 0..1024")
    );
    if let Some(path) = &presentation.ui.font_source {
        append_font(project, path, files)?;
    }
    for face in &presentation.ui.fonts {
        append_font(project, &face.source, files)?;
    }
    if let Some(logo) = presentation.startup.as_ref().and_then(|startup| startup.logo.as_ref()) {
        let bytes = fs::read(inside(project, logo).with_context(|| coded!("STARTUP_LOGO_MISSING", "{logo}"))?)?;
        crate::hosts::validate_startup_logo(logo, &bytes)?;
        push_unique_content_file(files, format!("content/{logo}"), bytes)?;
    }
    push_unique_content_file(files, "content/presentation.json".into(), serde_json::to_vec(&presentation)?)?;
    Ok(presentation)
}

const STARTUP_LOGO_BEGIN: &str = "<!--UNONE_STARTUP_LOGO-->";
const STARTUP_LOGO_END: &str = "<!--/UNONE_STARTUP_LOGO-->";
const STARTUP_THEME: &str = "/*UNONE_STARTUP_THEME*/";

/// Writes the project's startup screen into the player page, so the logo and
/// background show before any script loads. scripts/web-export-host.mjs
/// applies the same rules for source refreshes.
pub(super) fn apply_startup_screen(mut index: String, startup: Option<&crate::hosts::StartupScreen>, name: &str) -> Result<String> {
    let Some(startup) = startup else { return Ok(index) };
    if let Some(logo) = &startup.logo {
        ensure!(
            index.matches(STARTUP_LOGO_BEGIN).count() == 1 && index.matches(STARTUP_LOGO_END).count() == 1,
            coded!("PLAYER_TEMPLATE_CONTRACT_CHANGED", "expected one startup logo region")
        );
        let (begin, end) = (index.find(STARTUP_LOGO_BEGIN).unwrap(), index.find(STARTUP_LOGO_END).unwrap() + STARTUP_LOGO_END.len());
        ensure!(begin < end, coded!("PLAYER_TEMPLATE_CONTRACT_CHANGED", "startup logo region is out of order"));
        index.replace_range(
            begin..end,
            &format!("<img class=\"unone-startup-logo\" src=\"content/{}\" alt=\"{}\">", html_attribute(logo), html_attribute(name)),
        );
    }
    if let Some(background) = &startup.background {
        // The page's own colours suit its dark default; a light background also
        // gets the theme's darker bar and error colours (unone_engine::StartupTheme).
        let theme = unone_engine::StartupTheme::for_background(Some(background))?;
        let color = unone_engine::hex_color;
        let mut css = format!("#unone-startup{{--startup-bg:{};--startup-fg:{}", color(theme.background), color(theme.foreground));
        if theme.is_light() {
            css += &format!(";--startup-accent:{};--startup-error:{}", color(theme.accent), color(theme.error));
        }
        css.push('}');
        index = replace_required(index, STARTUP_THEME, &css)?;
    }
    Ok(index)
}

fn html_attribute(value: &str) -> String {
    value.replace('&', "&amp;").replace('"', "&quot;").replace('\'', "&#39;").replace('<', "&lt;").replace('>', "&gt;")
}

fn append_font(project: &Path, path: &str, files: &mut Vec<(String, Vec<u8>)>) -> Result<()> {
    ensure!(
        !path.is_empty()
            && !path.contains(['\\', ':', '%', '?', '#'])
            && !path.chars().any(char::is_control)
            && !path.starts_with('/')
            && path.split('/').all(|part| !part.is_empty() && part != "." && part != ".."),
        coded!("UI_FONT_PATH_INVALID", "fonts must use safe project-relative forward-slash paths: {path}")
    );
    let bytes = fs::read(inside(project, path)?)?;
    ensure!(!bytes.is_empty(), coded!("UI_FONT_EMPTY", "packaged font must not be empty: {path}"));
    push_unique_content_file(files, format!("content/{path}"), bytes)
}

fn validate_renderer_file_path(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty()
            && !path.contains(['\\', ':', '%', '?', '#'])
            && !path.chars().any(char::is_control)
            && !path.starts_with('/')
            && path.split('/').all(|part| !part.is_empty() && part != "." && part != ".."),
        coded!("RENDERER_PATH_INVALID", "custom renderer files must use safe project-relative forward-slash paths: {path}")
    );
    Ok(())
}
