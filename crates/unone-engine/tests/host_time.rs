//! Execute the real Luau binding and lifecycle, not a model of the wrapper.
use serde_json::{Value, json};
use unone_engine::{EngineRuntime, HostProject};

const SOURCE: &str = r#"
local values = {}
return {
 start=function(api) table.insert(values,api.hostTime.sample('start')) end,
 update=function(api)
  table.insert(values,api.hostTime.sample('before'))
  table.insert(values,api.hostTime.sample('after'))
  api.observation.set('values',values)
 end,
}
"#;

fn tape() -> Value {
    json!({"schema_version":1,"transactions":[
      {"phase":"start","frame":0,"samples":[{"tag":"start","milliseconds":4294967297u64}]},
      {"phase":"tick","frame":0,"samples":[{"tag":"before","milliseconds":4294967298u64},{"tag":"after","milliseconds":4294967379u64}]}
    ]})
}

fn load(source: &str, policy: Value) -> EngineRuntime {
    let payload = json!({"config":{"name":"clock","host_time":policy},"script":source});
    HostProject::parse(&serde_json::to_vec(&payload).unwrap()).unwrap().into_runtime(42).unwrap()
}

#[test]
fn ordered_replay_uses_every_read_and_keeps_values_above_u32() {
    let mut runtime = load(SOURCE, json!({"mode":"replay","tape":tape()}));
    let snapshot = runtime.tick().unwrap();
    assert_eq!(snapshot.observations["values"], json!([4294967297f64, 4294967298f64, 4294967379f64]));
}

#[test]
fn a_player_who_leaves_and_returns_reads_the_clock_in_the_transaction_of_that_tick() {
    let source = SOURCE.replace(
        " update=function(api)\n",
        " onHide=function(api) table.insert(values,api.hostTime.sample('hide')) end,\n onShow=function(api) table.insert(values,api.hostTime.sample('show')) end,\n update=function(api)\n",
    );
    assert!(source.contains("onShow"));
    let mut tape = tape();
    let samples = tape["transactions"][1]["samples"].as_array_mut().unwrap();
    for (at, tag) in ["hide", "show"].into_iter().enumerate() {
        samples.insert(at, json!({"tag":tag,"milliseconds":4294967297u64}));
    }
    let mut runtime = load(&source, json!({"mode":"replay","tape":tape}));
    let input = serde_json::from_value(json!({"visibility":{"show":{"away":1}}})).unwrap();
    let snapshot = runtime.tick_with_input(&input).unwrap();
    assert_eq!(snapshot.observations["values"].as_array().unwrap().len(), 5);
    assert_eq!(runtime.host_time().report()["fault"], Value::Null);
}

#[test]
fn default_runtime_rejects_time_instead_of_silently_becoming_nondeterministic() {
    let error = EngineRuntime::load_source("disabled", "main.luau", SOURCE, None).err().unwrap();
    assert!(error.explanation.contains("HOST_TIME_DISABLED"));
}

#[test]
fn wrong_order_extra_read_and_unread_sample_are_terminal_even_if_caught() {
    for changed in [
        SOURCE.replace("'before'", "'wrong'"),
        SOURCE.replace("table.insert(values,api.hostTime.sample('after'))", ""),
        SOURCE.replace("api.observation.set('values',values)", "pcall(function() api.hostTime.sample('extra') end)"),
    ] {
        let mut runtime = load(&changed, json!({"mode":"replay","tape":tape()}));
        assert!(runtime.tick().is_err());
        let failed = runtime.host_time().report();
        assert!(failed["fault"].is_string());
        assert_eq!(failed["committed_transactions"], 1);
        assert_eq!(failed["physical_source_calls"], 0);
        assert!(runtime.tick().is_err());
        assert!(runtime.reload_source(SOURCE).is_err());
        assert_eq!(runtime.host_time().report(), failed);
    }
}

#[test]
fn report_and_snapshot_do_not_consume_and_full_tape_requires_complete_replay() {
    let mut runtime = load(SOURCE, json!({"mode":"replay","tape":tape()}));
    let before = runtime.host_time().report();
    assert!(runtime.host_time().replay_complete().is_err());
    for _ in 0..3 {
        let _ = runtime.observe();
        let _ = runtime.host_time().tape();
    }
    assert_eq!(runtime.host_time().report(), before);
    runtime.tick().unwrap();
    assert!(runtime.host_time().replay_complete().is_ok());
    assert!(runtime.tick().is_err());
}

#[test]
fn ordinary_luau_error_keeps_partial_samples_and_requires_full_new_load() {
    let changed = SOURCE.replace("api.observation.set('values',values)", "error('after samples')");
    let mut runtime = load(&changed, json!({"mode":"record"}));
    assert!(runtime.tick().is_err());
    let report = runtime.host_time().report();
    assert_eq!(report["physical_source_calls"], 3);
    assert_eq!(report["failed_attempt"]["samples"].as_array().unwrap().len(), 2);
    assert_eq!(runtime.host_time().tape().unwrap().transactions.len(), 1);
    assert!(runtime.tick().is_err());
    assert_eq!(runtime.host_time().report(), report);
}

