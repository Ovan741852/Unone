use std::{sync::{Arc, atomic::{AtomicUsize, Ordering::Relaxed}}, time::Instant};

use serde_json::json;

use super::App;
use crate::{Package, Settings, hash, save};

#[test]
fn deferred_native_package_reads_and_verifies_each_requested_payload() {
    for (shared, payload, state) in [
        (false, b"abc", "ready"), (false, b"bad", "failed"), (true, b"abc", "ready"), (false, b"...", "loading"),
    ] {
        let mut declarations = vec![json!({
            "id":"data://x","source":"x.bin","loader":"bytes","on_demand":true
        })];
        if shared {
            declarations.push(json!({"id":"data://also-eager","source":"x.bin","loader":"bytes"}));
        }
        let project = json!({"config":{"name":"native-lazy"}, "data_assets":declarations,
            "script": r#"
                return {start=function(a) a.assets.request('data://x') end, update=function(a)
                    local state = a.assets.status('data://x').state
                    a.observation.set('state', state)
                    if state=='ready' then a.observation.set('value',buffer.tostring(a.assets.load('data://x'))) end
                end}
            "#
        }).to_string().into_bytes();
        let manifest = json!({"files":[
            {"path":"content/project.json","bytes":project.len(),"sha256":hash(&project)},
            {"path":"content/x.bin","bytes":3,"sha256":hash(b"abc")}
        ]}).to_string().into_bytes();
        let reads = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&reads);
        let package = Package::load(move |path| match path {
            "export.json" => Ok(manifest.clone()),
            "content/project.json" => Ok(project.clone()),
            "content/x.bin" => {
                seen.fetch_add(1, Relaxed);
                if payload == b"..." { Err(format!("{}: x.bin", crate::package::ARRIVING)) } else { Ok(payload.to_vec()) }
            },
            _ => Err(path.into()),
        }).unwrap();
        let settings = Settings { headless: true, ..Default::default() };
        let mut app = App::new(package, settings, None, Instant::now(), save::Store::desktop()).unwrap();
        assert_eq!(reads.load(Relaxed), usize::from(shared));
        app.advance_tick().unwrap();
        assert_eq!(app.snapshot().observations["state"], state);
        assert_eq!(reads.load(Relaxed), 1);
        if state == "ready" {
            assert_eq!(app.snapshot().observations["value"], "abc");
        }
    }
}

#[test]
fn a_replay_gets_on_demand_data_as_recorded_or_live_when_asked() {
    let project = json!({"config":{"name":"replay-lazy"},
        "data_assets":[{"id":"data://x","source":"x.bin","loader":"bytes","on_demand":true}],
        "script": r#"
            return {start=function(a) a.assets.request('data://x') end, update=function(a)
                a.observation.set('state', a.assets.status('data://x').state)
            end}
        "#
    }).to_string().into_bytes();
    let manifest = json!({"files":[
        {"path":"content/project.json","bytes":project.len(),"sha256":hash(&project)},
        {"path":"content/x.bin","bytes":3,"sha256":hash(b"abc")}
    ]}).to_string().into_bytes();
    let inputs = std::env::temp_dir().join(format!("unone-native-replay-lazy-{}.json", std::process::id()));
    std::fs::write(&inputs, "[]").unwrap();
    for (live_resources, state) in [(false, "loading"), (true, "ready")] {
        let (project, manifest) = (project.clone(), manifest.clone());
        let package = Package::load(move |path| match path {
            "export.json" => Ok(manifest.clone()),
            "content/project.json" => Ok(project.clone()),
            "content/x.bin" => Ok(b"abc".to_vec()),
            _ => Err(path.into()),
        }).unwrap();
        let settings = Settings { input_sequence: Some(inputs.clone()), live_resources, headless: true, fixed_tick: true, frames: 3, ..Default::default() };
        let mut app = App::new(package, settings, None, Instant::now(), save::Store::desktop()).unwrap();
        for _ in 0..3 { app.advance_tick().unwrap(); }
        let begun = Instant::now();
        // Live, the file is read beside the ticks.
        while live_resources && app.snapshot().observations["state"] != state && begun.elapsed().as_secs() < 10 { app.advance_tick().unwrap(); }
        assert_eq!(app.snapshot().observations["state"], state);
        assert_eq!(app.game.replay_report().unwrap()["live_resources"], live_resources);
    }
    std::fs::remove_file(inputs).unwrap();
}

