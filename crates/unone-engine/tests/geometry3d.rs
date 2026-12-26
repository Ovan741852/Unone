//! Retained world meshes and the curved/rect camera through the Luau API.
use unone_engine::{EngineRuntime, InputFrame};

const SCRIPT: &str = r#"
local function quad(lift)
  local v=buffer.create(4*36)
  for i,p in {{0,0},{1,0},{0,1},{1,1}} do
    local o=(i-1)*36
    buffer.writef32(v,o,p[1]);buffer.writef32(v,o+4,lift);buffer.writef32(v,o+8,p[2])
    buffer.writef32(v,o+12,p[1]);buffer.writef32(v,o+16,p[2])
    for c=0,3 do buffer.writef32(v,o+20+c*4,1) end
  end
  local ix=buffer.create(24)
  for i,n in {0,2,1,1,2,3} do buffer.writeu32(ix,(i-1)*4,n) end
  return v,ix
end
local ticks=0
return {start=function(api)
  api.camera.setTransform({projection='perspective',position={x=0,y=10,z=10},target={x=0,y=0,z=0},
    curvature=0.002,rect={x=0.2,y=0,width=0.8,height=1}})
  local v,ix=quad(0)
  api.geometry3d.set('ground',{vertices=v,indices=ix,texture='texture://ground',material={filter='nearest',double_sided=true}})
  local t=api.camera.getTransform()
  assert(t.curvature==0.002 and t.rect.x==0.2 and t.rect.width==0.8)
  -- Invalid content fails before changing the current mesh.
  local bad=buffer.create(35)
  assert(not pcall(api.geometry3d.set,'ground',{vertices=bad,indices=ix}))
  assert(not pcall(api.geometry3d.set,'ground',{vertices=v,indices=ix,material={blend='glow'}}))
  assert(not pcall(api.geometry3d.set,'ground',{vertices=v,indices=ix,extra=1}))
  assert(not pcall(api.geometry3d.setTransform,'missing',{}))
  assert(not pcall(api.camera.setTransform,{projection='perspective',position={x=0,y=1,z=1},target={x=0,y=0,z=0},rect={x=0.5,y=0,width=0.8,height=1}}))
  assert(not pcall(api.camera.setTransform,{projection='perspective',position={x=0,y=1,z=1},target={x=0,y=0,z=0},curvature=0/0}))
end,update=function(api)
  ticks+=1
  if ticks==1 then api.geometry3d.setTransform('ground',{position={x=3,y=0,z=0}}) end
  if ticks==2 then api.geometry3d.setVisible('ground',false) end
  if ticks==3 then local v,ix=quad(1);api.geometry3d.set('ground',{vertices=v,indices=ix,texture='texture://ground'}) end
  if ticks==4 then api.geometry3d.remove('ground') end
  -- Omitted curvature/rect keep their values.
  api.camera.setTransform({projection='perspective',position={x=ticks,y=10,z=10},target={x=0,y=0,z=0}})
end}"#;

#[test]
fn retained_meshes_keep_their_revision_across_placement_and_camera_changes() {
    let mut runtime = EngineRuntime::load_source("geometry", "main.luau", SCRIPT, None).unwrap();
    let snapshot = runtime.observe();
    let ground = &snapshot.geometry3d["ground"];
    let first = ground.revision;
    assert_eq!((ground.vertex_count(), ground.index_count()), (4, 6));
    let json = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(json["camera3d"]["curvature"], 0.002);
    assert_eq!(json["camera3d"]["rect"]["width"], 0.8);
    assert_eq!(json["geometry3d"]["ground"]["material"]["filter"], "nearest");
    assert_eq!(json["geometry3d"]["ground"]["revision"], first);
    assert!(json["geometry3d"]["ground"].get("vertices").is_none(), "canonical observations identify content by revision, not bytes");
    assert!(json["geometry3d"]["ground"].get("transform").is_none(), "placement is published apart from content");
    assert_eq!(json["geometry3d_placements"]["ground"]["visible"], true);
    let idle = InputFrame::default();
    runtime.tick_with_input(&idle).unwrap();
    let moved = runtime.observe();
    assert_eq!(moved.geometry3d["ground"].revision, first);
    assert_eq!(moved.geometry3d["ground"].transforms[0].position.x, 3.0);
    assert_eq!(moved.camera3d.as_ref().unwrap().curvature, 0.002);
    assert_eq!(moved.camera3d.as_ref().unwrap().position.x, 1.0);
    runtime.tick_with_input(&idle).unwrap();
    assert!(!runtime.observe().geometry3d["ground"].visible);
    runtime.tick_with_input(&idle).unwrap();
    let changed = runtime.observe();
    assert_eq!(changed.geometry3d["ground"].revision, first + 1);
    assert!(changed.geometry3d["ground"].visible, "set replaces placement too");
    runtime.tick_with_input(&idle).unwrap();
    assert!(runtime.observe().geometry3d.is_empty());
    assert!(serde_json::to_value(runtime.observe()).unwrap().get("geometry3d").is_none());
}

