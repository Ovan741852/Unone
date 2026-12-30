// Another canvas takes over from one whose context stays lost: what the game drew on the first must work on the second.
import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.module.js';
import {openPlayer} from './fixtures/main-page.mjs';
import {createSpriteResourcePool} from '../renderer/sprite-resources.js';
import {createSpritePresentation} from '../renderer/sprite-presentation.js';
import {createTextureCachePolicy} from '../renderer/texture-cache-policy.js';
import {DRAW_COMPLETED,DRAW_SKIPPED} from '../shared/player-completion.mjs';

const camera={position:{x:0,y:0},view_height:10,zoom:1};
const screen=(...children)=>({kind:'screen',id:'screen',node:'world',children});
const file=name=>({id:`texture://${name}`,kind:'texture2d',source:`${name}.png`,encoding:{decoder:'image',format:'png',mime:'image/png'}});

/** The renderer's real sprite resource pool and sprite presentation, over calls that need no GPU. */
function sprites(state){
 const gpu={capabilities:{maxTextureSize:2048},initTexture(){},compile(){},getContext:()=>({isContextLost:()=>state.lost}),properties:{get:()=>({currentProgram:{getUniforms(){},diagnostics:null}})}};
 const root=new THREE.Group(),geometry=new THREE.PlaneGeometry(1,1),records=new Map();let presentation;
 const pool=createSpriteResourcePool({THREE,renderer:gpu,textureCache:createTextureCachePolicy(new Map()),getCatalog:state.options.getAssetCatalog,getImages:state.options.getImageAssets,onReset:()=>presentation?.reset()});
 presentation=createSpritePresentation({THREE,root,geometry,records,resources:pool,recordFor(entity){
  let record=records.get(entity.id);if(!record){const material=new THREE.MeshBasicMaterial();records.set(entity.id,record={material,mesh:new THREE.Mesh(geometry,material)});}return record;}});
 state.shown=world=>{if(!presentation.draw(world))return DRAW_SKIPPED.world_assets_pending;presentation.submitted();return DRAW_COMPLETED;};
 state.pool=pool;
 return {spriteResources:pool.public,images:()=>pool.images()};
}
async function play(t,options){
 const page=await openPlayer(options);t.after(page.dispose);await page.opened();await page.time.frames(6);assert.equal(page.host.playback.canPlay,true);return page;
}
/** Loses the context of the canvas in use for good; the renderer that plays on, or null after 25 s without one. */
async function replace(page){
 page.renderers.at(-1).lose(true);await page.time.frames(3);assert.equal(page.host.playback.canPlay,false);
 for(let i=0;i<60*25&&!page.host.playback.canPlay;i++)await page.time.frames(1);
 return page.host.playback.canPlay?page.renderers.at(-1):null;
}

test('a game with managed sprite resources goes on on another canvas, twice',async t=>{
 // Core sends the plan once, and drops what it hears from a renderer older than the newest one it knows.
 const plan={revision:1,resources:[{id:'1',asset:'texture://hero'}]};let revision=1;
 const page=await play(t,{plan,assets:[file('hero')],renderer:sprites,draw:(frame,state)=>state.shown(frame.world),
  world:()=>({camera,ui:screen(),entities:{hero:{id:'hero',transform:{x:0,y:0},sprite:{asset:'texture://hero',sheet:{columns:1,rows:1},frame:0},sprite_appearance:{resource:'1',revision}}}})});
 const heard=()=>page.inputs.splice(0).flatMap(input=>input.presentation_resources?.appearances??[]).at(-1);
 let last=heard();assert.equal(last.state,'submitted');assert.equal(last.revision,1);
 // One loss that the first canvas survives: its renderer counts another epoch.
 page.renderers[0].pool.contextLost();page.renderers[0].pool.contextRestored();await page.time.frames(6);
 for(let turn=1;turn<=2;turn++){
  const next=await replace(page);assert.ok(next&&next===page.renderers[turn],`replacement ${turn}`);assert.equal(next.canvas.dataset.unoneSurface,'active');
  revision++;await page.time.frames(6);
  const now=heard();assert.equal(now.state,'submitted');assert.equal(now.revision,revision);assert.ok(now.epoch>last.epoch,`epoch ${now.epoch} after ${last.epoch}`);last=now;
 }
 assert.deepEqual(page.errors,[]);
});

