//! `game preview`: a diagnostic native window over the real runtime, with a
//! loopback developer panel (tools). It draws flat silhouettes; the official
//! native player owns full presentation.
use std::{path::Path, process::ExitCode};

use anyhow::Result;
use unone_engine::EngineRuntime;
use winit::event_loop::EventLoop;

mod app;
mod assets;
mod clock;
mod geometry;
mod renderer;
mod tools;

pub fn run(project: &Path, watch: bool, tools_port: u16) -> Result<ExitCode> {
    let runtime = EngineRuntime::load(project)
        .map_err(|diagnostic| anyhow::anyhow!("{}: {}", diagnostic.code, diagnostic.explanation))?;
    report_host_assets(project);
    let event_loop = EventLoop::new()?;
    let tools = tools::NativeTools::start(tools_port, event_loop.create_proxy())?;
    let mut app = app::PreviewApp::new(runtime, watch, tools);
    event_loop.run_app(&mut app)?;
    Ok(ExitCode::SUCCESS)
}

/// Resolve and decode the project's declared textures before the window
/// opens, and report each. The preview itself draws silhouettes; the native
/// player owns textured presentation.
fn report_host_assets(project: &Path) {
    let assets = assets::load_textures(project);
    for texture in assets.textures.values() {
        eprintln!(
            "unone preview: asset resolved {} sha256={} bytes={} decoded={}x{}",
            texture.id, texture.sha256, texture.size_bytes, texture.width, texture.height
        );
    }
    for note in &assets.notes {
        eprintln!("unone preview: asset unresolved {note}");
    }
    if !assets.textures.is_empty() {
        eprintln!(
            "unone preview: {} texture(s) decoded; CLI preview uses deterministic mesh silhouettes",
            assets.textures.len()
        );
    }
}
