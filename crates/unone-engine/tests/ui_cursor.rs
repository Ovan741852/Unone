use serde_json::json;
use unone_engine::EngineRuntime;

fn runtime(body: &str) -> EngineRuntime {
    EngineRuntime::load_source("cursor", "main.luau", format!("return {{start=function(api) {body} end,update=function()end}}"), None)
        .unwrap()
}

#[test]
fn default_cursor_keeps_old_snapshot_shape() {
    let r = runtime("");
    assert!(serde_json::to_value(r.observe()).unwrap().get("ui_cursor").is_none());
}

#[test]
fn cursor_image_is_detached_and_reset_is_explicit() {
    let r = runtime(
        "local c={kind='image',asset='texture://point',width=17,height=19,hotspot_x=3,hotspot_y=5,filter='nearest'};api.ui.setCursor(c);c.width=200",
    );
    let j = serde_json::to_value(r.observe()).unwrap();
    assert_eq!(
        j["ui_cursor"],
        json!({"kind":"image","asset":"texture://point","width":17,"height":19,"hotspot_x":3,"hotspot_y":5,"filter":"nearest"})
    );
    let r = runtime("api.ui.setCursor({kind='hidden'});api.ui.setCursor({kind='default'})");
    assert!(serde_json::to_value(r.observe()).unwrap().get("ui_cursor").is_none());
}

#[test]
fn a_pose_is_published_and_one_at_rest_keeps_the_old_shape() {
    let still = "asset='texture://point',width=17,height=19,hotspot_x=3,hotspot_y=5,filter='linear'";
    let r = runtime(&format!(
        "api.ui.setCursor({{kind='image',{still},size=11.5,source={{x=0,y=64,width=64,height=64}},rotation=-0.5,scale_x=1.25,scale_y=-1,offset_y=-6}})"
    ));
    assert_eq!(
        serde_json::to_value(r.observe()).unwrap()["ui_cursor"],
        json!({"kind":"image","asset":"texture://point","width":17,"height":19,"hotspot_x":3,"hotspot_y":5,"filter":"linear",
            "size":11.5,"source":{"x":0.0,"y":64.0,"width":64.0,"height":64.0},"rotation":-0.5,"scale_x":1.25,"scale_y":-1.0,"offset_y":-6.0})
    );
    let r = runtime(&format!("api.ui.setCursor({{kind='image',{still},rotation=0,scale_x=1,scale_y=1,offset_x=0,offset_y=0}})"));
    let published = serde_json::to_value(r.observe()).unwrap()["ui_cursor"].clone();
    assert!(
        ["size", "source", "rotation", "scale_x", "scale_y", "offset_x", "offset_y"].iter().all(|field| published.get(field).is_none()),
        "{published}"
    );
}

#[test]
fn invalid_cursor_is_rejected_before_replacing_last_valid_state() {
    let invalid = [
        "{kind='hand'}",
        "{kind='hidden',asset='texture://x'}",
        "{kind='image',asset='texture://x',width=0,height=9,hotspot_x=0,hotspot_y=0,filter='nearest'}",
        "{kind='image',asset='texture://x',width=17,height=9,hotspot_x=17,hotspot_y=0,filter='nearest'}",
        "{kind='image',asset='texture://x',width=17.5,height=9,hotspot_x=0,hotspot_y=0,filter='nearest'}",
        "{kind='image',asset='texture://x',width=17,height=9,hotspot_x=0,hotspot_y=0,filter='cubic'}",
        "{kind='image',asset='',width=17,height=9,hotspot_x=0,hotspot_y=0,filter='nearest'}",
        "{kind='image',asset='texture://x',width=513,height=9,hotspot_x=0,hotspot_y=0,filter='nearest'}",
        "{kind='image',asset='texture://x',width=17,height=9,hotspot_x=0,hotspot_y=0,filter='nearest',unknown=true}",
        "{kind='image',asset='texture://x',width=17,height=9,hotspot_x=0,hotspot_y=0,filter='nearest',rotation=1/0}",
        "{kind='image',asset='texture://x',width=17,height=9,hotspot_x=0,hotspot_y=0,filter='nearest',scale_x=4.5}",
        "{kind='image',asset='texture://x',width=17,height=9,hotspot_x=0,hotspot_y=0,filter='nearest',source={x=0,y=0,width=0,height=9}}",
        "{kind='image',asset='texture://x',width=17,height=9,hotspot_x=0,hotspot_y=0,filter='nearest',source={x=-1,y=0,width=4,height=9}}",
        "{kind='image',asset='texture://x',width=17,height=9,hotspot_x=0,hotspot_y=0,filter='nearest',size=0}",
        "{kind='image',asset='texture://x',width=17,height=9,hotspot_x=0,hotspot_y=0,filter='nearest',size=26}",
        "{kind='image',asset='texture://x',width=17,height=9,hotspot_x=0,hotspot_y=0,filter='nearest',offset_x=513}",
        "{kind='hidden',rotation=1}",
    ];
    for value in invalid {
        let r = runtime(&format!("api.ui.setCursor({{kind='hidden'}});assert(not pcall(api.ui.setCursor,{value}))"));
        assert_eq!(serde_json::to_value(r.observe()).unwrap()["ui_cursor"], json!({"kind":"hidden"}));
    }
}