#[test]
fn healthy_reload_is_private_but_actual_source_reads_cannot_be_unread() {
    let mut runtime = load(SOURCE, json!({"mode":"record"}));
    std::thread::sleep(std::time::Duration::from_millis(10));
    let rejected = "return {start=function()end,update=function()end,onReload=function(api) api.hostTime.sample('rejected'); error('reject candidate') end}";
    let before = runtime.host_time().tape().unwrap();
    assert!(runtime.reload_source(rejected).is_err());
    assert_eq!(runtime.host_time().tape().unwrap(), before);
    assert_eq!(runtime.host_time().report()["physical_source_calls"], 2);
    assert!(runtime.host_time().report()["fault"].is_null());
    runtime.tick().unwrap();
    let accepted = "return {start=function()end,update=function()end,onReload=function(api) api.observation.set('reload',api.hostTime.sample('accepted')) end}";
    runtime.reload_source(accepted).unwrap();
    assert_eq!(runtime.host_time().tape().unwrap().transactions[2].phase, "reload");
    assert_eq!(runtime.host_time().report()["physical_source_calls"], 5);
    assert_eq!(runtime.host_time().report()["committed_samples"], 4);
    assert!(
        runtime.observe().observations["reload"].as_f64().unwrap() >= 9.,
        "successful reload must retain the original monotonic origin"
    );
}

#[test]
fn live_is_explicit_and_does_not_retain_session_tape() {
    let mut runtime = load(SOURCE, json!({"mode":"live"}));
    for _ in 0..120 {
        runtime.tick().unwrap();
    }
    let report = runtime.host_time().report();
    assert_eq!(report["physical_source_calls"], 241);
    assert_eq!(report["retained_transactions"], 0);
    assert!(runtime.host_time().tape().is_none());
}

#[test]
fn developer_recording_captures_time_before_start_and_replay_requires_the_tape() {
    use unone_engine::{DeveloperProtocol, DeveloperRequest};
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("main.luau"), SOURCE).unwrap();
    std::fs::write(
        dir.path().join("project.unone.json"),
        json!({
            "name":"developer-clock", "entry_script":"main.luau", "host_time":{"mode":"live"}
        })
        .to_string(),
    )
    .unwrap();
    let mut protocol = DeveloperProtocol::default();
    let opened = protocol.execute_json(dir.path(), json!({"command":"open","seed":42}));
    assert!(opened.ok, "{:?}", opened.diagnostics);
    let id = opened.value.unwrap()["session"].clone();
    let step = protocol.execute_json(dir.path(), json!({"command":"step","session":id,"expected_revision":0,"frames":1}));
    assert!(step.ok, "{:?}", step.diagnostics);
    let output = protocol.execute_json(dir.path(), json!({"command":"recording","session":id}));
    assert!(output.ok, "{:?}", output.diagnostics);
    let mut recording = output.value.unwrap();
    assert_eq!(recording["host_time"]["transactions"].as_array().unwrap().len(), 2);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let replay = protocol.execute(dir.path(), DeveloperRequest::Replay { recording: recording.clone() });
    assert!(replay.ok, "{:?}", replay.diagnostics);
    assert_eq!(replay.value.unwrap()["identical"], true);
    recording.as_object_mut().unwrap().remove("host_time");
    let missing = protocol.execute(dir.path(), DeveloperRequest::Replay { recording });
    assert!(!missing.ok);
    assert_eq!(missing.diagnostics[0].code, "HOST_TIME_REPLAY_TAPE_MISSING");
}

#[test]
fn deterministic_tests_and_ui_preview_require_replay_time_and_consume_the_tape() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("main.luau"), SOURCE).unwrap();
    std::fs::write(
        dir.path().join("clock.test.json"),
        json!({"name":"clock", "frames":1,
        "assertions":[{"observation":{"key":"values","equals":[4294967297u64,4294967298u64,4294967379u64]}}]})
        .to_string(),
    )
    .unwrap();
    for policy in [json!({"mode":"live"}), json!({"mode":"record"}), json!({"mode":"replay","tape":tape()})] {
        let replay = policy["mode"] == "replay";
        std::fs::write(
            dir.path().join("project.unone.json"),
            json!({
                "name":"test-clock", "entry_script":"main.luau", "test_files":["clock.test.json"], "host_time":policy
            })
            .to_string(),
        )
        .unwrap();
        let tests = EngineRuntime::run_tests(dir.path());
        assert_eq!(tests.ok, replay, "{:?}", tests.diagnostics);
        assert_eq!(unone_engine::load_ui_preview(dir.path(), 42, None).is_ok(), replay);
        if !replay {
            assert_eq!(tests.diagnostics[0].code, "HOST_TIME_REPLAY_TAPE_MISSING");
        }
    }
}

