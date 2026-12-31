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
