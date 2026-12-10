//! The files a new project starts with.

pub(super) struct InitFileSpec {
    pub(super) project_relative_path: &'static str,
    pub(super) role: &'static str,
    pub(super) bytes: Vec<u8>,
}

pub(super) fn init_artifacts(name: &str) -> Vec<InitFileSpec> {
    let mut files = vec![
        InitFileSpec {
            project_relative_path: "AGENTS.md",
            role: "authoring_instructions",
            bytes: STARTER_AGENTS_MD.to_vec(),
        },
        InitFileSpec {
            project_relative_path: "player.presentation.json",
            role: "player_presentation",
            bytes: json_bytes(serde_json::json!({"renderer_mode": "official", "bloom": true})),
        },
        InitFileSpec {
            project_relative_path: "project.unone.json",
            role: "project_config",
            bytes: starter_config(name),
        },
        InitFileSpec {
            project_relative_path: "scripts/main.luau",
            role: "entry_script",
            bytes: scaffold_script().into_bytes(),
        },
        InitFileSpec {
            project_relative_path: "scenes/main.scene.json",
            role: "main_scene",
            bytes: starter_scene(),
        },
        InitFileSpec {
            project_relative_path: "tests/bootstrap-idle.test.json",
            role: "bootstrap_idle_test",
            bytes: starter_test("bootstrap-idle", serde_json::json!({}), 0.0),
        },
        InitFileSpec {
            project_relative_path: "tests/bootstrap-input.test.json",
            role: "bootstrap_input_test",
            bytes: starter_test("bootstrap-input", serde_json::json!({"Right": true}), 1.0),
        },
    ];
    files.sort_by(|left, right| left.project_relative_path.cmp(right.project_relative_path));
    files
}

/// The starter project.unone.json.
fn starter_config(name: &str) -> Vec<u8> {
    // The starter declares its own concrete needs, independent of the global
    // defaults retained for existing projects or any particular SDK runtime.
    let systems: std::collections::BTreeMap<String,bool> = crate::systems::search("").into_iter()
        .filter(|system|system.optional)
        .map(|system|{
            let enabled=matches!(system.id.as_str(),"camera2d"|"ui"|"particle");
            (system.id,enabled)
        }).collect();
    let mut bytes = serde_json::to_vec_pretty(&serde_json::json!({
        "name": name,
        "entry_script": "scripts/main.luau",
        "main_scene": "scenes/main.scene.json",
        "systems": systems,
        "input_actions": [],
        "script_time_limit_seconds": 60,
        "performance": {"p95_frame_ms": 16.667},
        "display": {"width": 1280, "height": 720},
        "test_files": [
            "tests/bootstrap-idle.test.json",
            "tests/bootstrap-input.test.json",
        ],
    }))
    .expect("a serde_json::Value is always serializable");
    bytes.push(b'\n');
    bytes
}

/// The starter scene: one entity and a spark effect.
fn starter_scene() -> Vec<u8> {
    json_bytes(serde_json::json!({
        "particle_effects": {"starter_sparks": {
            "version": 1,
            "duration_frames": 120,
            "emitters": [{
                "id": "sparks", "count": 1, "interval_frames": 6, "lifetime_frames": 30,
                "velocity_min": {"x": -0.6, "y": 0.3, "z": 0.0},
                "velocity_max": {"x": 0.6, "y": 0.9, "z": 0.0},
                "size_start": 0.18, "size_end": 0.01,
                "color_start": [1.0, 0.65, 0.12, 1.0],
                "color_end": [1.0, 0.12, 0.0, 0.0],
                "additive": true,
            }],
        }},
        "entities": [{
            "id": "example",
            "transform": {"x": 0.0, "y": 0.0},
        }],
    }))
}

/// A starter test: 60 frames of `input` from seed 42 that end with the
/// example entity at (`x`, 0).
fn starter_test(name: &str, input: serde_json::Value, x: f64) -> Vec<u8> {
    json_bytes(serde_json::json!({
        "name": name,
        "frames": 60,
        "seed": 42,
        "input": input,
        "assertions": [
            {"entity": "example", "field": "transform.x", "equals": x},
            {"entity": "example", "field": "transform.y", "equals": 0.0},
        ],
    }))
}

