import test from 'node:test';import assert from 'node:assert/strict';
import {createLoadAllFirst} from './load-all-first.mjs';
import {createImageFiles} from './image-files.mjs';
import {createStartupScreen} from './startup-screen.mjs';
const file=text=>({arrayBuffer:async()=>text}),sounds=['s1','s2'].map(id=>({id,source:id+'.mp3'})),soundUrl=asset=>'/'+asset.source;
test('every picture and sound is fetched, side by side, and a sound is then read from here',async()=>{
 const asked=[],seen=[];const all=createLoadAllFirst({pictures:['a','b','c','d'],loadPicture:async id=>{asked.push(id);},sounds,soundUrl,tasks:1,
  fetchFile:async url=>{asked.push(url);return file(url);},onProgress:(done,total)=>seen.push(done+'/'+total)});
 assert.deepEqual(await all.ready,{files:6,failed:[],stalled:false});
 assert.deepEqual(asked,['a','/s1.mp3','b','c','/s2.mp3','d']);assert.equal(seen.at(-1),'6/6');
 assert.equal(await all.sound(sounds[0]),'/s1.mp3');assert.equal(asked.length,6);
});
test('a file is tried again, and one that never comes does not keep the player out',async()=>{
 let tries=0;const all=createLoadAllFirst({pictures:['a','bad'],loadPicture:async id=>{if(id==='bad'||tries++<2)throw Error('offline');}});
 assert.deepEqual(await all.ready,{files:2,failed:['bad'],stalled:false});assert.equal(tries,3);
});
test('a dead line ends the wait, counted from the last file that came',async()=>{
 let fire,set=0;const all=createLoadAllFirst({pictures:['a','b'],loadPicture:id=>id==='a'?Promise.resolve():new Promise(()=>{}),timer:f=>{fire=f;set++;return set;},clearTimer(){}});
 for(let i=0;i<20;i++)await Promise.resolve();assert.equal(set,2);fire();assert.deepEqual(await all.ready,{files:1,failed:[],stalled:true});
});
test('leaving the page ends it',async()=>{
 const left=new AbortController(),all=createLoadAllFirst({pictures:['a'],loadPicture:()=>new Promise(()=>{}),signal:left.signal});left.abort();assert.equal((await all.ready).files,0);
});
test('the picture files keep one asked for by name, share a download on its way, and say so when it fails',async()=>{
 const asked=[];const files=createImageFiles({ids:['a','b'],maxBytes:99,urlFor:async id=>'/'+id,createUrl:()=>'blob:',revokeUrl(){},fetchFile:async url=>{asked.push(url);if(url==='/b')throw Error('offline');return {size:1};}});
 await Promise.all([files.fetch('a'),files.open('a','/a')]);await files.fetch('a');assert.deepEqual(asked,['/a']);await assert.rejects(files.fetch('b'));
});
test('the startup screen gives such a load most of the bar and shows a percentage',()=>{
 const label={},root={dataset:{},querySelector:name=>name.endsWith('label')?label:null},screen=createStartupScreen({root,everything:true,schedule(){}});
 assert.match(label.textContent,/^\d%$/);screen.progress('files',50,100);const half=parseInt(label.textContent,10);assert.ok(half>38&&half<48,label.textContent);
 assert.equal(createStartupScreen({}).report().steps.some(step=>step.id==='files'),false);
});
