//! Golden record of what every Luau binding does today.
//!
//! The bindings are about to move onto a new registration API, and that move
//! must not change anything a game can observe. This test is the proof: it
//! calls every live `api.*` function (found by the same walk as
//! `api::tests::live_api_functions_match_typings_and_catalog`, including the
//! Luau-implemented packages under it) with a fixed matrix of argument shapes
//! and writes one line per call to `tests/golden/bindings/<feature combo>.txt`.
//! It uses only the public runtime API, so it compiles for every feature combo
//! and does not depend on the internals the refactor moves.
//!
//! A line is `<context> <call> -> <result>`, then optional fields:
//! - result: `ok (<returned values>)`, tables rendered in `next` order (never
//!   sorted), or `err <typeof(err)> "<tostring(err)>"` with the traceback
//!   interned as `tb#<hash>` and listed at the end of the file. Pointer-like
//!   hex (`0x...`, mlua's `Ref(0x...)`) is replaced by `0xADDR`.
//! - `| log ...`: every proxy read/write and callback call, in order.
//! - `| state <hash>`: the observation digest after the call's tick, when it
//!   differs from a no-op tick's (so a change half-applied before an error
//!   shows). No field means unchanged.
//! - `| save ...` / `| trace ...`: the save payload and the trace events
//!   (`api.log`) the tick left, which the digest does not cover.
//! - `| rollback blocked, fresh runtime` / `| tick failed ...`: see below.
//!
//! Isolation: every function gets fresh runtimes (one per context) that take
//! a rollback checkpoint after `Game.start`. Each call runs in its own tick,
//! then the runtime is restored; a second tick publishes the driver's
//! rendering of the call as an observation, and the runtime is restored
//! again. A call that leaves work a checkpoint cannot carry
//! (`ROLLBACK_UNSUPPORTED`) or fails its tick gets a fresh runtime for the
//! rest, and its line says so.
//!
//! Contexts: `update` (inside `Game.update`, every compiled optional system
//! on), `view` (inside a `renderItem` that `api.ui.virtualList` materializes,
//! the pure-view callback where `ensure_not_view` refuses simulation
//! mutations; ui builds only) and `off` (inside `Game.update` with every
//! optional system switched off, so `disable_if_off` stubs answer).
//!
//! Argument matrix per function (`call_matrix`): no arguments; each value of
//! {nil, 3, 1.5, "2", 2D entity id, true, {}, recording proxy, function}
//! repeated in 1, 2 and 3 slots; a buffer; mixed tuples led by the entity id,
//! the most common first parameter (`(id, value)` for each value, the 3D
//! entity's id, a few 3-tuples, table/callback pairs); proxies whose
//! metamethods raise; method syntax (`api.ns:fn()`, `api.ns:fn(id)`); and the
//! first call that succeeded again with a trailing recording proxy. Uniform
//! tuples show every slot's conversion of every type in about fifty calls per
//! function instead of the full product's thousands; the mixed tuples get past
//! the first conversion of the common `(id, table)` and `(name, callback)`
//! shapes. `view` runs the same matrix, `off` a short one (a disabled stub
//! ignores its arguments). Hand-written calls with valid arguments (every
//! `api.audio`, `api.camera` and `api.camera3d` function, which migrate
//! first, plus option tables read through logging views) are in
//! `bindings_golden.luau` and run in every context.
//!
//! Regenerate with `UNONE_GOLDEN=write cargo test -p unone-engine --test
//! bindings_golden` plus the combo's feature flags (the failure names the
//! file). Do NOT regenerate the goldens during the binding refactor: a diff
//! there is a behaviour change to explain and undo, not a file to update.
//! Regenerate only when behaviour is meant to change, or when this harness or
//! its driver changes (driver line numbers appear in tracebacks).
mod calls;
mod recorder;
mod session;

use calls::*;
use recorder::*;
use session::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use unone_engine::{Checkpoint, EngineRuntime, ProjectConfig, SourceProject, observation_digest, search_systems};

const DRIVER: &str = include_str!("../bindings_golden.luau");

/// Functions the matrix must not call, with the reason. Empty today: no
/// binding blocks, does real IO or ends the process (`network.open` and
/// `application.requestQuit` only record a request for the host;
/// `profile.span` times its callback but returns nothing timed).
const EXCLUDED: &[(&str, &str)] = &[];

/// The value labels the driver understands (`value` in the driver).
const VALUES: [&str; 9] = ["nil", "int", "float", "numstr", "id", "true", "empty", "proxy", "fn"];

/// Rendered values longer than this are summarized by length and hash.
const MAX_INLINE: usize = 600;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Context {
    Update,
    View,
    Off,
}

