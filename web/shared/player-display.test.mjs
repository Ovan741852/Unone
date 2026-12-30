import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {openStage} from '../player/fixtures/stage.mjs';
const display={width:720,height:1280,aspect:'keep'};
const open=running=>openStage({width:800,height:1000,devicePixelRatio:1.5,display,running});
test('display refits both layers before a startup backend snapshot exists',async()=>{
 const f=await open(false);assert.equal(f.canvas.style.width,'562px');Object.assign(f.window,{innerWidth:440,innerHeight:782});await f.stage.settle();assert.equal(f.canvas.style.width,'439px');assert.equal(f.layer.style.height,'780px');assert.equal(f.requests.length,0);
});
test('a resize missed by an in-flight project load is reconciled before presentation',async()=>{
 const f=await open(false);assert.deepEqual(f.project.viewport_size,[843,1498]);Object.assign(f.window,{innerWidth:440,innerHeight:782});await f.stage.settle();f.session.running=true;await f.stage.settle();assert.equal(f.requests.length,1);assert.equal(f.requests[0].width,658);assert.equal(f.requests[0].height,1170);assert.equal(f.accepted.length,1);await f.stage.settle();assert.equal(f.requests.length,1);
});
test('viewport requests remain deduplicated and stop after disposal',async()=>{
 const f=await open(true);f.window.innerWidth=500;for(let i=0;i<101;i++)await f.stage.settle();assert.equal(f.requests.length,1);f.stopped.abort();f.window.innerWidth=300;await f.stage.settle();assert.equal(f.requests.length,1);
});
test('the one resize listener is registered before startup and reused by restart',async()=>{
 const source=await readFile(new URL('../player/main.js',import.meta.url),'utf8'),listener="window.addEventListener('resize',()=>stage.changed());";
 assert.equal(source.split(listener).length,2);assert(source.indexOf(listener)<source.indexOf('\nstart().catch('));
 // start() and restart() load through the one function that settles the stage.
 assert.equal(source.split("kind:'load'").length,2);assert.match(source,/async function load\(project,data\)\{[^}]*\}[^}]*\}\);\s*await stage\.settle\(\);/);assert.equal(source.split('await load(project,').length,3);
});
