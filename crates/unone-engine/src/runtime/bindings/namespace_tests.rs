//! What the API keeps while it moves onto `Namespace`: every live function is
//! registered with a kind or listed as not moved yet, the escape hatches and
//! that list only shrink, and migrated files have no way around the
//! namespace to the simulation.
use super::{Kind, RawKind, Registered};
use std::collections::{BTreeMap, BTreeSet};

/// Files whose every function registers through `Namespace`, with the
/// namespaces each builds. Adding a file here covers the source check.
/// (assets.rs also places `load` and `registerLoader`, which assets_load.rs
/// builds and UNMIGRATED lists, with `Namespace::unmigrated`.)
const MIGRATED: &[(&str, &str, &[&str])] = &[
    ("application.rs", include_str!("application.rs"), &["application"]),
    ("assets.rs", include_str!("assets.rs"), &["assets"]),
    ("audio.rs", include_str!("audio.rs"), &["audio"]),
    ("camera.rs", include_str!("camera.rs"), &["camera", "camera3d"]),
    ("entity.rs", include_str!("entity.rs"), &["entity"]),
    ("geometry3d.rs", include_str!("geometry3d.rs"), &["geometry3d"]),
    ("heightfield.rs", include_str!("heightfield.rs"), &["heightfield"]),
    ("host_time.rs", include_str!("host_time.rs"), &["hostTime"]),
    ("input.rs", include_str!("input.rs"), &["input"]),
    ("jobs.rs", include_str!("jobs.rs"), &["jobs"]),
    ("lighting.rs", include_str!("lighting.rs"), &["lighting"]),
    // The root function api.log, whose path is just "log".
    ("log.rs", include_str!("log.rs"), &["log"]),
    ("material.rs", include_str!("material.rs"), &["material"]),
    ("network.rs", include_str!("network.rs"), &["network"]),
    ("observation.rs", include_str!("observation.rs"), &["observation"]),
    ("physics.rs", include_str!("physics.rs"), &["physics", "physics3d"]),
    ("presentation.rs", include_str!("presentation.rs"), &["animation", "effect", "instances3d", "particle"]),
    ("profile.rs", include_str!("profile.rs"), &["profile"]),
    ("random.rs", include_str!("random.rs"), &["random"]),
    ("render.rs", include_str!("render.rs"), &["render"]),
    ("save.rs", include_str!("save.rs"), &["save"]),
    ("shader.rs", include_str!("shader.rs"), &["shader"]),
    ("sprite.rs", include_str!("sprite.rs"), &["sprite"]),
    ("texture.rs", include_str!("texture.rs"), &["texture"]),
];
/// Changes that do not refuse inside a UI view yet: a debt list that only
/// shrinks. Its length may not pass [`CHANGE_ALLOWED_IN_VIEW_CEILING`]; lower
/// the ceiling when an entry leaves, never raise it (a new change refuses
/// inside a view: `change`).
const CHANGE_ALLOWED_IN_VIEW_CEILING: usize = 49;
const CHANGE_ALLOWED_IN_VIEW: &[&str] = &[
    "application.requestQuit",
    "application.setEscapeBehavior",
    "camera.setPosition",
    "camera.setProjection",
    "camera.setZoom",
    "camera3d.setPosition",
    "camera3d.setTarget",
    "geometry3d.remove",
    "geometry3d.set",
    "geometry3d.setTransform",
    "geometry3d.setTransforms",
    "geometry3d.setVisible",
    "heightfield.remove",
    "heightfield.set",
    "heightfield.update",
    "hostTime.sample",
    "instances3d.remove",
    "instances3d.set",
    "jobs.cancel",
    "jobs.register",
    "jobs.reset",
    "jobs.submit",
    "jobs.take",
    "network.close",
    "network.open",
    "network.send",
    "physics.applyImpulse",
    "physics3d.addBody",
    "physics3d.addForce",
    "physics3d.addJoint",
    "physics3d.addTorque",
    "physics3d.applyImpulse",
    "physics3d.applyTorqueImpulse",
    "physics3d.castShape",
    "physics3d.clearForces",
    "physics3d.moveKinematic",
    "physics3d.overlap",
    "physics3d.raycast",
    "physics3d.removeBody",
    "physics3d.removeJoint",
    "physics3d.setAngularVelocity",
    "physics3d.setGravity",
    "physics3d.setVelocity",
    "physics3d.teleport",
    "shader.clearMaterial",
    "shader.setMaterial",
    "shader.setTexture",
    "shader.setUniform",
    "texture.remove",
];
/// Functions that read their own Luau arguments: what each does, and why it
/// cannot decode them first. Not a debt list: a new function that calls Luau
/// or keeps Luau values belongs here, so every addition needs its reason
/// reviewed.
const RAW: &[(&str, RawKind, &str)] = &[
    ("camera.setTransform", RawKind::ChangeAllowedInView, "reads the transform table while it decides and changes the camera"),
    ("jobs.schedule", RawKind::ChangeAllowedInView, "keeps its two Luau callbacks in the VM's registry"),
    ("observation.array", RawKind::Read, "returns the caller's own table, marked in the VM's array registry"),
    ("profile.span", RawKind::Note, "calls the game's work function and returns its results"),
    ("sprite.commit", RawKind::Change, "reads a handle userdata holding a lease that is not Send"),
    ("sprite.getCommit", RawKind::Read, "reads its entity id after it borrows the resources and the world"),
    ("sprite.prepare", RawKind::Change, "returns a handle userdata holding a lease that is not Send"),
    ("sprite.release", RawKind::Change, "reads a handle userdata holding a lease that is not Send, after it borrows the resources"),
    ("sprite.status", RawKind::Read, "reads a handle userdata holding a lease that is not Send, after it borrows the resources"),
    ("texture.set", RawKind::ChangeAllowedInView, "reads its data buffer from the table after it borrows the world"),
    ("texture.update", RawKind::ChangeAllowedInView, "reads its data buffer from the table after it borrows the world"),
];
/// Live functions not registered through `Namespace` yet, by path from
/// `api` (`log` is `api.log`): a debt list that only shrinks. A function
/// moved onto `Namespace` leaves it, a new function registers through
/// `Namespace`, and its length may not pass [`UNMIGRATED_CEILING`]; lower the
/// ceiling when an entry leaves, never raise it.
const UNMIGRATED_CEILING: usize = 38;
const UNMIGRATED: &[&str] = &[
    "assets.load",
    "assets.registerLoader",
    "bytes.equals",
    "bytes.equalsRange",
    "bytes.freeze",
    "bytes.isFrozen",
    "bytes.snapshot",
    "bytes.span",
    "bytes.yuv420ToRgba",
    "debug.register",
    "debug.registerTab",
    "debug.set",
    "projected.getViewport",
    "projected.remove",
    "projected.set",
    "projected.setFrame",
    "projected.setWorldVisible",
    "spatial.cancel",
    "spatial.create",
    "spatial.destroy",
    "spatial.info",
    "spatial.lastDiagnostic",
    "spatial.pack",
    "spatial.profile",
    "spatial.submit",
    "spatial.take",
    "spatial.update",
    "ui._materialize",
    "ui.fitSafeArea",
    "ui.getViewport",
    "ui.imageBatch.define",
    "ui.imageBatch.remove",
    "ui.inspect",
    "ui.scrollView",
    "ui.setCursor",
    "ui.setRoot",
    "ui.virtualGrid",
    "ui.virtualList",
];
/// Bundled Luau packages: tables of Luau functions that keep their own state
/// and borrow no cell, so they have no kind and the walk skips them.
const PACKAGES: &[&str] = &["input.gestures", "ui.components"];

