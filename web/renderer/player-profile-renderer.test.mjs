// The whole renderer with the player's profiler. The test plays the player's role: one draw event per call.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openRenderer,createPictures} from './fixtures/webgl.mjs';
import {frameProfileCases} from './projected-frame-profile.js';
import {createPlayerProfiler} from '../shared/raster-diagnostics.mjs';

const SIZE=[128,72],assets=['white','pending'].map(id=>({id,kind:'texture2d',source:id+'.png'}));
async function open(profiler){
  const pictures=createPictures(),lab=await openRenderer({size:SIZE,frames:true,pictures,assets,...(profiler?{profiler}:{})});
  const f={...lab,pictures,frame:frameProfileCases(...SIZE).find(({id})=>id==='alpha-always').frame,
    draw(){
      const run=()=>lab.renderer.draw({projected_world_visible:false,projected_frame:f.frame});
      if(!profiler)return run();
      const event=profiler.begin('draw');profiler.within(event,'renderer_draw',run);
      return profiler.end(event,profiler.outcomeOf(event)??'returned');
    },
    change(edit){f.frame=structuredClone(f.frame);edit(f.frame);}};
  lab.calls.length=0;
  return f;
}
const names=event=>event.spans.filter(span=>span.parent==='renderer_draw').map(span=>span.name);

test('a draw reports ordered renderer phases, completed outcome, frame geometry and resource deltas',async()=>{
  const f=await open(createPlayerProfiler({limit:32})),event=f.draw();
  assert.equal(event.status,'completed');
  assert.deepEqual(names(event),['snapshot_policy','frame_decode_validate','frame_identity','legacy_projected_terrain_validate','presentation_hooks','resize_raster_validate',
    'scene_sync','subrenderer_prepare','projected_prepare_texture_sweep','frame_resource_prepare','ordinary_render_submit','frame_pass_submit']);
  const [draw]=f.frame.draws;
  assert.deepEqual([event.attrs.frame_revision,event.attrs.frame_draws,event.attrs.frame_geometry_bytes],[String(f.frame.revision),1,draw.vertex_count*40+draw.index_count*4]);
  assert.equal(event.resources.frame_resources.delta.frame_geometry_builds,1);assert.equal(event.resources.frame_resources.after.frame_live_geometries,1);
  assert.equal(event.resources.frame_decoder.delta.geometry_decodes,1);assert.deepEqual(event.resources.raster.after,{status:'validated',context_epoch:1,target_generation:1});
  f.renderer.dispose();
});
test('repeated redraw without an update is a new draw identity that rebuilds and decodes nothing',async()=>{
  const f=await open(createPlayerProfiler({limit:32})),first=f.draw(),again=f.draw();
  assert.deepEqual([first.id,again.id],['draw:1','draw:2']);assert.equal(again.status,'completed');
  // Frozen frame draws skip staging for unchanged same-revision content: no rebuild, build, dispose or reuse count.
  assert.deepEqual(['frame_rebuilds','frame_geometry_builds','frame_geometry_disposes','frame_material_builds'].map(name=>again.resources.frame_resources.delta[name]),[0,0,0,0]);
  assert.equal(again.resources.frame_resources.after.frame_live_geometries,first.resources.frame_resources.after.frame_live_geometries);
  assert.equal(again.resources.frame_decoder.delta.geometry_decodes,0);assert.equal(again.resources.frame_decoder.delta.geometry_reuses,1);
  f.renderer.dispose();
});
test('pending textures and unavailable raster are explicit outcomes; context lifecycle is recorded',async()=>{
  const profiler=createPlayerProfiler({limit:32}),f=await open(profiler);
  f.pictures.hold('pending');f.change(frame=>{frame.draws[0].texture='pending';});
  const pending=f.draw();assert.equal(pending.status,'pending_frame_resources');assert.equal(names(pending).at(-1),'frame_resource_prepare');
  assert.equal(pending.resources.frame_resources.delta.frame_geometry_builds,0);
  f.lose();f.tellLost();assert.equal(f.draw().status,'skipped_raster_unavailable');f.restore();
  const contexts=profiler.report().events.filter(event=>event.kind==='context');
  assert.deepEqual(contexts.map(event=>[event.id,event.status,event.attrs.context_epoch]),[['context:1','lost',1],['context:2','restored',2]],'duplicate loss is not a second transition');
  f.renderer.dispose();
});
test('profiling does not change what the GPU is told, nor same-revision new-Core behavior',async()=>{
  async function run(profiler){
    const f=await open(profiler);f.draw();f.draw();
    f.pictures.hold('pending');f.change(frame=>{frame.draws[0].texture='pending';});f.draw();
    f.pictures.arrive('pending');await Promise.resolve();await Promise.resolve();f.draw();
    f.change(frame=>{frame.draws[0].material.depth.write=!frame.draws[0].material.depth.write;});f.draw();
    const seen=f.calls.map(([name])=>name),metrics=f.renderer.metrics();f.renderer.dispose();
    return {seen,builds:metrics.frame_geometry_builds,materials:metrics.frame_material_builds};
  }
  const off=await run(null),on=await run(createPlayerProfiler({limit:32}));
  assert.deepEqual(on,off);assert.equal(off.builds,1,'new Core revision1 with same content keeps geometry');
});