test('UI that follows an entity, the cursor picture and input rows use the size of the canvas in use',async t=>{
 const name={kind:'component',id:'name',follow:{entity:'hero'},children:[{kind:'button',id:'hero',action:'hero',text:'',rect:{x:49,y:49,width:2,height:2}}]};
 const cursor={kind:'image',asset:'texture://arrow',width:8,height:8,hotspot_x:0,hotspot_y:0,filter:'nearest'};
 const page=await play(t,{presentation:{physical_input:'ordered_physical_v1'},assets:[file('arrow')],
  world:()=>({camera,ui:screen(name),ui_cursor:cursor,entities:{hero:{id:'hero',transform:{x:2,y:0}}}})});
 const middle=()=>{for(let x=0;x<100;x+=.5)if(page.host.ui.hits.hitTest(x,50))return x+1;return null;},layer=page.layer.children.find(child=>child.drawn);
 const check=async label=>{
  page.window.emit('resize');await page.time.frames(4);
  const {innerWidth:width,innerHeight:height}=page.window;page.canvas.emit('pointermove',{pointerId:1,pointerType:'mouse',clientX:width/2,clientY:height/2,buttons:0});await page.time.frames(4);
  assert.ok(Math.abs(middle()-(50+2/(10*width/height)*100))<1,`${label}: follow at ${middle()}`);
  assert.deepEqual([layer.width,layer.height],[width,height],`${label}: cursor`);
  const row=page.inputs.flatMap(input=>input.physical?.events??[]).filter(event=>event.kind==='viewport').at(-1).viewport;
  assert.deepEqual([row.width,row.height],[width,height],`${label}: input rows`);
 };
 await check('first canvas');
 assert.ok(await replace(page));await check('replaced');
 Object.assign(page.window,{innerWidth:500,innerHeight:1000});await check('replaced and turned');
 assert.deepEqual(page.errors,[]);
});

test('a picture that failed does not keep the game from another canvas',async t=>{
 let ui=screen();
 const page=await play(t,{assets:[file('broken')],picture:async()=>{throw Error('404');},world:()=>({camera,ui})});
 ui=screen({kind:'image',id:'art',asset:'texture://broken',rect:{x:0,y:0,width:10,height:10}});await page.time.frames(4);
 const next=await replace(page);assert.ok(next&&next===page.renderers[1]);
});

/** A renderer without WebGL: the UI on a 2D canvas over a world of a third of its pixels (../renderer/software-surface.js). */
const paper=(page,answer=DRAW_COMPLETED)=>{const uiCanvas=page.document.createElement('canvas'),written=[],context=uiCanvas.getContext();uiCanvas.getContext=()=>({...context,fillText:text=>written.push(text)});
 return {ui:null,uiCanvas,written,draw:()=>answer};};
const button={kind:'button',id:'play',action:'play',text:'Play',rect:{x:40,y:40,width:20,height:20}};

test('a game whose WebGL never comes back goes on without it, with its UI',async t=>{
 let sheet;const page=await play(t,{world:()=>({camera,ui:screen(button)}),renderer:(state,page)=>page.renderers.length?(sheet=paper(page)):{}});
 const next=await replace(page);assert.ok(next&&next===page.renderers[1]);await page.time.frames(4);
 assert.ok(sheet.written.includes('Play'));page.click(50,50);await page.time.frames(4);assert.ok(page.actions.includes('play'));assert.deepEqual(page.errors,[]);
});

test('a surface that was only tried leaves the UI with the renderer that comes back',async t=>{
 const page=await play(t,{world:()=>({camera,ui:screen(button)}),renderer:(state,page)=>page.renderers.length?paper(page,DRAW_SKIPPED.raster_unavailable):{}});
 page.renderers[0].lose(true);await page.time.frames(60*8);assert.equal(page.renderers.length,2,'another one was tried');assert.equal(page.host.playback.canPlay,false);
 page.renderers[0].lose(false);await page.time.frames(60);assert.equal(page.host.playback.canPlay,true);
 assert.equal(page.host.ui.tree.report().backend,'three.js');
});

test('a window that changes size in the frame of a tick shows the newer of the two states',async t=>{
 const page=await openPlayer({world:()=>({time_seconds:0})});t.after(page.dispose);
 await page.opened();await page.time.frames(3);
 Object.assign(page.window,{innerWidth:800,innerHeight:600});page.window.emit('resize');
 const before=page.commands.length;await page.time.frames(1);
 assert.deepEqual(page.commands.slice(before).map(({kind})=>kind),['tick','viewport'],'both are asked for in one frame');
 assert.equal(page.renderers[0].frames.at(-1).world.frame,page.commands.length,'the answer to the last command is what is drawn');
});
