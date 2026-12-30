import test from 'node:test';import assert from 'node:assert/strict';
import {createImageFiles} from './image-files.mjs';
import {createAssetCatalog} from './asset-encoding.js';
import {createImageAssetBroker} from './image-broker.js';
const settle=async()=>{for(let i=0;i<60;i++)await Promise.resolve();};
const ids=Array.from({length:8},(_,i)=>'p'+i);
function fixture(options={}){const asked=[],revoked=[];const files=createImageFiles({order:ids.slice(0,6),ids,maxBytes:1000,urlFor:async id=>'/'+id,tasks:2,createUrl:b=>'blob:'+b.id,revokeUrl:u=>revoked.push(u),
 fetchFile:async(url,{priority})=>{asked.push(url.slice(1)+(priority==='high'?'!':''));if(options.fail?.has(url.slice(1)))throw Error('offline');return {id:url.slice(1),size:10};},...options});return {files,asked,revoked};}
test('a picture asked for twice is downloaded once, and nothing else before the game is ready',async()=>{
 const {files,asked}=fixture();files.use('p0');assert.equal(await files.open('p0','/p0'),'blob:p0');assert.equal(await files.open('p0','/p0'),'blob:p0');await settle();
 assert.deepEqual(asked,['p0!']);assert.deepEqual(files.report(),{kept:1,bytes:10,max_bytes:1000,coming:0,failed:0});
});
test('the rest is fetched in the order of play from where the player is, then what was passed over',async()=>{
 const {files,asked}=fixture();files.use('p2');files.start();await settle();assert.deepEqual(asked,['p3','p4','p5','p6','p7','p0','p1','p2']);
});
test('while the game starts only the pictures of its first screens are fetched, then the rest',async()=>{
 const {files,asked}=fixture({order:['p4','p1','p6'],direct:['p1']});files.startEarly();await settle();assert.deepEqual(asked,['p4','p6']);
 files.start();await settle();assert.deepEqual(asked,['p4','p6','p0','p2','p3','p5','p7','p1']);
});
test('a file of a picture the page downloaded for the start is fetched last',async()=>{
 const {files,asked}=fixture({direct:['p0','p3']});files.use('p0');assert.equal(await files.open('p0','/p0'),'/p0');files.start();await settle();
 assert.deepEqual(asked,['p1','p2','p4','p5','p6','p7','p3','p0']);
});
test('what the game asks for goes alone, and shares a download already on its way',async()=>{
 const waits=new Map(),asked=[];const {files}=fixture({fetchFile:url=>{asked.push(url);return new Promise(done=>waits.set(url,()=>done({id:url,size:10})));}});
 files.start();await settle();assert.deepEqual(asked,['/p0','/p1']);
 const mine=files.open('p5','/p5'),same=files.open('p1','/p1');await settle();assert.deepEqual(asked,['/p0','/p1','/p5']);
 waits.get('/p0')();await settle();assert.equal(asked.length,3,'nothing new beside the game');
 waits.get('/p1')();waits.get('/p5')();await mine;assert.equal(await same,'blob:/p1');await settle();assert.deepEqual(asked.slice(3),['/p2','/p3']);
});
test('a page that is left stops waiting at once, and its file is still kept',async()=>{
 let arrive;const {files}=fixture({fetchFile:url=>new Promise(done=>{arrive=()=>done({id:url.slice(1),size:10});})}),left=new AbortController();
 const waiting=files.open('p3','/p3',left.signal);await settle();left.abort();assert.equal(await waiting,'/p3');arrive();await settle();assert.equal(await files.open('p3','/p3'),'blob:p3');
});
test('the room is a limit: ahead work stops at it, and the game pushes out what it used longest ago',async()=>{
 const {files,asked,revoked}=fixture({maxBytes:30,tasks:1});files.start();await settle();assert.deepEqual(asked,['p0','p1','p2']);
 await files.open('p0','/p0');await files.open('p7','/p7');await settle();assert.deepEqual(revoked,['blob:p1']);assert.equal(files.report().bytes,30);assert.equal(asked.length,4);
});
test('a file that cannot be fetched, or that the page already asked for as an image, is loaded by its own address',async()=>{
 const {files,asked}=fixture({fail:new Set(['p1']),direct:['p0']});assert.equal(await files.open('p0','/p0'),'/p0');assert.equal(await files.open('p1','/p1'),'/p1');
 assert.deepEqual(asked,['p1!']);files.start();await settle();assert.equal(asked.filter(a=>a==='p0').length,1,'kept for the next time');assert.equal(asked.filter(a=>a==='p1').length,1);
 files.stop();assert.equal(files.report().kept,0);
});
test('the broker decodes a picture it let go of from the kept file',async()=>{
 const catalog=createAssetCatalog({assets:['a','b'].map(id=>({id,kind:'texture2d',source:id+'.webp'}))}),loaded=[],asked=[];
 const broker=createImageAssetBroker(catalog,{unusedMaxEntries:0,resolveAssetUrl:a=>'/'+a.source,loadImage:async url=>{loaded.push(url);return {naturalWidth:2,naturalHeight:2};},
  createAhead:urlFor=>createImageFiles({ids:['a','b'],maxBytes:99,urlFor,createUrl:b=>'blob:'+b.id,revokeUrl(){},fetchFile:async url=>{asked.push(url);return {id:url,size:1};}})});
 for(let i=0;i<2;i++){const lease=broker.acquire('a');await lease.promise;lease.release();}
 assert.deepEqual(loaded,['blob:/a.webp','blob:/a.webp']);assert.deepEqual(asked,['/a.webp']);assert.equal(broker.report().files.kept,1);broker.dispose();
});
