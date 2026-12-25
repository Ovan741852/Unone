//! `@unone/skeleton`: the bundled package through the engine that publishes its quads.
#![cfg(feature = "ui")]
use serde_json::{Value, json};
use unone_engine::{EngineRuntime, SourceProject};

const SKELETON: &str = r#"
local DATA={bones={{name='root'},{name='arm',parent='root',x=10,rotation=90},{name='hand',parent='arm',x=5}},
 slots={{name='body',bone='root',attachment='body'},{name='fist',bone='hand',attachment='fist',color='ff800080'}},
 skins={{name='default',attachments={body={body={width=4,height=8}},fist={fist={x=1,width=2,height=2},open={width=2,height=2}}}}},
 animations={swing={bones={arm={rotate={{time=0,value=0},{time=1,value=-90},{time=2,value=-90}}},hand={translate={{time=0,x=0,y=0,curve='stepped'},{time=1,x=3,y=0}}}},
  slots={fist={attachment={{time=1,name='open'}},alpha={{time=0,value=1},{time=2,value=0}}}},
  drawOrder={{time=1,offsets={{slot='fist',offset=-1}}}},events={{time=1,name='hit',int=7}}},
  soft={bones={arm={rotate={{time=0,value=0,curve={0,0,0.5,1}},{time=1,value=1}}}}},old={bones={arm={rotate={{time=0,angle=0,curve=0.25,c2=0,c3=0.75,c4=1},{time=1,angle=1}}}}}}}
local REGIONS={body={asset='texture://a',source={x=0,y=0,width=4,height=8}},fist={asset='texture://a'},open={asset='texture://b'}}
local function near(a,b,what) assert(math.abs(a-b)<1e-6,(what or '')..': '..a..' is not '..b) end
"#;

fn run(declared: bool, body: &str) -> Result<Value, String> {
    let mut config = json!({"name":"skeleton","entry_script":"main.luau"});
    if declared {
        config["runtime_packages"] = json!({"@unone/skeleton":"0.1.0"});
    }
    let source = format!("{SKELETON}\nreturn {{start=function(api) {body} end,update=function() end}}");
    let project = SourceProject { config: serde_json::from_value(config).unwrap(), source, ..SourceProject::default() };
    let mut runtime = EngineRuntime::load_source_project(project).map_err(|e| format!("{e:?}"))?;
    let snapshot = runtime.tick().map_err(|e| format!("{e:?}"))?;
    Ok(serde_json::to_value(&snapshot.ui).unwrap())
}

#[test]
fn bones_carry_their_pictures_and_the_engine_accepts_the_quads() {
    let ui = run(
        true,
        "local s=api.ui.skeleton.create(DATA,REGIONS); near(s.animations.swing,2)
        local q={}; assert(s.draw(q,{x=50,y=50,scale_x=2,scale_y=3})==2)
        local b=q[1].transform; near(b.a,8);near(b.b,0);near(b.d,24);near(b.tx,50-4);near(b.ty,50-12); assert(q[1].source.height==8)
        local x,y=s.point('hand',{x=50,y=50,scale_x=2,scale_y=3}); near(x,70);near(y,65)
        near(q[2].opacity,128/255);near(q[2].tint[2],128/255); assert(q[2].asset=='texture://a')
        api.ui.setRoot({kind='screen',id='s',node='s',children={{kind='image_batch',id='hero',rect={x=0,y=0,width=100,height=100},quads=q}}})",
    )
    .unwrap();
    assert_eq!(ui["children"][0]["quads"].as_array().unwrap().len(), 2, "{ui}");
    assert_eq!(ui["children"][0]["quads"][0]["transform"]["d"], json!(24.0));
}

#[test]
fn timelines_curves_order_events_and_mixing_follow_the_format() {
    run(
        true,
        "local s=api.ui.skeleton.create(DATA,REGIONS); local function at(t,more) local p={animation='swing',time=t}; for k,v in more or {} do p[k]=v end; return s.point('hand',p) end
        local x,y=at(0); near(x,10);near(y,5); x,y=at(0.5); near(x,10+5*math.cos(math.pi/4),'half');near(y,5*math.sin(math.pi/4))
        x,y=at(1); near(x,18);near(y,0); x,y=at(9); near(x,18,'held'); x,y=at(2.5,{loop=true}); near(x,10+5*math.cos(math.pi/4),'loop')
        x,y=at(1,{from={},mix=0.5}); near(x,10+6.5*math.cos(math.pi/4),'mix')
        local q={}; s.draw(q,{animation='swing',time=1}); assert(q[1].asset=='texture://b','order'); near(q[1].opacity,0.5)
        q={}; assert(s.draw(q,{animation='swing',time=2})==1,'faded'); q={}; assert(s.draw(q,{slots={fist=true},opacity=0.5})==1); near(q[1].opacity,64/255)
        assert(#s.events('swing',0,0.9)==0); local e=s.events('swing',0.9,1); assert(#e==1 and e[1].name=='hit' and e[1].int==7)
        -- cubic with control points (0,0) and (.5,1): at u=.5 time is .3125 and value .5
        for _,case in {{'soft',0.3125},{'old',0.5}} do local px=s.point('hand',{animation=case[1],time=case[2]}); near(px,10+5*math.cos(math.rad(90.5)),case[1]) end",
    )
    .unwrap();
}

#[test]
fn undeclared_unsupported_and_broken_skeletons_say_so() {
    for (declared, body, code) in [
        (false, "assert(not api.ui.skeleton.info().declared); api.ui.skeleton.create(DATA,REGIONS)", "SKELETON_PACKAGE_NOT_DECLARED"),
        (true, "REGIONS.open=nil; api.ui.skeleton.create(DATA,REGIONS)", "SKELETON_REGION_MISSING"),
        (true, "DATA.ik={{name='leg'}}; api.ui.skeleton.create(DATA,REGIONS)", "SKELETON_UNSUPPORTED"),
        (true, "DATA.skins[1].attachments.body.body.type='mesh'; api.ui.skeleton.create(DATA,REGIONS)", "SKELETON_UNSUPPORTED"),
        (true, "DATA.bones[2].parent='tail'; api.ui.skeleton.create(DATA,REGIONS)", "SKELETON_DATA_INVALID"),
        (true, "DATA.bones[2].x=0/0; api.ui.skeleton.create(DATA,REGIONS)", "SKELETON_DATA_INVALID"),
        (true, "api.ui.skeleton.create(DATA,REGIONS).draw({},{animation='fly'})", "SKELETON_ANIMATION_UNKNOWN"),
    ] {
        let error = run(declared, body).unwrap_err();
        assert!(error.contains(code), "{body}: {error}");
    }
}
