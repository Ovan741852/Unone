//! The embedded player in a real window, far off the screen: one that is hidden is given no frames.
use std::{ffi::c_void, path::PathBuf, ptr::NonNull, time::{Duration, Instant}};

use serde_json::json;
use sha2::{Digest, Sha256};
use winit::dpi::PhysicalSize;

use super::EmbeddedPlayer;

const SIZE: PhysicalSize<u32> = PhysicalSize::new(320, 180);
const SCRIPT: &str = "return {start = function(api) end, update = function(api, dt) end}";

fn window() -> NonNull<c_void> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32,
            parent: *mut c_void, menu: *mut c_void, instance: *mut c_void, more: *mut c_void) -> *mut c_void;
    }
    const WS_POPUP_VISIBLE: u32 = 0x9000_0000;
    const WS_EX_TOOLWINDOW_NOACTIVATE: u32 = 0x0800_0080;
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let none = std::ptr::null_mut();
    let window = unsafe { CreateWindowExW(WS_EX_TOOLWINDOW_NOACTIVATE, class.as_ptr(), class.as_ptr(), WS_POPUP_VISIBLE, -9000, -9000, SIZE.width as i32, SIZE.height as i32, none, none, none, none) };
    NonNull::new(window).expect("a window")
}

/// A small exported game on the disk.
fn package() -> PathBuf {
    let base = std::env::temp_dir().join(format!("unone-embed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("content")).unwrap();
    let project = json!({"config": {"name": "rests", "entry_script": "main.luau"}, "script": SCRIPT}).to_string();
    let files = [("content/project.json", project), ("content/assets.json", json!({"assets": []}).to_string()), ("content/presentation.json", "{}".into())];
    let listed = files.map(|(path, text)| {
        std::fs::write(base.join(path), &text).unwrap();
        json!({"path": path, "bytes": text.len(), "sha256": format!("{:x}", Sha256::digest(&text))})
    });
    std::fs::write(base.join("export.json"), json!({"files": listed}).to_string()).unwrap();
    std::fs::write(base.join("native-player.json"), "{}").unwrap();
    base
}

fn drawn(player: &EmbeddedPlayer) -> u64 {
    super::unone_player_presented_frames(player)
}

/// Draws until `more` frames were shown.
fn play(player: &mut EmbeddedPlayer, more: u64) {
    let (begun, until) = (Instant::now(), drawn(player) + more);
    while drawn(player) < until {
        assert!(player.frame(), "{:?}", player.error());
        assert!(begun.elapsed() < Duration::from_secs(20), "it draws nothing: {:?}", player.error());
    }
}

#[test]
fn gpu_a_game_back_from_the_background_still_has_its_pictures() {
    let base = package();
    let mut player = EmbeddedPlayer::start(window(), SIZE, 1., &base, &base.join("data")).unwrap();
    play(&mut player, 3);
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(2, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let picture = |player: &mut EmbeddedPlayer| player.launcher.game_mut().unwrap().set_host_image("host://cover", png.get_ref());
    assert!(picture(&mut player));

    player.rest();
    let before = drawn(&player);
    player.frame();
    assert_eq!(drawn(&player), before, "nothing is drawn in the background");
    assert!(!picture(&mut player));
    player.offer_pictures();
    player.resize(PhysicalSize::new(180, 320), 1.);
    assert!(player.resume(), "the pictures are still there");
    play(&mut player, 3);

    player.suspend();
    assert!(!player.resume(), "nothing stays of a game something else took the place of");
    play(&mut player, 3);

    player.rest();
    player.suspend();
    assert!(!player.resume(), "nor when it rested first");
    play(&mut player, 3);
    assert_eq!(player.error(), None);
    drop(player);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
#[ignore = "requires a native GPU; run explicitly on a verified host"]
fn gpu_a_host_can_ask_what_the_game_takes() {
    let base = package();
    let mut player = EmbeddedPlayer::start(window(), SIZE, 1., &base, &base.join("data")).unwrap();
    play(&mut player, 3);
    let mut load = || {
        let text = crate::embed::unone_player_load(&mut player);
        assert!(!text.is_null());
        let load: serde_json::Value = serde_json::from_slice(unsafe { std::ffi::CStr::from_ptr(text) }.to_bytes()).unwrap();
        unsafe { crate::embed::unone_player_free_string(text) };
        play(&mut player, 24);
        load
    };
    assert!(load()["gpu_ms"].is_null(), "nobody asked before");
    let second = load();
    assert!(second["gpu_ms_most"].as_f64() >= second["gpu_ms"].as_f64() && second["gpu_ms"].as_f64() > Some(0.), "{second}");
    assert!(second["script_bytes"].as_u64() > Some(0) && second["draws"].is_u64(), "{second}");
    drop(player);
    let _ = std::fs::remove_dir_all(base);
}