fn namespaces() -> impl Iterator<Item = &'static str> {
    MIGRATED.iter().flat_map(|(_, _, namespaces)| namespaces.iter().copied())
}

/// Every function reachable from `api`, by path, walking nested tables but
/// not [`PACKAGES`]; and every function registered through a namespace.
fn surface() -> (BTreeSet<String>, BTreeMap<String, Kind>) {
    let skip: Vec<String> = PACKAGES.iter().map(|path| format!("[{path:?}] = true")).collect();
    let source = format!(
        r#"
local Game = {{}}
function Game.start(api)
    local skip = {{{}}}
    local found, seen = {{}}, {{}}
    local function walk(prefix, value)
        if seen[value] then return end
        seen[value] = true
        for key, child in value do
            local path = if prefix == "" then key else prefix .. "." .. key
            if type(child) == "function" then
                table.insert(found, path)
            elseif type(child) == "table" and not skip[path] then
                walk(path, child)
            end
        end
        seen[value] = nil -- Distinct paths may share one table.
    end
    walk("", api)
    api.observation.set("surface", found)
end
function Game.update(api) end
return Game
"#,
        skip.join(", ")
    );
    let runtime = crate::EngineRuntime::load_source("kinds", "main.luau", &source, None).unwrap();
    let live: BTreeSet<String> = runtime.semantic_observations()["surface"]
        .as_array()
        .unwrap()
        .iter()
        .map(|path| path.as_str().unwrap().to_string())
        .collect();
    let registered: BTreeMap<String, Kind> = runtime
        .script
        .lua
        .app_data_ref::<Registered>()
        .expect("build_api records registrations in tests")
        .0
        .borrow()
        .iter()
        .cloned()
        .collect();
    (live, registered)
}