#[test]
fn a_camera_keeps_the_direction_it_calls_up_and_only_shows_one_that_is_not_y() {
    let script = "local ticks=0
    return {start=function(api)
      api.camera.setTransform({projection='perspective',position={x=0,y=-5,z=5},target={x=0,y=0,z=0}})
      local up=(api.camera.getTransform() :: any).up
      assert(up.x==0 and up.y==1 and up.z==0)
    end,update=function(api)
      ticks+=1
      if ticks==1 then api.camera.setTransform({position={x=5,y=0,z=5},target={x=0,y=0,z=0},up={x=0,y=0,z=1}}) end
      if ticks==2 then
        for _,up in {{x=0,y=0,z=0},{x=0/0,y=0,z=1},{x=0,y=1}} do
          assert(not pcall(api.camera.setTransform,{position={x=9,y=0,z=5},target={x=0,y=0,z=0},up=up}))
        end
        api.camera.setTransform({position={x=0,y=5,z=5},target={x=0,y=0,z=0}})
      end
    end}";
    let mut runtime = EngineRuntime::load_source("up", "main.luau", script, None).unwrap();
    assert!(
        serde_json::to_value(runtime.observe()).unwrap()["camera3d"].get("up").is_none(),
        "recordings made before it existed keep their digests"
    );
    let idle = InputFrame::default();
    runtime.tick_with_input(&idle).unwrap();
    assert_eq!(serde_json::to_value(runtime.observe()).unwrap()["camera3d"]["up"]["z"], 1.0);
    runtime.tick_with_input(&idle).unwrap();
    let camera = runtime.observe().camera3d.clone().unwrap();
    assert_eq!((camera.position.y, camera.up.z), (5.0, 1.0), "left out, it stays");
}

#[test]
fn orthographic_cameras_reject_perspective_only_settings() {
    let script = "return {start=function(api)
      assert(not pcall(api.camera.setTransform,{projection='orthographic',position={x=0,y=0,z=0},curvature=0.1}))
      assert(not pcall(api.camera.setTransform,{projection='orthographic',position={x=0,y=0,z=0},rect={x=0,y=0,width=1,height=1}}))
      assert(not pcall(api.camera.setTransform,{projection='orthographic',position={x=0,y=0,z=0},up={x=0,y=0,z=1}}))
    end,update=function()end}";
    let runtime = EngineRuntime::load_source("ortho", "main.luau", script, None).unwrap();
    assert!(runtime.observe().camera3d.is_none());
}

