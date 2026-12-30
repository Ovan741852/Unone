import test from 'node:test';import assert from 'node:assert/strict';
import {createImageAhead} from './image-ahead.mjs';
import {createAssetCatalog} from './asset-encoding.js';
import {createImageAssetBroker,installPlayerAssetGroups} from './image-broker.js';
const settle=async()=>{for(let i=0;i<40;i++)await Promise.resolve();};
const ids=Array.from({length:20},(_,i)=>'p'+i);
function fixture(options={}){const asked=[];const ahead=createImageAhead({order:ids,reach:4,tasks:2,urlFor:async id=>id,load:async id=>{asked.push(id);if(options.fail?.has(id))throw Error('offline');return {id};},...options});return {ahead,asked};}
test('nothing is fetched before the game is ready, then only as far ahead as the player has come',async()=>{
 const {ahead,asked}=fixture();ahead.use('p0');ahead.use('p1');await settle();assert.deepEqual(asked,[]);
 ahead.start();await settle();assert.deepEqual(asked,['p2','p3','p4','p5']);
 ahead.use('p2');await settle();assert.deepEqual(asked.slice(4),['p6']);
 assert.deepEqual(ahead.uses(),['p0','p1','p2']);
});
test('a player who skips ahead is followed, and pictures passed over are left to the game',async()=>{
 const {ahead,asked}=fixture();ahead.start();await settle();asked.length=0;ahead.use('p12');await settle();
 assert.deepEqual(asked,['p13','p14','p15','p16']);
});
test('a failed picture stops nothing, tasks stay bounded and stop ends it',async()=>{
 let open=0,most=0;const waits=[];
 const {ahead}=fixture({fail:new Set(['p1']),load:()=>{open++;most=Math.max(most,open);return new Promise((_,reject)=>waits.push(()=>{open--;reject(Error('x'));}));}});
 ahead.start();for(let i=0;i<10;i++){await settle();waits.splice(0).forEach(done=>done());}
 assert.equal(most,2);ahead.stop();ahead.use('p19');await settle();assert.equal(waits.length,0);
});
test('the broker records what the game asks for and refuses to fetch what is no plain picture',async()=>{
 const asset=(id,format)=>({id,kind:'texture2d',source:id+'.'+format});
 const catalog=createAssetCatalog({assets:[asset('a','webp'),asset('b','png'),asset('gpu','ktx2')]}),asked=[],page={};
 const broker=createImageAssetBroker(catalog,{resolveAssetUrl:a=>'/'+a.source,loadImage:async()=>({naturalWidth:2,naturalHeight:2}),
  createAhead:urlFor=>createImageAhead({order:['gone','gpu','b'],urlFor,load:async url=>{asked.push(url);}})});
 installPlayerAssetGroups(page,()=>broker);await broker.acquire('a').promise;broker.startAhead();await settle();
 assert.deepEqual(asked,['/b.png']);assert.deepEqual(page.unonePlayerAssets.snapshot({includeTimings:true}).uses,['a']);
 assert.equal('uses'in page.unonePlayerAssets.snapshot(),false);broker.dispose();
});
test('pictures an order does not name are still recorded, for the next order',()=>{
 const {ahead}=fixture({order:undefined});ahead.start();ahead.use('new');ahead.use('new');assert.deepEqual(ahead.uses(),['new']);
});
test('a page host that hands an image its address late still gets it decoded; a broken picture still fails',async()=>{
 const native=globalThis.Image,catalog=createAssetCatalog({assets:['late','broken'].map(id=>({id,kind:'texture2d',source:id+'.webp'}))});
 globalThis.Image=class{naturalWidth=2;naturalHeight=2;
  set src(url){this.url=url;setTimeout(()=>{this.ready=!url.includes('broken');this.onload?.();},5);}
  async decode(){if(!this.ready)throw Error('EncodingError');}};
 try{const broker=createImageAssetBroker(catalog,{resolveAssetUrl:a=>'/'+a.source});
  const late=broker.acquire('late');await late.promise;assert.equal(late.state,'ready');
  await assert.rejects(broker.acquire('broken').promise,/EncodingError/);broker.dispose();
 }finally{globalThis.Image=native;}
});
