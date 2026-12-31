//! Making a game ready before it is opened. A phone's driver takes seconds for the programs of a game it has never
//! drawn, and the first picture waits for them. So while the player looks at the game's page, or waits for the end of
//! its download, the game runs for a moment without a window and without a sound, to see what it is drawn with; those
//! programs are built, and the player that opens the game takes them over (render::ahead).
use std::time::{Duration, Instant};

use crate::{PackageLoader, R, Settings, game::{Game, read_presentation}, render::ahead::{Ahead, Turn}, save};

/// How far the game runs for what comes after its first picture, and for how long at most.
const TICKS: usize = 60;
const RUNNING: Duration = Duration::from_millis(500);

/// Needs what the game starts with: its metadata, its scripts and the data they read. A picture, a sound, a font or a
/// model may be missing.
#[cfg(any(embedded, test))]
pub(crate) fn prepare<F>(read: F, settings: Settings, store: save::Store, startup: Option<Vec<String>>) -> R<()>
where
    F: FnMut(&str) -> R<Vec<u8>> + Send + 'static,
{
    prepare_opened(PackageLoader::open_with_startup(read, startup)?, settings, store)
}

/// The same for a package whose manifest was read.
pub(crate) fn prepare_opened<F>(package: PackageLoader<F>, mut settings: Settings, store: save::Store) -> R<()>
where
    F: FnMut(&str) -> R<Vec<u8>> + Send + 'static,
{
    let turn = Turn::begin(package.digest());
    let package = package.finish()?;
    let Some(ahead) = Ahead::open(&package.0, turn)? else { return Ok(()) };
    let presentation = read_presentation(&package.0)?;
    let mut game = Game::start(package, &presentation, &mut settings, store)?;
    ahead.build_seen(game.snapshot())?;
    let foreseen = ahead.foresee(game.snapshot())?;
    std::thread::scope(|scope| {
        let building = scope.spawn(|| ahead.build_foreseen(&foreseen));
        run_on(&mut game, &ahead)?;
        building.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })?;
    ahead.build_rest(game.snapshot())
}

/// Runs the game for what comes after its first picture.
fn run_on(game: &mut Game, ahead: &Ahead) -> R<()> {
    let begun = Instant::now();
    for _ in 0..TICKS {
        if ahead.over() || begun.elapsed() > RUNNING {
            break;
        }
        game.run_idle()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{hash, render::ahead::{built, take}};

    /// Draws a shield seen from the start, has a storm nobody sees yet, and says that there will be rain.
    const SCRIPT: &str = "return {
        start = function(api)
            local corners, order = buffer.create(3 * 36), buffer.create(3 * 4)
            for i = 0, 2 do buffer.writeu32(order, i * 4, i) end
            api.geometry3d.set('shield', {vertices = corners, indices = order, material = {shader = 'shield'}})
            api.geometry3d.set('storm', {vertices = corners, indices = order, material = {shader = 'storm', blend = 'additive'}})
            api.geometry3d.setVisible('storm', false)
        end,
        update = function(api) end,
    }";

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn a_game_made_ready_leaves_its_programs_to_the_player_that_opens_it() {
        let material = json!({"fragment": "vec4 unoneShade(vec2 uv, vec4 color) { return color; }"});
        let mut rain = material.clone();
        rain["blend"] = json!("additive");
        // Only a timed effect has an age: guessed as a mesh, it cannot be built.
        let smoke = json!({"fragment": "vec4 unoneShade(vec2 uv, vec4 color) { return color * fx_age; }"});
        let project = json!({
            "config": {"name": "ready", "entry_script": "main.luau"},
            "scene": {"shader_materials": {"shield": material, "storm": material, "rain": rain, "smoke": smoke}},
            "script": SCRIPT,
        })
        .to_string()
        .into_bytes();
        let listed = json!([{"path": "content/project.json", "bytes": project.len(), "sha256": hash(&project)}]);
        let manifest = json!({"files": listed}).to_string().into_bytes();
        let digest = hash(&manifest);
        let read = move |path: &str| match path {
            "export.json" => Ok(manifest.clone()),
            "content/project.json" => Ok(project.clone()),
            _ => Err(format!("NATIVE_FILE_MISSING: {path}")),
        };
        let nowhere = || save::Store::ReadOnly(std::env::temp_dir().join("unone-nothing-is-saved-here"));
        prepare(read, Settings::default(), nowhere(), Some(Vec::new())).unwrap();
        assert!(take("another package").is_none());
        // The rain says how it is drawn, and so meshes without a shader are built in all eight ways; the shield and the storm
        // say nothing, and are guessed in three.
        assert_eq!(take(&digest).map(|device| built(&device)), Some(1 + 8 + 3 + 4), "a way the storm is drawn is none of the guesses");
        assert!(take(&digest).is_none(), "one player takes it");
        let early = Turn::begin(&digest);
        assert!(take(&digest).is_none() && early.over(), "a player that opens first does everything itself");
    }
}