#[test]
fn instances_billboards_and_a_left_handed_camera_round_trip_through_luau() {
    let script = r#"
local function sprite()
  local v=buffer.create(3*44)
  for i=0,2 do
    local o=i*44
    buffer.writef32(v,o,1);buffer.writef32(v,o+4,2);buffer.writef32(v,o+8,3)
    buffer.writef32(v,o+12,i*8-8);buffer.writef32(v,o+16,-16)
    for c=0,3 do buffer.writef32(v,o+28+c*4,1) end
  end
  local ix=buffer.create(12)
  for i=0,2 do buffer.writeu32(ix,i*4,i) end
  return v,ix
end
return {start=function(api)
  api.camera.setTransform({projection='perspective',position={x=0,y=5,z=-5},target={x=0,y=0,z=0},handedness='left'})
  assert(api.camera.getTransform().handedness=='left')
  assert(not pcall(api.camera.setTransform,{projection='perspective',position={x=0,y=5,z=-5},target={x=0,y=0,z=0},handedness='up'}))
  local v,ix=sprite()
  api.geometry3d.set('person',{vertices=v,indices=ix,material={billboard='screen',depth_bias=0.25,blend='cutout'}})
  api.geometry3d.setTransforms('person',{{position={x=-128,y=0,z=0}},{},{position={x=128,y=0,z=0}}})
  assert(not pcall(api.geometry3d.setTransforms,'person',{{scale={x=-1,y=1,z=1}}}))
  -- A 44-byte billboard buffer is not a plain mesh.
  assert(not pcall(api.geometry3d.set,'plain',{vertices=v,indices=ix}))
end,update=function()end}"#;
    let runtime = EngineRuntime::load_source("sprites", "main.luau", script, None).unwrap();
    let snapshot = runtime.observe();
    assert_eq!(snapshot.camera3d.as_ref().unwrap().handedness, unone_engine::CameraHandedness::Left);
    let person = &snapshot.geometry3d["person"];
    assert_eq!((person.vertex_count(), person.transforms.len(), person.format()), (3, 3, unone_engine::GEOMETRY3D_BILLBOARD_FORMAT));
    let json = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(json["camera3d"]["handedness"], "left");
    assert_eq!(json["geometry3d_placements"]["person"]["transforms"][2]["position"]["x"], 128.0);
    assert_eq!(json["geometry3d"]["person"]["material"]["billboard"], "screen");
}

#[test]
fn instances_carry_their_own_tint_and_opacity() {
    let script = r#"
local v=buffer.create(3*36)
for i=0,2 do buffer.writef32(v,i*36,i);for c=0,3 do buffer.writef32(v,i*36+20+c*4,1) end end
local ix=buffer.create(12)
for i=0,2 do buffer.writeu32(ix,i*4,i) end
return {start=function(api)
  api.geometry3d.set('blades',{vertices=v,indices=ix})
  local three={{position={x=0,y=0,z=0}},{position={x=1,y=0,z=0}},{position={x=2,y=0,z=0}}}
  api.geometry3d.setTransforms('blades',three,{{},{opacity=.5},{tint={1,.75,.25}}})
  -- One colour per transform, each value in 0..1, and only tint and opacity.
  assert(not pcall(api.geometry3d.setTransforms,'blades',three,{{},{}}))
  assert(not pcall(api.geometry3d.setTransforms,'blades',three,{{},{opacity=2},{}}))
  assert(not pcall(api.geometry3d.setTransforms,'blades',three,{{},{tint={1,1}},{}}))
  assert(not pcall(api.geometry3d.setTransforms,'blades',three,{{},{alpha=.5},{}}))
  api.geometry3d.set('plain',{vertices=v,indices=ix})
  api.geometry3d.setTransforms('plain',three,{{},{},{}})
end,update=function()end}"#;
    let runtime = EngineRuntime::load_source("tints", "main.luau", script, None).unwrap();
    let snapshot = runtime.observe();
    assert_eq!(snapshot.geometry3d["blades"].colors, vec![[1., 1., 1., 1.], [1., 1., 1., 0.5], [1., 0.75, 0.25, 1.]]);
    let json = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(json["geometry3d_placements"]["blades"]["colors"][1][3], 0.5);
    // White, opaque instances publish no colours, so placements of games that never tint are unchanged.
    assert!(json["geometry3d_placements"]["plain"].get("colors").is_none());
}