impl Context {
    fn label(self) -> &'static str {
        match self {
            Context::Update => "update",
            Context::View => "view",
            Context::Off => "off",
        }
    }

    /// The `view` context needs the UI system's virtual list.
    fn available(self) -> bool {
        self != Context::View || cfg!(feature = "ui")
    }

    fn all() -> impl Iterator<Item = Context> {
        [Context::Update, Context::View, Context::Off].into_iter().filter(|context| context.available())
    }
}

/// The golden file of the feature set this test was built with, or None for
/// a feature set without one.
fn combo() -> Option<&'static str> {
    let systems = [
        cfg!(feature = "physics2d"),
        cfg!(feature = "physics3d"),
        cfg!(feature = "random"),
        cfg!(feature = "ui"),
        cfg!(feature = "save"),
        cfg!(feature = "audio"),
        cfg!(feature = "spine"),
        cfg!(feature = "particle"),
        cfg!(feature = "effekseer"),
        cfg!(feature = "jobs"),
    ];
    let (camera2d, camera3d) = (cfg!(feature = "camera2d"), cfg!(feature = "camera3d"));
    let every = systems.iter().all(|on| *on) && camera2d && camera3d;
    let only_cameras = !systems.iter().any(|on| *on);
    let tools = (cfg!(feature = "dev-tools"), cfg!(feature = "preview-tools"));
    if cfg!(feature = "phase-profile") || cfg!(feature = "sampling-profile") || cfg!(feature = "native-codegen") {
        return None;
    }
    match (tools, every, only_cameras, camera2d, camera3d) {
        ((true, true), true, _, _, _) => Some("default"),
        ((false, false), true, _, _, _) => Some("no-dev-tools"),
        ((false, false), _, true, true, false) => Some("camera2d"),
        ((false, false), _, true, false, true) => Some("camera3d"),
        _ => None,
    }
}

/// Run one function's matrix in every context it exists in.
fn record_function(recorder: &mut Recorder, path: &str, contexts: &[Context]) {
    let mut first_ok: Option<Request> = None;
    for context in [Context::Update, Context::View, Context::Off] {
        if !contexts.contains(&context) {
            continue;
        }
        let mut requests = match context {
            Context::Off => off_matrix(path),
            _ => call_matrix(path),
        };
        // Update finds the first plain call that succeeds; every context then
        // repeats it with a trailing extra argument (update in a runtime of its
        // own), and `off` also makes it as is.
        if let Some(ok) = &first_ok {
            if !requests.contains(ok) {
                requests.push(ok.clone());
            }
            requests.push(ok.with_extra());
        }
        let (baseline, outcomes) = Session::run(context, &requests);
        for (request, outcome) in requests.iter().zip(&outcomes) {
            recorder.outcome(format!("{} {}", context.label(), request.describe()), outcome, &baseline);
        }
        if context != Context::Update {
            continue;
        }
        first_ok = requests
            .iter()
            .zip(&outcomes)
            .find(|(request, outcome)| {
                matches!(request, Request::Call { colon: false, .. }) && outcome.result.as_ref().is_some_and(|result| result.ok)
            })
            .map(|(request, _)| request.clone());
        match &first_ok {
            Some(ok) => {
                let extra = [ok.with_extra()];
                let (baseline, outcomes) = Session::run(context, &extra);
                recorder.outcome(format!("update {}", extra[0].describe()), &outcomes[0], &baseline);
            }
            None => recorder.line(format!("update {path} no call succeeded")),
        }
    }
}

/// Every line of one feature combo's golden.
fn record() -> String {
    let mut recorder = Recorder::new();
    recorder.line(format!(
        "# What every Luau binding does today ({}): written by tests/bindings_golden.rs, read its module doc. Do not edit; do not regenerate during the binding refactor.",
        combo().unwrap_or("unnamed feature set")
    ));
    let mut functions: BTreeMap<String, Vec<Context>> = BTreeMap::new();
    let mut cases = Vec::new();
    recorder.line("## baselines and namespaces (keys in next order; reading an unknown member)".into());
    for context in Context::all() {
        let (baseline, _) = Session::run(context, &[]);
        recorder.line(format!("baseline {} state {}", context.label(), state(&baseline)));
        let found = inventory(context);
        for path in &found.functions {
            functions.entry(path.clone()).or_default().push(context);
        }
        if context == Context::Update {
            cases = found.cases;
        }
        if context == Context::View {
            continue;
        }
        for namespace in &found.namespaces {
            let path = namespace["path"].as_str().unwrap();
            recorder.line(format!("ns {} {path} [{}]", context.label(), namespace["keys"].as_str().unwrap()));
            let unknown = recorder.result(&DriverResult::read(namespace));
            recorder.line(format!("ns {} {path}.goldenUnknownMember -> {unknown}", context.label()));
        }
    }
    let excluded: Vec<&str> = EXCLUDED.iter().map(|(path, _)| *path).collect();
    recorder.line(format!("## functions ({}; excluded: {excluded:?})", functions.len()));
    for (path, contexts) in &functions {
        if !excluded.contains(&path.as_str()) {
            record_function(&mut recorder, path, contexts);
        }
    }
    recorder.line(format!("## hand-written cases ({})", cases.len()));
    let requests: Vec<Request> = cases.iter().map(|name| Request::Case(name.clone())).collect();
    for context in Context::all() {
        let (baseline, outcomes) = Session::run(context, &requests);
        for (name, outcome) in cases.iter().zip(&outcomes) {
            recorder.outcome(format!("case {} {name}", context.label()), outcome, &baseline);
        }
    }
    recorder.finish()
}

