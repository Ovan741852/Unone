import test from 'node:test';
import assert from 'node:assert/strict';
import {openPlayer} from './fixtures/main-page.mjs';
import {DRAW_COMPLETED,DRAW_SKIPPED} from '../shared/player-completion.mjs';

const button=(id,action,x=40,y=40)=>({kind:'button',id,action,text:id,rect:{x,y,width:20,height:10}});
const picture=(id,name)=>({kind:'image',id,asset:`texture://${name}`,rect:{x:0,y:0,width:10,height:10}});
const field=(extra={})=>({kind:'text_input',id:'name',rect:{x:30,y:70,width:40,height:10},text:'',max_length:8,...extra});
const screen=(...children)=>({kind:'screen',id:'screen',node:'world',children});
const camera=(x=0)=>({position:{x,y:0},view_height:10,zoom:1});
const file=name=>({id:`texture://${name}`,kind:'texture2d',source:`${name}.png`,encoding:{decoder:'image',format:'png',mime:'image/png'}});
const decoded=()=>({naturalWidth:8,naturalHeight:8,width:8,height:8});
const never=()=>new Promise(()=>{});
/** A running game whose next world is `page.world`. */
async function play(t,world,options={}){
 const state={world};
 const page=await openPlayer({world:()=>state.world,...options});t.after(page.dispose);page.state=state;
 await page.opened();await page.time.frames(4);assert.equal(page.host.playback.canPlay,true);
 return page;
}
const tapped=async(page,x=50,y=45)=>{const from=page.actions.length;page.click(x,y);await page.time.frames(3);return [...new Set(page.actions.slice(from))];};

test('a focused text field that closes, is disabled or appears focused lets the game go on',async t=>{
 const page=await play(t,{camera:camera(),ui:screen(button('a','one'))});
 for(const children of [[field({focused:true})],[button('b','two')],[field({focused:true})],[field({focused:true,enabled:false})],[field({focused:true,text:'x'})],[]]){
  page.state.world={camera:camera(),ui:screen(...children)};const before=page.ticks;await page.time.frames(4);
  assert.equal(page.body.dataset.playerError,undefined);assert.ok(page.ticks>before+2);
 }
 assert.equal(page.host.textInputs.report().fields,0);assert.deepEqual(page.errors,[]);
});

test('a first screen with a focused text field opens',async t=>{
 const page=await openPlayer({world:()=>({camera:camera(),ui:screen(field({focused:true}))})});t.after(page.dispose);
 await page.opened();await page.time.frames(4);
 assert.equal(page.host.playback.canPlay,true);assert.equal(page.host.textInputs.report().focused,'name');
});

test('scrolling asks the clock for a frame instead of drawing at once, in play and while paused',async t=>{
 const list={kind:'scroll_view',id:'list',rect:{x:20,y:20,width:40,height:40},scroll:{axis:'vertical',enabled:true},children:[{...button('far','far_row'),rect:{x:0,y:50,width:20,height:10}}]};
 const page=await play(t,{camera:camera(),ui:screen(list)}),drawn=()=>page.renderers[0].frames.length,wheel=()=>page.canvas.emit('wheel',{clientX:300,clientY:300,deltaX:0,deltaY:50,deltaMode:0});
 for(const paused of [false,true]){
  if(paused){page.window.emit('unone-host-pause');await page.time.frames(5);}
  const before=drawn();wheel();assert.equal(drawn(),before,'no draw outside the display');
  await page.time.frames(1);assert.equal(drawn(),before+1);
  assert.equal(page.host.uiInput.hitTest(30,25)?.nodeId,paused?'far':'list','the row comes into view with the second step');
 }
});

test('while a picture loads or has failed, buttons and pointer belong to the screen that was painted',async t=>{
 const load={late:never,broken:async()=>{throw Error('404');}};
 for(const name of ['late','broken']){
  const page=await play(t,{camera:camera(),ui:screen(button('buy','buy_old'))},{assets:[file(name)],picture:url=>load[/(\w+)\.png/.exec(url)[1]]()});
  assert.deepEqual(await tapped(page),['buy_old']);
  page.state.world={camera:camera(7),ui:screen(picture('art',name),button('close','close_new'))};await page.time.frames(6);
  assert.deepEqual(await tapped(page),['close_new'],name);
  assert.equal(page.host.uiInput.view.world.camera.position.x,7,name);
  page.dispose();
 }
});

test('a world picture that is missing blocks no button either; a frame that was not painted does',async t=>{
 let answer=DRAW_COMPLETED;
 const page=await play(t,{camera:camera(),ui:screen(button('old','old'))},{draw:()=>answer});
 for(const reason of ['raster_unavailable','raster_validation','frame_resources_pending','frame_pass_incomplete']){
  answer=DRAW_SKIPPED[reason];page.state.world={camera:camera(3),ui:screen(button('new','new'))};await page.time.frames(3);
  assert.deepEqual(await tapped(page),['old'],reason);assert.equal(page.host.uiInput.view.world.camera.position.x,0,reason);
 }
 answer=DRAW_SKIPPED.world_assets_pending;await page.time.frames(3);
 assert.deepEqual(await tapped(page),['new']);assert.equal(page.host.uiInput.view.world.camera.position.x,3);
});