const COUNTED: &str = r#"
-- One quad written into buffers with room for three: the counts name the quad.
local function quad(v,ix)
  for i,p in {{0,0},{1,0},{0,1},{1,1}} do
    local o=(i-1)*36
    buffer.writef32(v,o,p[1]);buffer.writef32(v,o+8,p[2])
    buffer.writef32(v,o+12,p[1]);buffer.writef32(v,o+16,p[2])
    for c=0,3 do buffer.writef32(v,o+20+c*4,1) end
  end
  for i,n in {0,2,1,1,2,3} do buffer.writeu32(ix,(i-1)*4,n) end
end
return {start=function(api)
  local v,ix=buffer.create(12*36),buffer.create(18*4)
  quad(v,ix)
  -- Bytes past the counts are not read: not even checked.
  buffer.writef32(v,4*36+20,7);buffer.writeu32(ix,6*4,99)
  api.geometry3d.set('counted',{vertices=v,indices=ix,vertex_count=4,index_count=6})
  local ev,eix=buffer.create(4*36),buffer.create(6*4)
  quad(ev,eix)
  api.geometry3d.set('exact',{vertices=ev,indices=eix})
  assert(not pcall(api.geometry3d.set,'counted',{vertices=v,indices=ix,vertex_count=13,index_count=6}))
  assert(not pcall(api.geometry3d.set,'counted',{vertices=v,indices=ix,vertex_count=4,index_count=19}))
  assert(not pcall(api.geometry3d.set,'counted',{vertices=v,indices=ix,vertex_count=4.5,index_count=6}))
  assert(not pcall(api.geometry3d.set,'counted',{vertices=v,indices=ix,vertex_count=-4,index_count=6}))
end,update=function(api) end}"#;

#[test]
fn counts_make_a_mesh_of_the_first_part_of_larger_buffers() {
    let runtime = EngineRuntime::load_source("counted", "main.luau", COUNTED, None).unwrap();
    let snapshot = runtime.observe();
    let (counted, exact) = (&snapshot.geometry3d["counted"], &snapshot.geometry3d["exact"]);
    assert_eq!((counted.vertex_count(), counted.index_count()), (4, 6));
    assert_eq!(counted.format(), exact.format());
    assert_eq!(*counted.vertices, *exact.vertices, "only the counted vertices are kept");
    assert_eq!(*counted.indices, *exact.indices, "only the counted indices are kept");
}

const BATCHED: &str = r#"
return {start=function(api)
  local v=buffer.create(3*36);local ix=buffer.create(12)
  for i=0,2 do buffer.writef32(v,i*36,i);buffer.writeu32(ix,i*4,i) end
  for _,id in {'house','fence'} do
    api.geometry3d.set(id,{vertices=v,indices=ix})
    api.geometry3d.setBatch(id,'square')
  end
  assert(not pcall(api.geometry3d.setBatch,'missing','square'))
  assert(not pcall(api.geometry3d.setBatch,'house',''))
  local flag=buffer.create(3*44)
  api.geometry3d.set('sign',{vertices=flag,indices=ix,material={billboard='screen'}})
  local fine,why=pcall(api.geometry3d.setBatch,'sign','square')
  assert(not fine and string.find(tostring(why),'mesh "sign" cannot be batched: it is a screen billboard',1,true))
end,update=function(api)
  api.geometry3d.setBatch('fence')
end}"#;

#[test]
fn a_batch_is_a_name_beside_the_placement_and_the_meshes_stay_themselves() {
    let mut runtime = EngineRuntime::load_source("batched", "main.luau", BATCHED, None).unwrap();
    let before = serde_json::to_value(runtime.observe()).unwrap();
    assert_eq!(before["geometry3d_placements"]["house"]["batch"], "square");
    assert!(before["geometry3d_placements"]["sign"].get("batch").is_none(), "a mesh without one publishes what it did before");
    assert_eq!(before["geometry3d"]["fence"]["vertex_count"], 3);
    runtime.tick_with_input(&InputFrame::default()).unwrap();
    let after = serde_json::to_value(runtime.observe()).unwrap();
    assert!(after["geometry3d_placements"]["fence"].get("batch").is_none());
    assert_eq!(after["geometry3d"], before["geometry3d"]);
}
