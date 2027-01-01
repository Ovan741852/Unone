// What a game hears when its player leaves and returns (Game.onHide, Game.onShow): the real main.js on a page without a browser.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createAway} from './away.mjs';
import {openPlayer} from './fixtures/main-page.mjs';

const world=()=>({camera:{position:{x:0,y:0},view_height:10,zoom:1},ui:{kind:'screen',id:'screen',node:'world',children:[]}});
async function play(t,options={}){
 const page=await openPlayer({world,listens:true,...options});t.after(page.dispose);
 await page.opened();await page.time.frames(4);assert.equal(page.host.playback.canPlay,true);
 // What each tick told the game, without the ticks that told nothing.
 page.told=()=>page.inputs.flatMap(input=>'visibility'in input?[input.visibility]:[]);
 page.away=async(leave,back,frames)=>{leave();await page.settle();const ticks=page.ticks;await page.time.frames(frames);assert.equal(page.ticks,ticks,'the game stands still');back();await page.time.frames(6);};
 return page;
}
const WAYS={
 'a hidden tab':page=>[()=>page.show(false),()=>page.show(true)],
 'the host page\'s own pause':page=>[()=>page.window.emit('unone-host-pause'),()=>page.window.emit('unone-host-resume')],
 'a page kept for the way back':page=>[()=>page.window.emit('pagehide',{persisted:true}),()=>page.window.emit('pageshow',{persisted:true})],
};

for(const [name,way] of Object.entries(WAYS))test(`${name}: one tick says the player left, the first after the return says for how long`,async t=>{
 const page=await play(t),[leave,back]=way(page);
 assert.deepEqual(page.told(),[],'the first look is no return');
 for(const frames of [60,120]){
  const ticks=page.ticks,inputs=page.inputs.length;
  await page.away(leave,back,frames);
  const [hide,show,...rest]=page.told().slice(-2);
  assert.equal(hide,'hide');assert.deepEqual(rest,[]);
  assert.ok(Math.abs(show.show.away-frames/60)<.05,`${show.show.away} s`);
  assert.equal(page.inputs[inputs].visibility,'hide','at once');assert.deepEqual(page.inputs[inputs+1].visibility,show,'before any other tick');
  assert.ok(page.ticks-ticks>3&&page.ticks-ticks<=8,`${page.ticks-ticks} ticks: no time is made up`);
 }
 assert.equal(page.told().length,4);assert.deepEqual(page.errors,[]);
});

test('reasons that overlap are one absence, and a lost window focus is none',async t=>{
 const page=await play(t);
 page.window.emit('blur');await page.time.frames(3);assert.deepEqual(page.told(),[]);
 page.show(false);page.window.emit('unone-host-pause');await page.time.frames(10);
 page.show(true);await page.time.frames(10);assert.deepEqual(page.told(),['hide']);
 page.window.emit('unone-host-resume');await page.time.frames(5);
 assert.equal(page.told().length,2);assert.ok(Math.abs(page.told()[1].show.away-20/60)<.05);
});

test('a game without the functions is told nothing and gets no tick of its own for it',async t=>{
 const page=await play(t,{listens:false});
 for(const way of Object.values(WAYS)){
  const [leave,back]=way(page),ticks=page.ticks;leave();await page.time.frames(5);assert.equal(page.ticks,ticks);back();await page.time.frames(5);
 }
 assert.deepEqual(page.told(),[]);
});

test('a game that opens where nobody looks has not been left',async t=>{
 const page=await openPlayer({world,listens:true});t.after(page.dispose);
 page.show(false);for(let i=0;i<60;i++)await page.time.frames(1);
 page.show(true);await page.opened();await page.time.frames(6);
 assert.ok(page.ticks>0);assert.ok(page.inputs.every(input=>!('visibility'in input)));
});

test('a return before the tick under way ended tells of both with one word, and a page closed for good tells nothing',async t=>{
 const held=[];let hold=false;
 const page=await play(t,{answer:command=>{if(hold&&command.kind==='tick'){hold=false;return new Promise(resolve=>held.push(resolve)).then(()=>({world:{entities:{},...world(),frame:1000}}));}}});
 hold=true;await page.time.frames(3);assert.equal(held.length,1,'a tick is under way');
 page.show(false);await page.settle();page.show(true);await page.settle();
 held[0]();await page.settle();await page.time.frames(6);
 assert.equal(page.told().length,1);assert.equal(typeof page.told()[0].show.away,'number');
 page.leave();page.show(false);await page.settle();assert.equal(page.told().length,1);assert.deepEqual(page.errors,[]);
});

test('the save of the last tick is kept',async t=>{
 const kept=[];
 const page=await play(t,{storage:{getItem:()=>null,setItem:(_key,value)=>kept.push(value)},
  answer:(command,page)=>command.input?.visibility==='hide'?{world:{entities:{},...world(),frame:5000},save_payload:{left:true}}:undefined});
 const before=kept.length;page.show(false);await page.settle();
 assert.ok(kept.length>before,'written while hidden');assert.match(kept.at(-1),/left/);
});

test('a last tick that fails ends the game with its reason',async t=>{
 const page=await play(t,{answer:command=>{if(command.input?.visibility==='hide')throw Error('boom in onHide');}});
 page.show(false);await page.settle();
 assert.equal(page.body.dataset.playerError,'boom in onHide');
});

test('the longer of the two clocks counts, a glance without a tick does not end the absence, and a restart forgets it',()=>{
 let now=0,date=0,lasts=0;const away=createAway({listens:()=>true,lastTick:()=>{lasts++;},now:()=>now,date:()=>date});
 away.set(false);assert.equal(away.take(),null);
 away.set(true);assert.equal(away.leaving,true);assert.equal(away.take(),'hide');assert.equal(away.take(),null);
 now=1000;date=3_600_000;away.set(false);away.set(true);assert.equal(away.leaving,true);
 now=2000;date=3_601_000;away.set(false);assert.deepEqual(away.take(),{show:{away:3601}});assert.equal(away.take(),null);assert.equal(lasts,2);
 away.set(true);now=5000;date=0;away.set(false);assert.deepEqual(away.take(),{show:{away:3}},'a calendar set back');
 away.set(true);away.reset();away.set(false);assert.equal(away.take(),null);
});
