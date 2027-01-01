// The player puts the game away and looks at it again (docs/put-away.md): Game.onHide and Game.onShow run from the input
// frame, in pairs and in order, each before its tick's update.
use serde_json::{Value, json};
use unone_engine::{EngineRuntime, ErrorPolicy, InputFrame, ProjectConfig, SourceProject};

/// Writes down every call in `calls`, in order.
const GAME: &str = r#"
local calls={}
local function note(api,what) table.insert(calls,what) api.observation.set('calls',table.concat(calls,' ')) end
return {start=function(api) note(api,'start') end,
onHide=function(api) note(api,'hide') if api.input.isDown('FailHide') then error('no hide') end end,
onShow=function(api,away) note(api,'show:'..away) if api.input.isDown('FailShow') then error('no show') end end,
update=function(api,dt) note(api,'update') if api.input.isDown('Fail') then error('no update') end end}
"#;

fn load(source: &str, error_policy: ErrorPolicy) -> Result<EngineRuntime, Box<unone_engine::Diagnostic>> {
    let config: ProjectConfig = serde_json::from_value(json!({"name":"put-away"})).unwrap();
    EngineRuntime::load_source_project(SourceProject { config, source: source.into(), error_policy, ..Default::default() })
}

fn game() -> EngineRuntime {
    load(GAME, ErrorPolicy::strict()).unwrap()
}

fn frame(value: Value) -> InputFrame {
    serde_json::from_value(value).unwrap()
}

fn hide() -> InputFrame {
    frame(json!({"visibility":"hide"}))
}

fn show(away: f64) -> InputFrame {
    frame(json!({"visibility":{"show":{"away":away}}}))
}

fn calls(runtime: &EngineRuntime) -> String {
    runtime.observe().observations["calls"].as_str().unwrap().to_owned()
}

#[test]
fn leaving_and_returning_are_heard_once_each_before_their_ticks_update() {
    let mut r = game();
    assert!(r.has_visibility_hooks());
    for input in [InputFrame::default(), hide(), show(12.5), InputFrame::default()] {
        r.tick_with_input(&input).unwrap();
    }
    assert_eq!(calls(&r), "start update hide update show:12.5 update update");
    assert_eq!(r.observe().frame, 4, "each costs one ordinary tick, however long the player was gone");
}

#[test]
fn they_come_in_pairs_whatever_the_host_could_tell() {
    let mut r = game();
    r.tick_with_input(&show(3.0)).unwrap();
    assert_eq!(calls(&r), "start hide show:3 update", "a host that could not run a tick while leaving");
    for input in [hide(), hide(), show(4.0)] {
        r.tick_with_input(&input).unwrap();
    }
    assert_eq!(calls(&r), "start hide show:3 update hide update update show:4 update", "left twice is left");
}

#[test]
fn a_failed_tick_tells_it_again_and_what_comes_meanwhile_takes_its_place() {
    let mut r = game();
    let mut leaving = hide();
    leaving.actions.insert("Fail".into(), true);
    assert!(r.tick_with_input(&leaving).is_err());
    r.tick_with_input(&InputFrame::default()).unwrap();
    assert_eq!(calls(&r), "start hide update hide update", "the retry of the failed tick repeats it");
    let mut back = show(1.0);
    back.actions.insert("FailShow".into(), true);
    assert_eq!(r.tick_with_input(&back).unwrap_err().code, "LUAU_RUNTIME_ERROR");
    r.tick_with_input(&show(2.0)).unwrap();
    assert_eq!(calls(&r), "start hide update hide update show:1 show:2 update");
}