fn golden_path(combo: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/bindings").join(format!("{combo}.txt"))
}

#[test]
fn golden_bindings_match_recorded_behaviour() {
    let Some(combo) = combo() else {
        eprintln!("bindings golden: this feature set has no golden file; skipped");
        return;
    };
    let started = std::time::Instant::now();
    let actual = record();
    let file = golden_path(combo);
    eprintln!("bindings golden: {combo}: {} lines, {} bytes in {:.1?}", actual.lines().count(), actual.len(), started.elapsed());
    if std::env::var("UNONE_GOLDEN").as_deref() == Ok("write") {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &actual).unwrap();
        eprintln!("bindings golden: wrote {}", file.display());
        return;
    }
    let expected = std::fs::read_to_string(&file)
        .unwrap_or_else(|_| panic!("no golden at {}; write it with UNONE_GOLDEN=write (never during the binding refactor)", file.display()))
        // A checkout that converted line endings still compares.
        .replace("\r\n", "\n");
    if expected == actual {
        return;
    }
    let scratch = std::env::temp_dir().join(format!("unone-bindings-golden-{combo}.actual.txt"));
    let _ = std::fs::write(&scratch, &actual);
    let (expected_lines, actual_lines): (Vec<&str>, Vec<&str>) = (expected.lines().collect(), actual.lines().collect());
    let mut report = String::new();
    let mut shown = 0;
    for index in 0..expected_lines.len().max(actual_lines.len()) {
        let (want, got) = (expected_lines.get(index), actual_lines.get(index));
        if want == got {
            continue;
        }
        report.push_str(&format!("line {}:\n  golden: {}\n  now:    {}\n", index + 1, want.unwrap_or(&"<none>"), got.unwrap_or(&"<none>")));
        shown += 1;
        if shown == 12 {
            break;
        }
    }
    panic!(
        "Luau binding behaviour differs from {}.\nFirst differing lines:\n{report}Whole new output: {}\nDuring the binding refactor, fix the binding; do not regenerate the golden.",
        file.display(),
        scratch.display()
    );
}

/// Every audio, camera and camera3d function has a hand-written call that
/// succeeds with all systems on, so the golden shows its success path.
#[test]
fn golden_cases_cover_audio_and_camera() {
    if !(cfg!(feature = "audio") && cfg!(feature = "camera2d") && cfg!(feature = "camera3d")) {
        return;
    }
    let found = inventory(Context::Update);
    let requests: Vec<Request> = found.cases.iter().map(|name| Request::Case(name.clone())).collect();
    let (_, outcomes) = Session::run(Context::Update, &requests);
    let succeeded: Vec<&str> = found
        .cases
        .iter()
        .zip(&outcomes)
        .filter(|(_, outcome)| outcome.result.as_ref().is_some_and(|result| result.ok))
        .filter_map(|(name, _)| name.split_once('/').map(|(function, _)| function))
        .collect();
    let missing: Vec<&String> = found
        .functions
        .iter()
        .filter(|path| ["audio.", "camera.", "camera3d."].iter().any(|namespace| path.starts_with(namespace)))
        .filter(|path| !succeeded.contains(&path.as_str()))
        .collect();
    assert!(missing.is_empty(), "no succeeding hand-written case in bindings_golden.luau for {missing:?}");
}

/// camera.setTransform keeps the world borrowed mutably while it reads
/// `curvature`; an option table whose `__index` calls back into the API at
/// that read panics on the RefCell today. The driver's pcall catches the
/// panic as an error, so this checks for it instead of `#[should_panic]`.
/// Not in the golden: the text is std's panic message, not the engine's.
#[test]
fn golden_camera_set_transform_reentrant_read_panics_today() {
    if !cfg!(feature = "camera3d") {
        return;
    }
    let (_, outcomes) = Session::run(Context::Update, &[Request::Case("camera.setTransform/reentrant-proxy".into())]);
    let result = outcomes[0].result.as_ref().expect("the driver reports the call");
    assert!(!result.ok, "the reentrant read is expected to fail today");
    assert!(result.err.contains("already mutably borrowed"), "expected the RefCell borrow panic, got: {}", result.err);
}