#[test]
fn a_test_case_may_carry_its_own_tape_for_a_live_clock_project() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("main.luau"), SOURCE).unwrap();
    std::fs::write(
        dir.path().join("project.unone.json"),
        json!({
            "name":"test-clock", "entry_script":"main.luau", "test_files":["clock.test.json"], "host_time":{"mode":"live"}
        })
        .to_string(),
    )
    .unwrap();
    let case = |tape: Option<Value>| {
        let mut case = json!({"name":"clock", "frames":1,
            "assertions":[{"observation":{"key":"values","equals":[4294967297u64,4294967298u64,4294967379u64]}}]});
        if let Some(tape) = tape {
            case["host_time"] = tape;
        }
        std::fs::write(dir.path().join("clock.test.json"), case.to_string()).unwrap();
        EngineRuntime::run_tests(dir.path())
    };
    let own = case(Some(tape()));
    assert!(own.ok, "{:?}", own.diagnostics);
    let own = own.value.unwrap();
    assert!(own.cases[0].passed, "{:?}", own.cases[0].failures);
    let missing = case(None);
    assert_eq!(missing.diagnostics[0].code, "HOST_TIME_REPLAY_TAPE_MISSING");
    // The case's tape must still be consumed completely.
    let mut longer = tape();
    longer["transactions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"phase":"tick","frame":1,"samples":[{"tag":"before","milliseconds":4294967380u64}]}));
    let unused = case(Some(longer));
    assert!(!unused.value.unwrap().cases[0].passed);
}

#[test]
fn record_capacity_fails_without_dropping_and_invalid_tapes_fail_before_start() {
    let mut runtime = load(SOURCE, json!({"mode":"record","max_samples":2,"max_transactions":4}));
    assert!(runtime.tick().is_err());
    assert_eq!(runtime.host_time().report()["physical_source_calls"], 2);
    assert_eq!(runtime.host_time().tape().unwrap().transactions.len(), 1);
    for invalid in [
        json!({"schema_version":2,"transactions":[]}),
        json!({"schema_version":1,"transactions":[{"phase":"start","frame":0,"samples":[{"tag":"x","milliseconds":9007199254740992u64}]}]}),
    ] {
        let payload = json!({"config":{"name":"invalid","host_time":{"mode":"replay","tape":invalid}},"script":SOURCE});
        assert!(HostProject::parse(&serde_json::to_vec(&payload).unwrap()).unwrap().into_runtime(42).is_err());
    }
}

#[test]
fn live_recorder_selects_record_before_start_and_diff_never_resamples() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("main.luau"), SOURCE).unwrap();
    std::fs::write(
        dir.path().join("project.unone.json"),
        json!({"name":"roundtrip","entry_script":"main.luau","host_time":{"mode":"live"}}).to_string(),
    )
    .unwrap();
    let recorded = unone_engine::record_run(dir.path(), 3, 42, &[]);
    assert!(recorded.ok, "{:?}", recorded.diagnostics);
    let mut baseline = recorded.value.unwrap();
    let tape = baseline.host_time.as_ref().unwrap();
    assert_eq!(tape.transactions.len(), 4);
    assert_eq!(tape.transactions[0].samples[0].tag, "start");
    assert_eq!(tape.transactions[1].samples.len(), 2);
    std::thread::sleep(std::time::Duration::from_millis(10));
    let diff = unone_engine::diff_run(dir.path(), &baseline);
    assert!(diff.ok, "{:?}", diff.diagnostics);
    assert!(diff.value.unwrap().identical);
    baseline.host_time = None;
    let missing = unone_engine::diff_run(dir.path(), &baseline);
    assert!(!missing.ok);
    assert_eq!(missing.diagnostics[0].code, "HOST_TIME_REPLAY_TAPE_MISSING");
}

#[test]
fn invalid_argument_cannot_be_swallowed_into_successful_replay() {
    let mut runtime = load(
        "return {start=function()end,update=function(api) pcall(function() api.hostTime.sample(123) end) end}",
        json!({"mode":"live"}),
    );
    assert!(runtime.tick().is_err());
    assert_eq!(runtime.host_time().report()["physical_source_calls"], 0);
}

#[test]
fn recorder_from_longer_replay_retains_only_the_successfully_recorded_prefix() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("main.luau"), SOURCE).unwrap();
    std::fs::write(
        dir.path().join("project.unone.json"),
        json!({"name":"prefix","entry_script":"main.luau","host_time":{"mode":"replay","tape":tape()}}).to_string(),
    )
    .unwrap();
    let baseline = unone_engine::record_run(dir.path(), 0, 42, &[]).value.unwrap();
    assert_eq!(baseline.host_time.as_ref().unwrap().transactions.len(), 1);
    assert!(unone_engine::diff_run(dir.path(), &baseline).ok);
}
