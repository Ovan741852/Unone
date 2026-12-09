//! What every migrated namespace keeps: a kind per function, frozen escape
//! hatches, and no way around the namespace to the simulation.
use super::{Kind, Registered};
use std::collections::{BTreeMap, BTreeSet};

/// Files whose every function registers through `Namespace`, with the
/// namespaces each builds. Adding a file here covers both tests.
const MIGRATED: &[(&str, &str, &[&str])] = &[
    ("audio.rs", include_str!("audio.rs"), &["audio"]),
    ("camera.rs", include_str!("camera.rs"), &["camera", "camera3d"]),
    ("entity.rs", include_str!("entity.rs"), &["entity"]),
    ("input.rs", include_str!("input.rs"), &["input"]),
    ("physics.rs", include_str!("physics.rs"), &["physics", "physics3d"]),
    ("random.rs", include_str!("random.rs"), &["random"]),
];
/// Changes that do not refuse inside a UI view yet. Only shrinks.
const CHANGE_ALLOWED_IN_VIEW: &[&str] = &[
    "camera.setPosition",
    "camera.setProjection",
    "camera.setZoom",
    "camera3d.setPosition",
    "camera3d.setTarget",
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
];
/// Changes that read their own Luau arguments. Only shrinks.
const RAW_CHANGE_ALLOWED_IN_VIEW: &[&str] = &["camera.setTransform"];

fn namespaces() -> impl Iterator<Item = &'static str> {
    MIGRATED.iter().flat_map(|(_, _, namespaces)| namespaces.iter().copied())
}

#[test]
fn every_migrated_function_has_a_kind_and_the_escape_hatches_only_shrink() {
    let names: Vec<String> = namespaces().map(|name| format!("{name:?}")).collect();
    let source = format!(
        r#"
local Game = {{}}
function Game.start(api)
    local found = {{}}
    for _, name in {{{}}} do
        for key, value in api[name] do
            if type(value) == "function" then table.insert(found, name .. "." .. key) end
        end
    end
    api.observation.set("surface", found)
end
function Game.update(api) end
return Game
"#,
        names.join(", ")
    );
    let runtime = crate::EngineRuntime::load_source("kinds", "main.luau", &source, None).unwrap();
    let live: BTreeSet<String> = runtime.semantic_observations()["surface"]
        .as_array()
        .unwrap()
        .iter()
        .map(|path| path.as_str().unwrap().to_string())
        .collect();
    assert!(!live.is_empty(), "the walk found the migrated functions");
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
    let missing: Vec<&String> = live.iter().filter(|path| !registered.contains_key(*path)).collect();
    assert!(missing.is_empty(), "registered without Namespace: {missing:?}");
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
    let frozen = |list: &[&str]| -> BTreeSet<String> { list.iter().map(|path| path.to_string()).collect() };
    assert_eq!(with(Kind::ChangeAllowedInView), frozen(CHANGE_ALLOWED_IN_VIEW), "change_allowed_in_view only shrinks");
    assert_eq!(with(Kind::RawChangeAllowedInView), frozen(RAW_CHANGE_ALLOWED_IN_VIEW), "raw_change_allowed_in_view only shrinks");
}

/// Ways to reach state or keep it outside the simulation cells.
const FORBIDDEN: &[&str] = &[
    "create_function",
    "ApiState",
    "pure_view",
    "Rc::clone",
    "thread_local",
    "Box::leak",
    "Atomic",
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
            let code = line.trim_start().trim_start_matches("pub(super) ").trim_start_matches("pub(crate) ").trim_start_matches("pub ");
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