test('a fast display draws a publication once, and again only for what can change it',async t=>{
 const draws=async(options,change)=>{
  const page=await play(t,{camera:camera(),ui:screen()},options);await page.time.frames(4,1000/120);change?.(page);
  const before=page.renderers[0].frames.length,ticks=page.ticks;await page.time.frames(120,1000/120);
  assert.ok(Math.abs(page.ticks-ticks-60)<=1,`${page.ticks-ticks} ticks`);return page.renderers[0].frames.length-before;
 };
 const once=await draws({});assert.ok(Math.abs(once-60)<=1,`${once} draws of 60 publications`);
 const always=async(...args)=>{const count=await draws(...args);assert.ok(count>=119,`${count} draws of 120 frames`);};
 await always({presentation:{interpolation:true}});
 await always({},page=>{page.renderers[0].animated=true;});
 let answer=DRAW_COMPLETED;await always({draw:()=>answer},()=>{answer=DRAW_SKIPPED.world_assets_pending;});
 // A canvas of another size is drawn at once, whatever the simulation does.
 const page=await play(t,{camera:camera(),ui:screen()});await page.time.frames(1,2);const before=page.renderers[0].frames.length;
 await page.time.frames(3,2);assert.equal(page.renderers[0].frames.length,before);
 page.window.emit('resize');await page.time.frames(2,2);assert.equal(page.renderers[0].frames.length,before+1);
});

test('while the UI pass keeps its old picture, its old buttons stay',async t=>{
 const label=(id,text,y)=>({kind:'text',id,text,rect:{x:0,y,width:20,height:4},style:{font_size:2}});
 const page=await play(t,{camera:camera(),ui:screen(label('l','one',0),button('old','old'))},{uiUploadBudgetMs:0});
 page.state.world={camera:camera(3),ui:screen(...Array.from({length:12},(_,i)=>label('n'+i,'new '+i,i*5)),button('new','new',60,60))};
 let held=0;
 for(let i=0;i<30;i++){
  await page.time.frames(1);
  if(page.host.uiInput.hitTest(65,65))break;
  held++;assert.equal(page.host.uiInput.hitTest(50,45)?.nodeId,'old');assert.equal(page.host.uiInput.view.world.camera.position.x,0);
 }
 assert.ok(held>5,`held ${held}`);assert.equal(page.host.uiInput.hitTest(65,65).nodeId,'new');assert.equal(page.host.uiInput.view.world.camera.position.x,3);
 assert.ok(page.host.completion.snapshot().skip_counts.ui_held>5);
});

test('coming back from the background: a failed picture opens the game at once, a late one within a second',async t=>{
 const load={late:never,broken:async()=>{throw Error('404');}};
 for(const [name,limit]of [['broken',50],['late',1100]]){
  const page=await play(t,{camera:camera(),ui:screen()},{assets:[file(name)],picture:url=>load[/(\w+)\.png/.exec(url)[1]]()});
  page.state.world={camera:camera(),ui:screen(picture('art',name))};await page.time.frames(4);
  page.show(false);await page.time.frames(5);assert.equal(page.host.playback.canPlay,false);
  page.show(true);const began=page.time.now,ticks=page.ticks;
  while(!page.host.playback.canPlay&&page.time.now-began<5000)await page.time.frames(1);
  const waited=page.time.now-began;assert.ok(waited<=limit,`${name}: ${waited} ms`);if(name==='late')assert.ok(waited>=900,`${name}: ${waited} ms`);
  await page.time.frames(6);assert.ok(page.ticks>=ticks+4);page.dispose();
 }
});

test('coming back with a world picture missing asks the renderer whether it can still come',async t=>{
 let answer=DRAW_COMPLETED,missing={loading:[],failed:[]};
 const page=await play(t,{camera:camera(),ui:screen()},{draw:()=>answer,renderer:()=>({images:()=>missing})});
 answer=DRAW_SKIPPED.world_assets_pending;
 for(const [images,limit]of [[{loading:[],failed:[{id:'a',error:'404'}]},50],[{loading:['b'],failed:[{id:'a',error:'404'}]},1100],[{loading:[],failed:[]},1100]]){
  missing=images;page.show(false);await page.time.frames(3);page.show(true);const began=page.time.now;
  while(!page.host.playback.canPlay&&page.time.now-began<5000)await page.time.frames(1);
  const waited=page.time.now-began;assert.ok(waited<=limit&&(limit<100||waited>=900),`${JSON.stringify(images)}: ${waited} ms`);
 }
 // Nothing was painted: the game stays closed however long that takes.
 answer=DRAW_SKIPPED.frame_resources_pending;page.show(false);await page.time.frames(3);page.show(true);await page.time.frames(200);
 assert.equal(page.host.playback.canPlay,false);
});

test('a game that opened without a picture that never came takes presses',async t=>{
 const page=await openPlayer({world:()=>({camera:camera(),ui:screen(button('go','go'))}),draw:()=>DRAW_SKIPPED.world_assets_pending});t.after(page.dispose);
 await page.opened();assert.match(page.errors.join(),/PLAYER_STARTUP_INCOMPLETE/);await page.time.frames(4);
 assert.deepEqual(await tapped(page),['go']);
});