#[test]
fn replay_auto_backend_is_rejected_before_loading_script_or_input_file() {
    // Neither file exists: the stable backend gate must run before either
    // input decoding or Game.start can have observable side effects.
    let make=|presentation| Package {on_demand: None, code: Default::default(), digest:"fixture".into(),files:std::collections::BTreeMap::from([
        ("content/presentation.json".into(),serde_json::to_vec(&presentation).unwrap())])};
    for (configured,override_backend) in [("auto",None),("cpu",Some("auto".to_owned()))] {
        let settings=Settings {input_sequence:Some("absent-input-sequence.json".into()),
            spatial_backend:override_backend,fixed_tick:true,frames:1,..Default::default()};
        let error=App::new(make(json!({"spatial_backend":configured})),settings,None,Instant::now(),
            save::Store::Unavailable("replay never resolves storage".into())).err().unwrap();
        assert!(error.contains("NATIVE_INPUT_SEQUENCE_SPATIAL_BACKEND"),"{error}");
    }
}

#[test]
fn embedded_host_data_is_validated_replaced_and_consumed_once() {
    let payload = json!({
        "config": {"name":"host-bridge","entry_script":"main.luau","systems":{"save":false,"physics2d":false,"physics3d":false}},
        "script": "local count=0; return {start=function() end, update=function(api) local v=api.input.getHostData('room'); if v then count+=1; api.observation.set('last',v.n) end; api.observation.set('count',count) end}"
    });
    let package = Package { on_demand: None, code: Default::default(), digest: "fixture".into(), files: std::collections::BTreeMap::from([
        ("content/project.json".into(), serde_json::to_vec(&payload).unwrap())
    ]) };
    let mut app = App::new(package, Default::default(), None, Instant::now(),
        save::Store::Unavailable("disabled".into())).unwrap();
    assert!(!app.set_host_data(" ", "{}"));
    assert!(!app.set_host_data("room", "{"));
    assert!(app.set_host_data("room", r#"{"n":1}"#));
    assert!(app.set_host_data("room", r#"{"n":2}"#));
    for _ in 0..3 { app.advance_tick().unwrap(); }
    assert_eq!(app.snapshot().observations["last"], 2);
    assert_eq!(app.snapshot().observations["count"], 1);
}

#[test]
fn interactive_play_runs_the_package_error_policy_and_tool_runs_fail_fast() {
    // Ticks 2..3 publish over the screen's budget; tick 4 raises.
    let package=||Package {on_demand: None, code: Default::default(), digest:"fixture".into(),files:std::collections::BTreeMap::from([
        ("content/project.json".into(),serde_json::to_vec(&json!({
            "config":{"name":"native-error-policy","entry_script":"main.luau","systems":{"save":false,"physics2d":false,"physics3d":false}},
            "script":r#"
local frame=0
local function screen(count)
local children={}
for i=1,count do children[i]={kind='panel',id='panel-'..i,rect={x=0,y=0,width=10,height=10}} end
return {kind='screen',id='screen',node='screen',budget={max_nodes=2},children=children}
end
return {start=function(api) api.ui.setRoot(screen(1)) end,update=function(api)
frame+=1
api.observation.set('published',api.ui.setRoot(screen((frame==2 or frame==3) and 3 or 1)))
if frame==4 then error('native boom') end
end}"#})).unwrap()),
        ("content/presentation.json".into(),serde_json::to_vec(&json!({"error_policy":
            {"ui_capacity":"keep_previous","script_errors":"continue","max_consecutive_script_errors":60}})).unwrap())])};
    let boot=|settings:Settings|App::new(package(),settings,None,Instant::now(),
        save::Store::Unavailable("save disabled".into())).unwrap();
    let run=|app:&mut App,ticks:usize|(0..ticks).try_for_each(|_|app.advance_tick());
    let mut play=boot(Default::default());
    run(&mut play,6).unwrap();
    assert_eq!(play.snapshot().frame,6,"interactive play kept running");
    let report=play.game.error_policy_report(&play.picture_errors());
    assert_eq!(report["source"],"package");
    assert_eq!(report["policy"]["ui_capacity"],"keep_previous");
    assert_eq!((report["recovered_errors"]["ui_rejections"].clone(),report["recovered_errors"]["script_errors"].clone()),(json!(2),json!(1)));
    assert_eq!(report["recovered_errors"]["last_ui_rejection"]["node"],"panel-3");
    assert_eq!(play.snapshot().ui.as_ref().unwrap().children.len(),1,"the previous screen stayed published");
    let mut tool=boot(Settings{headless:true,frames:6,..Default::default()});
    assert_eq!(tool.game.error_policy_report(&tool.picture_errors())["source"],"tool_run");
    assert!(!tool.game.is_lenient());
    let error=run(&mut tool,6).unwrap_err();
    assert!(error.contains("UI_NODE_LIMIT"),"{error}");
    let mut forced=boot(Settings{headless:true,frames:6,error_policy:Some("package".into()),..Default::default()});
    run(&mut forced,6).unwrap();
    assert_eq!(forced.snapshot().recovered_errors.as_ref().unwrap().script_errors,1);
    let mut strict=boot(Settings{error_policy:Some("strict".into()),..Default::default()});
    assert!(run(&mut strict,6).unwrap_err().contains("UI_NODE_LIMIT"));
}

#[test]
fn native_save_is_written_restored_on_the_next_boot_and_untouched_by_replay() {
    let dir=std::env::temp_dir().join(format!("unone-native-save-boot-{}",std::process::id()));
    let _=std::fs::remove_dir_all(&dir);
    let package=||Package {on_demand: None, code: Default::default(), digest:"fixture".into(),files:std::collections::BTreeMap::from([("content/project.json".into(),serde_json::to_vec(&json!({
        "config":{"name":"native-save","entry_script":"main.luau","systems":{"physics2d":false,"physics3d":false}},
        "scene":{"entities":[]},
        "script":r#"
local base,ticks=0,0
return {start=function(api)
local saved=api.save.get()
base=saved and saved.count or 0
api.observation.set('restored',base)
end,update=function(api)
ticks+=1
-- From the third tick on, an identical payload is set again every tick.
api.save.set({count=base+math.min(ticks,2)})
end}"#})).unwrap())])};
    let boot=|settings:Settings,store|{
        let mut app=App::new(package(),settings,None,Instant::now(),store).unwrap();
        for _ in 0..5 {app.advance_tick().unwrap();}
        (app.snapshot().observations["restored"].clone(),app.game.save_report())
    };
    let file=dir.join("nested/save.json");
    let explicit=||Settings {headless:true,frames:5,save:Some(file.clone()),..Default::default()};
    let no_store=||save::Store::Unavailable("--save is explicit".into());
    let (restored,report)=boot(explicit(),no_store());
    assert_eq!((restored,&report["restored"],&report["writes"]),(json!(0),&json!(false),&json!(2)),"{report}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(),r#"{"count":2}"#);
    assert!(!dir.join("nested/save.json.tmp").exists());
    let (restored,report)=boot(explicit(),no_store());
    assert_eq!((restored,&report["restored"],&report["writes"]),(json!(2),&json!(true),&json!(2)),"{report}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(),r#"{"count":4}"#);

    // Replay must ignore a save at the platform location ordinary play uses.
    let default_file=dir.join("Unone/native-save/save.json");
    std::fs::create_dir_all(default_file.parent().unwrap()).unwrap();
    std::fs::copy(&file,&default_file).unwrap();
    let inputs=dir.join("inputs.json");
    std::fs::write(&inputs,"[]").unwrap();
    let replay=|save|Settings {input_sequence:Some(inputs.clone()),fixed_tick:true,frames:5,save,..Default::default()};
    let (restored,report)=boot(replay(None),save::Store::PerProject(dir.join("Unone")));
    assert_eq!((restored,&report["enabled"],&report["disabled_reason"]),(json!(0),&json!(false),&json!("input_replay")),"{report}");
    // One it is given is where it starts, every time: it writes nothing.
    for _ in 0..2 {
        let (restored,report)=boot(replay(Some(default_file.clone())),no_store());
        assert_eq!((restored,&report["enabled"],&report["restored"]),(json!(4),&json!(false),&json!(true)),"{report}");
    }
    assert_eq!(std::fs::read_to_string(&default_file).unwrap(),r#"{"count":4}"#);
    // Ordinary play restores that same file.
    let (restored,report)=boot(Default::default(),save::Store::PerProject(dir.join("Unone")));
    assert_eq!((restored,&report["source"]),(json!(4),&json!("platform_default")),"{report}");
    assert_eq!(std::fs::read_to_string(&default_file).unwrap(),r#"{"count":6}"#);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_failed_headless_run_still_writes_its_report() {
    let dir=std::env::temp_dir().join(format!("unone-native-headless-fail-{}",std::process::id()));
    let _=std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let package=Package {on_demand: None, code: Default::default(), digest:"fixture".into(),files:std::collections::BTreeMap::from([("content/project.json".into(),serde_json::to_vec(&json!({
        "config":{"name":"native-headless-fail","entry_script":"main.luau","systems":{"save":false,"physics2d":false,"physics3d":false}},
        "script":"local frame=0\nreturn {start=function(api) end,update=function(api) frame+=1 if frame==2 then error('headless boom') end end}"})).unwrap())])};
    let report=dir.join("report.json");
    let settings=Settings {headless:true,frames:3,..Default::default()};
    let mut app=App::new(package,settings,Some(report.clone()),Instant::now(),
        save::Store::Unavailable("save disabled".into())).unwrap();
    let error=app.run_headless().unwrap_err();
    assert!(error.contains("headless boom"),"{error}");
    // Like a failed GUI tool run: the report is written and names the error.
    let written:serde_json::Value=serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    assert!(written["error"].as_str().unwrap().contains("headless boom"),"{written}");
    assert_eq!(written["frame"],1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_pointer_of_the_games_own_has_a_place_only_while_the_mouse_is_over_the_window() {
    use winit::{dpi::PhysicalPosition, event::{DeviceId, Touch, TouchPhase, WindowEvent}};
    let project = json!({"config":{"name":"native-mouse"},"script":"return {start=function() end,update=function() end}"}).to_string().into_bytes();
    let package = Package { on_demand: None, code: Default::default(), digest: "fixture".into(), files: std::collections::BTreeMap::from([("content/project.json".into(), project)]) };
    let settings = Settings { headless: true, ..Default::default() };
    let mut app = App::new(package, settings, None, Instant::now(), save::Store::desktop()).unwrap();
    let snapshot = app.snapshot().clone();
    let window = Some(crate::physical::View { width: 200, height: 100, scale: 1. });
    let mut tell = |event| {
        app.controls.event(event, crate::controls::Sight { snapshot: &snapshot, window });
        app.controls.mouse()
    };
    let (device_id, position) = (DeviceId::dummy(), PhysicalPosition::new(120.5, 30.));
    let moved = || WindowEvent::CursorMoved { device_id, position };
    assert_eq!(tell(moved()), Some([120.5, 30.]));
    assert_eq!(tell(WindowEvent::CursorLeft { device_id }), None);
    assert_eq!(tell(moved()), Some([120.5, 30.]));
    let finger = Touch { device_id, phase: TouchPhase::Started, location: position, force: None, id: 1 };
    assert_eq!(tell(WindowEvent::Touch(finger)), None, "a finger plays");
    assert_eq!(tell(moved()), Some([120.5, 30.]));
    assert_eq!(tell(WindowEvent::Focused(false)), None);
}

/// Notes what the game hears and after which tick.
const LISTENER: &str = r#"
local log, ticks = {}, 0
local function note(api, word) table.insert(log, word .. '@' .. ticks) api.observation.set('log', table.concat(log, ' ')) end
return {start=function() end,
update=function(api) ticks += 1 api.observation.set('ticks', ticks) end,
onHide=function(api) note(api, 'hide') end,
onShow=function(api, away) note(api, 'show') api.observation.set('away', away) end}"#;

/// The app around the player, which only hears that the run ended.
#[derive(Default)]
struct Around(std::cell::Cell<bool>);
impl crate::host::HostLoop for Around {
    fn exit(&self) {
        self.0.set(true);
    }
    fn create_window(&self, _: winit::window::WindowAttributes) -> crate::R<crate::host::SharedWindow> {
        Err("no window in a test".into())
    }
}

/// A page with a long list, whose rows fail from `BROKEN` on.
const LONG_LIST: &str = r#"
local items={} for i=1,1000 do items[i]={id='i'..i,at=i} end
return {start=function(api)
 api.ui.setRoot({kind='screen',id='s',node='list',children={api.ui.virtualList({id='list',viewport={left=10,top=10,width=80,height=70},
  items=items,key='id',rowHeight=9,gapY=1,
  renderItem=function(item,_,key)
   if item.at>BROKEN then error('boom in a row') end
   return {{kind='button',id='row_'..key,text=key,action='Inspect_'..key,rect={x=0,y=0,width=80,height=9}}}
  end})}})
end,update=function(api) for key in pairs({i1=1,i52=1}) do if api.input.wasPressed('Inspect_'..key) then api.observation.set('pressed',key) end end end}"#;

#[test]
fn a_long_list_gets_the_rows_it_is_scrolled_to_while_the_game_stands_still_and_they_can_be_pressed() {
    use winit::{dpi::PhysicalPosition, event::{DeviceId, MouseScrollDelta, Touch, TouchPhase, WindowEvent}};
    let mut app = listener(&LONG_LIST.replace("BROKEN", "1000"), Settings::default());
    let window = Some(WINDOW);
    let tell = |app: &mut App, event| {
        let snapshot = app.snapshot().clone();
        app.controls.event(event, crate::controls::Sight { snapshot: &snapshot, window });
        app.game.scroll(&mut app.controls, window, Instant::now()).unwrap();
    };
    let has = |app: &App, id: &str| app.snapshot().ui.as_ref().unwrap().children[0].contains(id);
    let (device_id, phase) = (DeviceId::dummy(), TouchPhase::Moved);
    app.game.scroll(&mut app.controls, window, Instant::now()).unwrap();
    tell(&mut app, WindowEvent::CursorMoved { device_id, position: PhysicalPosition::new(100., 50.) });
    // 24 CSS pixels a line, three lines a step, in a window 100 high.
    for _ in 0..7 { tell(&mut app, WindowEvent::MouseWheel { device_id, delta: MouseScrollDelta::LineDelta(0., -1.), phase }); }
    assert!(has(&app, "row_i52") && !has(&app, "row_i1"));
    assert_eq!(app.snapshot().frame, 0, "without a tick");
    // 504 is scrolled: row 52 begins 6 below the upper edge of the list.
    let finger = |phase| WindowEvent::Touch(Touch { device_id, phase, location: PhysicalPosition::new(100., 20.), force: None, id: 7 });
    for phase in [TouchPhase::Started, TouchPhase::Ended] { tell(&mut app, finger(phase)); }
    for _ in 0..2 {
        let snapshot = app.snapshot().clone();
        let input = app.controls.frame(crate::controls::Sight { snapshot: &snapshot, window }).unwrap();
        app.game.begin(input, true, None);
        app.game.settle(None).unwrap();
    }
    assert_eq!(app.snapshot().observations["pressed"], "i52");
}

#[test]
fn rows_that_fail_stop_a_tool_run_and_leave_the_list_of_a_released_game_as_it_was() {
    for (policy, goes_on) in [("strict", false), ("package", true)] {
        let mut app = listener(&LONG_LIST.replace("BROKEN", "60"), Settings { error_policy: Some(policy.to_owned()), ..Default::default() });
        assert_eq!(app.game.is_lenient(), goes_on);
        let (window, device_id) = (Some(WINDOW), winit::event::DeviceId::dummy());
        app.game.scroll(&mut app.controls, window, Instant::now()).unwrap();
        let snapshot = app.snapshot().clone();
        for event in [
            winit::event::WindowEvent::CursorMoved { device_id, position: winit::dpi::PhysicalPosition::new(100., 50.) },
            winit::event::WindowEvent::MouseWheel { device_id, delta: winit::event::MouseScrollDelta::LineDelta(0., -40.), phase: winit::event::TouchPhase::Moved },
        ] {
            app.controls.event(event, crate::controls::Sight { snapshot: &snapshot, window });
        }
        let scrolled = app.game.scroll(&mut app.controls, window, Instant::now());
        assert_eq!(scrolled.as_ref().err().is_some_and(|error| error.contains("boom in a row")), !goes_on, "{scrolled:?}");
        assert_eq!(app.snapshot().ui, snapshot.ui);
    }
}

const WINDOW: crate::physical::View = crate::physical::View { width: 200, height: 100, scale: 1. };

fn listener(script: &str, settings: Settings) -> App {
    let saves = settings.save.is_some();
    let package = Package { on_demand: None, code: Default::default(), digest: "fixture".into(), files: std::collections::BTreeMap::from([
        ("content/project.json".into(), serde_json::to_vec(&json!({
            "config":{"name":"native-away","entry_script":"main.luau","systems":{"save":saves,"physics2d":false,"physics3d":false}},"script":script})).unwrap()),
        ("content/presentation.json".into(), br#"{"error_policy":{"ui_capacity":"keep_previous","script_errors":"continue","max_consecutive_script_errors":60}}"#.to_vec())
    ]) };
    App::new(package, settings, None, Instant::now(), save::Store::Unavailable("--save is explicit".into())).unwrap()
}

#[test]
fn a_game_hears_that_it_is_put_away_before_the_app_sleeps_and_of_the_return_before_it_goes_on() {
    let dir = std::env::temp_dir().join(format!("unone-native-away-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("save.json");
    let settings = Settings { save: Some(file.clone()), ..Default::default() };
    let saving = LISTENER.replace("note(api, 'hide')", "note(api, 'hide') api.save.set({ticks=ticks})");
    let (mut app, around) = (listener(&saving, settings), Around::default());
    app.controls.shown(WINDOW);
    for _ in 0..3 { app.advance_tick().unwrap(); }
    assert_eq!(app.snapshot().observations.get("log"), None, "the first look is no return");
    app.begin_tick(true).unwrap(); // One under way, as beside the drawing.
    app.on_suspended(&around);
    assert_eq!(app.snapshot().observations["log"], "hide@4");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"ticks":4}"#, "written before the system may freeze the app");
    std::thread::sleep(std::time::Duration::from_millis(120));
    app.controls.shown(WINDOW);
    for _ in 0..3 { app.advance_tick().unwrap(); }
    assert_eq!(app.snapshot().observations["log"], "hide@4 show@5");
    assert_eq!(app.snapshot().observations["ticks"], 8);
    let away = app.snapshot().observations["away"].as_f64().unwrap();
    assert!((0.1..5.).contains(&away), "{away}");
    // Losing the focus is not leaving.
    let snapshot = app.snapshot().clone();
    app.controls.event(winit::event::WindowEvent::Focused(false), crate::controls::Sight { snapshot: &snapshot, window: Some(WINDOW) });
    app.advance_tick().unwrap();
    assert_eq!(app.snapshot().observations["log"], "hide@4 show@5");
    assert!(!around.0.get());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_game_without_the_functions_gets_no_tick_as_it_is_put_away_and_a_frozen_one_hears_of_both_later() {
    let plain = "return {start=function() end, update=function() end}";
    let (mut app, around) = (listener(plain, Default::default()), Around::default());
    app.advance_tick().unwrap();
    app.on_suspended(&around);
    app.controls.shown(WINDOW);
    assert_eq!(app.snapshot().frame, 1);
    let snapshot = app.snapshot().clone();
    let input = app.controls.frame(crate::controls::Sight { snapshot: &snapshot, window: Some(WINDOW) }).unwrap();
    assert_eq!(input.visibility, None);
    let mut app = listener(LISTENER, Settings { freeze_simulation: true, ..Default::default() });
    app.advance_tick().unwrap();
    app.on_suspended(&around);
    assert_eq!(app.snapshot().frame, 1, "a frozen game stands still");
    app.controls.shown(WINDOW);
    app.advance_tick().unwrap();
    assert_eq!(app.snapshot().observations["log"], "hide@1 show@1");
}

#[test]
fn a_minimized_window_puts_away_only_a_game_that_hears_of_it_and_no_measurement() {
    let plain = "return {start=function() end, update=function() end}";
    for (script, settings, away) in [
        (LISTENER, Settings::default(), true),
        (plain, Settings::default(), false),
        (LISTENER, Settings { frames: 5, ..Default::default() }, false),
    ] {
        let mut app = listener(script, settings);
        app.advance_tick().unwrap();
        for _ in 0..2 { app.on_minimized(true).unwrap(); }
        assert_eq!((app.pace.is_paused(), app.snapshot().frame), (away, if away { 2 } else { 1 }), "{script}");
        // The app itself goes to the background: the game heard of that.
        app.on_suspended(&Around::default());
        assert_eq!(app.snapshot().observations.get("log").and_then(|log| log.as_str()), (script == LISTENER).then_some("hide@1"));
    }
}

#[test]
fn a_failure_while_the_game_is_put_away_ends_the_run_with_its_reason() {
    let script = LISTENER.replace("note(api, 'hide')", "error('boom in onHide')");
    let (mut app, around) = (listener(&script, Settings { error_policy: Some("strict".into()), ..Default::default() }), Around::default());
    app.advance_tick().unwrap();
    app.on_suspended(&around);
    assert!(around.0.get());
    assert!(app.error().unwrap().contains("boom in onHide"), "{:?}", app.error());
}
