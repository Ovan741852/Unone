// How the whole renderer takes a game's own frame: when it is decoded, refused, drawn, and reported as on the canvas.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {openRenderer,createPictures} from './fixtures/webgl.mjs';
import {frameProfileCases} from './projected-frame-profile.js';

const SIZE=[128,72],assets=['white','pending'].map(id=>({id,kind:'texture2d',source:id+'.png'}));
const empty=(revision=1)=>({profile:'rgb8_encoded_rebuild_v1',initial:{rgb8:[17,24,39],depth:1},draws:[],revision});
const textured=()=>frameProfileCases(...SIZE).find(({id})=>id==='alpha-always').frame;
async function open(options={}){
  const readers={},pictures=createPictures(),lab=await openRenderer({size:SIZE,frames:true,pictures,assets,profiler:{renderer:null,provide(name,read){readers[name]=read;}},...options});
  lab.calls.length=0;
  return {...lab,pictures,readers,draw:(frame,world={projected_world_visible:false})=>lab.renderer.draw({...world,...(frame?{projected_frame:frame}:{})}),
    report:()=>lab.renderer.metrics().raster.projected};
}

test('an ordered frame is drawn once and only the completed frame revision is published',async()=>{
  const f=await open();assert.equal(f.renderer.startupPresentation.sample().state,'needs_draw');
  assert.equal(f.draw({...textured(),revision:7}).status,'completed');
  assert.equal(f.calls.filter(([name])=>name==='drawElements').length,1);
  assert.equal(f.report().frame_revision,7);assert.equal(f.report().completed_game_draw.frame_revision,7);
  f.renderer.dispose();
});
test('undeclared frames, missing frames and a visible world are refused before the GPU is asked',async()=>{
  const bare=await openRenderer({size:SIZE,checked:true});bare.calls.length=0;
  assert.throws(()=>bare.renderer.draw({projected_world_visible:false,projected_frame:empty()}),/FRAME_NOT_DECLARED/);assert.deepEqual(bare.calls,[]);
  bare.renderer.dispose();
  const f=await open();
  assert.throws(()=>f.draw(null),/FRAME_REQUIRED/);assert.throws(()=>f.draw(empty(),{projected_world_visible:true}),/WORLD_DEPTH_UNSUPPORTED/);
  assert.deepEqual(f.calls,[]);f.renderer.dispose();
});
test('a frame the context was lost in is not a completed one',async()=>{
  const f=await open();
  f.watch('drawArrays',()=>f.lose({told:false})); // the frame's own first pass: an empty world has none
  assert.equal(f.draw(empty()).reason,'frame_pass_incomplete');
  assert.equal(f.renderer.startupPresentation.metrics(),null);
  f.renderer.dispose();
});
test('a new frame whose picture is on its way takes back the proof of the last one',async()=>{
  const f=await open(),{startupPresentation:proof}=f.renderer,frame={...textured(),revision:1};
  f.draw(frame);assert.equal(proof.sample().state,'presented');
  const next=structuredClone(frame);next.draws[0].texture='pending';f.pictures.hold('pending');
  assert.equal(f.draw(next).reason,'frame_resources_pending');
  assert.equal(proof.sample().state,'needs_draw');assert.equal(proof.metrics(),null);
  f.pictures.arrive('pending');await Promise.resolve();await Promise.resolve();
  f.draw(next);assert.equal(proof.sample().state,'presented');assert.equal(proof.metrics().game_draw_sequence,2);
  f.renderer.dispose();
});
test('a GPU error of the world\'s own draw is named before the frame is drawn',async()=>{
  const f=await open();let clears=0;
  f.watch('clear',()=>{clears++;f.raise(0x0500);});
  assert.throws(()=>f.draw(empty()),/stage=official\.ordinary-render gl_error=0x0500/);
  assert.equal(clears,1,'the frame was not begun');assert.equal(f.renderer.startupPresentation.metrics(),null);
  f.watch('clear',null);f.renderer.dispose();
});
test('one decoder is kept for every draw, and clearTextures() releases what it holds',async()=>{
  const f=await open(),frame=textured(),decoded=()=>f.readers.frame_decoder();
  f.draw(frame);f.draw(frame);assert.equal(decoded().geometry_decodes,1);assert.equal(decoded().geometry_reuses,1);
  f.renderer.clearTextures();assert.equal(f.report().frame_revision,null);
  f.draw(frame);assert.equal(decoded().geometry_decodes,2);
  f.renderer.dispose();
});