#[test]
fn every_live_function_is_registered_or_unmigrated() {
    let (live, registered) = surface();
    assert!(live.contains("log") && live.contains("entity.spawn"), "the walk reaches root functions and namespaces");
    let unmigrated: BTreeSet<&str> = UNMIGRATED.iter().copied().collect();
    let missing: Vec<String> = live
        .iter()
        .filter(|path| !registered.contains_key(*path) && !unmigrated.contains(path.as_str()))
        .map(|path| format!("    {path:?},"))
        .collect();
    assert!(missing.is_empty(), "live but neither registered through Namespace nor on UNMIGRATED:\n{}", missing.join("\n"));
    let moved: Vec<&&str> = unmigrated.iter().filter(|path| registered.contains_key(**path)).collect();
    assert!(moved.is_empty(), "registered through Namespace, so take these off UNMIGRATED: {moved:?}");
    let gone: Vec<&&str> = unmigrated.iter().filter(|path| !live.contains(**path)).collect();
    assert!(gone.is_empty(), "UNMIGRATED names functions api does not have: {gone:?}");
    let unreachable: Vec<&String> = registered.keys().filter(|path| !live.contains(*path)).collect();
    assert!(unreachable.is_empty(), "registered but not reachable from api: {unreachable:?}");
}

#[test]
fn every_registered_function_has_a_kind_and_the_escape_hatches_only_shrink() {
    let (_, registered) = surface();
    let listed: BTreeSet<&str> = namespaces().collect();
    let unlisted: BTreeSet<&str> = registered
        .keys()
        .filter_map(|path| path.split('.').next())
        .filter(|namespace| !listed.contains(namespace))
        .collect();
    assert!(unlisted.is_empty(), "namespaces built through Namespace but missing from MIGRATED: {unlisted:?}");
    let with = |kind: Kind| -> BTreeSet<String> {
        registered.iter().filter(|(_, k)| **k == kind).map(|(path, _)| path.clone()).collect()
    };
    let frozen: BTreeSet<String> = CHANGE_ALLOWED_IN_VIEW.iter().map(|path| path.to_string()).collect();
    assert_eq!(with(Kind::ChangeAllowedInView), frozen, "change_allowed_in_view matches its list");
    assert!(CHANGE_ALLOWED_IN_VIEW.len() <= CHANGE_ALLOWED_IN_VIEW_CEILING, "CHANGE_ALLOWED_IN_VIEW only shrinks");
    assert!(UNMIGRATED.len() <= UNMIGRATED_CEILING, "UNMIGRATED only shrinks");
    let raw: BTreeMap<String, RawKind> = registered
        .iter()
        .filter_map(|(path, kind)| match kind {
            Kind::Raw(kind) => Some((path.clone(), *kind)),
            _ => None,
        })
        .collect();
    let frozen: BTreeMap<String, RawKind> = RAW.iter().map(|(path, kind, _)| (path.to_string(), *kind)).collect();
    assert_eq!(raw, frozen, "every raw function is on RAW with its kind");
    assert!(RAW.iter().all(|(_, _, reason)| !reason.is_empty()), "every raw function says why");
}

/// Ways to reach state or keep it outside the simulation cells.
const FORBIDDEN: &[&str] = &[
    "create_function",
    "ApiState",
    "pure_view",
    "Rc::clone",
    "thread_local",
    "leak(",
    "Atomic",
    "Mutex",
    "RwLock",
    "OnceLock",
    "OnceCell",
    "LazyLock",
    "lazy_static",
];

#[test]
fn migrated_bindings_reach_state_only_through_the_namespace() {
    for (file, source, _) in MIGRATED {
        for forbidden in FORBIDDEN {
            assert!(!source.contains(forbidden), "{file} uses {forbidden}; register through Namespace instead");
        }
        for (number, line) in source.lines().enumerate() {
            let code = line.trim_start();
            let code = match code.strip_prefix("pub(") {
                Some(rest) => rest.split_once(") ").map_or(rest, |(_, item)| item),
                None => code.strip_prefix("pub ").unwrap_or(code),
            };
            assert!(!code.starts_with("static "), "{file}:{} declares a static; bindings keep no state of their own", number + 1);
        }
    }
}

#[test]
fn every_file_that_uses_namespace_is_listed() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/runtime/bindings");
    let listed: BTreeSet<&str> = MIGRATED.iter().map(|(file, _, _)| *file).collect();
    for entry in std::fs::read_dir(&folder).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if !name.ends_with(".rs") || ["mod.rs", "namespace.rs", "namespace_tests.rs"].contains(&name.as_str()) {
            continue;
        }
        let source = std::fs::read_to_string(folder.join(&name)).unwrap();
        if source.contains("Namespace<") {
            assert!(listed.contains(name.as_str()), "{name} registers through Namespace but is not in MIGRATED");
        }
    }
}