/// The starter AGENTS.md: how an AI authors a game with Unone.
const STARTER_AGENTS_MD: &[u8] = b"# Game authoring contract\n\nUse Unone's official player and renderer by default. Keep gameplay in Luau and use engine APIs for presentation. Do not obtain a WebGL/OpenGL context or write a separate browser host for an ordinary game.\n\nFind before you build: before writing any new system, effect, tool or integration, run `game find \"<need>\"` in plain words and any language. It searches engine APIs, render passes (fog, AO, bloom, colour grade, vignette, FXAA), systems, official packages, local plugins and the Koncrate plugin marketplace, and lists them in the order to prefer them. Reuse a strong candidate; write new code only when none fits, and say what you searched and rejected.\n\nThe starter explicitly enables camera2d, ui and particle, and disables optional systems it does not use. Core world, input and observation remain required. Enable additional systems only when the game's actual API or scene needs them; inspect `game systems list --json`. Existing projects keep their own declarations and engine defaults.\n\nStart shared UI with `game api search \"UI package\"`, `game api describe ui.components.info` and `game api describe ui.components.create`. Declare the exact reported @unone/ui version in project runtime_packages, and use the typed kit for controls, themes and explicit component surfaces. The official SDK includes docs/ui-components.md. Keep themes, geometry, state and action meanings in game Luau; component children retain authored coordinates.\n\nSearch `game api search \"button click\"` before implementing activation. Use api.input.wasPressed(action) for one activation, isDown(action) for held state and wasReleased(action) for release. These are read-only tick snapshots, not callbacks or consuming event queues. Action names are host key names (`game api describe input.isDown` lists them), actions your UI nodes publish, or names you add to project input_actions; check, run and test fail on any other name, because nothing could ever press it. Every test case needs at least one assertion. Keep canonical EngineApi types; after an SDK upgrade refresh the marked block with `game api typings --update-script scripts/main.luau`. Keep game-owned types and rules outside that block; do not replace the UI or EngineApi with any.\n\nBefore adding effects, run `game api search particle`, `game api describe particle.play`, `game api search shader`, and `game systems list --json`. Author scene `particle_effects` for explosions, thrusters, sparks, smoke, trails and auras. Keep the particle system enabled when using these effects. Custom shaders go through scene `shader_materials` and `api.shader.*`; the engine owns GPU compilation and rendering. For whole-screen looks (AO, fog, bloom, tone mapping, colour grade, vignette, FXAA) declare project render_pipeline passes; the official SDK includes docs/render-pipeline.md. Light 3D content with the scene's lighting field and api.lighting (docs/lighting.md).\n\n`player.presentation.json` selects `renderer_mode: official`. Replace the renderer only as an explicitly selected extension for a stated project requirement, never merely to add effects or shaders: select `renderer_mode: custom`, set `renderer_module`, and list the entry plus local dependencies in `renderer_files`. This trusted Web extension is not a sandbox and does not claim official renderer coverage. Report the selected mode in validation.\n\nRun verify for the scaffold, then `game project preflight --target web` and `game project prepare --target web --output <new-output-directory>` to obtain an official player export and launch descriptor. Inspect SDK availability if preflight reports a missing runtime. The starter tests only check onboarding and movement; add game-specific acceptance and inspect rendered output before delivery.\n";

/// The entry script a new project starts from.
///
/// The engine's Luau runtime has no module require, so a single-file game must
/// carry its own type declarations. Inlining the engine's canonical contract is
/// what makes `game check --types` able to reject a call to an API that does
/// not exist; a scaffold typed `any` reports success for anything.
fn scaffold_script() -> String {
    let types = crate::api_typings_block();
    format!(
        "--!strict
-- Engine type contract, inlined by `project init`.
-- Refresh after upgrades with `game api typings --update-script scripts/main.luau`.
{}

-- Game code starts here. Rules, numbers, ViewModels and save schemas are
-- game-owned; the engine only provides the API declared above.
-- Presentation defaults to the official player. Author scene particle_effects
-- and use api.particle for VFX; use api.shader for custom materials.
-- Discover contracts with `game api search particle` / `game api search shader`.
-- For UI, search `game api search \"UI package\"` / `game api search \"button click\"`.
-- Use api.input.wasPressed(action) for one activation; isDown(action) is held state.
local Game = {{}}

function Game.start(api: EngineApi)
    api.particle.play(\"starter_sparks\", {{x = 0, y = 0, z = 0}}, 42)
end

function Game.update(api: EngineApi, dt: number)
    if api.input.isDown(\"Right\") then
        local position = api.entity.getPosition(\"example\")
        position.x += dt
        api.entity.setPosition(\"example\", position)
    end
end

return Game
",
        types.trim()
    )
}

pub(super) fn json_bytes(value: serde_json::Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(&value).expect("a serde_json::Value is serializable");
    bytes.push(b'\n');
    bytes
}