#[test]
fn a_released_game_goes_on_when_one_of_them_fails() {
    let mut r = load(GAME, ErrorPolicy::release()).unwrap();
    let mut both = show(5.0);
    both.actions.extend([("FailHide".into(), true), ("FailShow".into(), true)]);
    let snapshot = r.tick_with_input(&both).unwrap();
    assert_eq!(calls(&r), "start hide show:5 update", "neither takes the other or the update with it");
    let recovered = snapshot.recovered_errors.unwrap();
    assert_eq!((recovered.script_errors, recovered.consecutive_script_errors), (2, 0));
    assert!(recovered.last_script_error.unwrap().message.contains("no show"));
    r.tick_with_input(&hide()).unwrap();
    assert_eq!(calls(&r), "start hide show:5 update hide update");
}

#[test]
fn a_game_without_them_is_the_same_game() {
    let source = "return {start=function(api) end,update=function(api) api.observation.set('roll',api.random.nextFloat()) end}";
    let (mut told, mut untold) = (load(source, ErrorPolicy::strict()).unwrap(), load(source, ErrorPolicy::strict()).unwrap());
    assert!(!told.has_visibility_hooks());
    for input in [InputFrame::default(), hide(), show(1e6)] {
        let (told, untold) = (told.tick_with_input(&input).unwrap(), untold.tick_with_input(&InputFrame::default()).unwrap());
        assert_eq!(unone_engine::observation_digest(&told).unwrap(), unone_engine::observation_digest(&untold).unwrap());
    }
    assert_eq!(serde_json::to_string(&InputFrame::default()).unwrap(), r#"{"actions":{},"pointer":null}"#, "recordings stay the same");
}

#[test]
fn one_of_the_two_is_enough() {
    let source = "return {start=function(api) end,update=function(api) end,onShow=function(api,away) api.observation.set('away',away) end}";
    let mut r = load(source, ErrorPolicy::strict()).unwrap();
    assert!(r.has_visibility_hooks());
    r.tick_with_input(&hide()).unwrap();
    assert_eq!(r.tick_with_input(&show(0.0)).unwrap().observations["away"], 0);
}

#[test]
fn what_they_hear_survives_a_recording_and_is_checked() {
    for input in [hide(), show(0.25)] {
        let text = serde_json::to_string(&input).unwrap();
        assert_eq!(serde_json::from_str::<InputFrame>(&text).unwrap().visibility, input.visibility, "{text}");
    }
    let mut r = game();
    for away in [-1.0, f64::NAN, f64::INFINITY] {
        let mut input = show(0.0);
        input.visibility = Some(unone_engine::Visibility::Show { away });
        assert_eq!(r.tick_with_input(&input).unwrap_err().code, "INPUT_FRAME_INVALID");
    }
    assert_eq!(calls(&r), "start");
    for bad in [json!("gone"), json!({"show":{}}), json!({"show":{"away":1,"why":"call"}})] {
        assert!(serde_json::from_value::<InputFrame>(json!({"visibility":bad})).is_err(), "{bad}");
    }
}

#[test]
fn a_checkpoint_remembers_that_the_game_is_put_away() {
    let hooks = "function(api) return {calls=calls} end,loadState=function(api,state) calls=table.clone(state.calls) end,";
    let mut r = load(&GAME.replace("return {start", &format!("return {{saveState={hooks}start")), ErrorPolicy::strict()).unwrap();
    r.tick_with_input(&hide()).unwrap();
    let away = r.checkpoint().unwrap();
    let after = |r: &mut EngineRuntime| {
        r.tick_with_input(&show(7.0)).unwrap();
        calls(r)
    };
    let straight = after(&mut r);
    assert_eq!(straight, "start hide update show:7 update");
    r.restore(&away).unwrap();
    assert_eq!(after(&mut r), straight);
}

#[test]
fn a_hook_that_is_no_function_or_has_another_name_is_refused() {
    for (hook, code) in [("onHide=true", "GAME_HOOK_INVALID"), ("on_show=function() end", "GAME_HOOK_MISSPELLED")] {
        let error = load(&format!("return {{start=function() end,update=function() end,{hook}}}"), ErrorPolicy::strict()).err().unwrap();
        assert_eq!(error.code, code, "{}", error.explanation);
    }
}
