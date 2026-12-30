// The whole renderer drawing ordered frames over a large (113,776-row) and a small asset manifest. Manifest row reads are
// counted with a Proxy, so repeated enumeration is measured exactly rather than by host timing.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openRenderer,createPictures} from './fixtures/webgl.mjs';
import {frameProfileCases} from './projected-frame-profile.js';
import {createAssetCatalog} from '../shared/asset-encoding.js';
import {createPlayerProfiler} from '../shared/raster-diagnostics.mjs';

const LARGE=113776,SIZE=[128,72];
const texture=(id,source=id+'.png')=>({id,kind:'texture2d',source,encoding:{decoder:'image',format:'png',mime:'image/png'}});
const manifest=(rows,extra=[])=>({version:1,assets:[...extra,...Array.from({length:rows},(_,i)=>texture('img/a'+i))]});
const base=()=>[texture('white'),texture('second')];
// Count element reads (enumeration) of the manifest's asset array.
function counted(m){const reads={n:0};const assets=new Proxy(m.assets,{get(t,k,r){if(typeof k==='string'&&/^\d+$/.test(k))reads.n++;return Reflect.get(t,k,r);}});return {manifest:{...m,assets},reads};}
async function open(options){
  const pictures=createPictures(),lab=await openRenderer({size:SIZE,frames:true,pictures,...options});
  const frame=structuredClone(frameProfileCases(...SIZE).find(({id})=>id==='alpha-always').frame);frame.draws[0].scissor={x:4,y:8,width:100,height:50};
  const f={...lab,pictures,frame,draw(next=f.frame){f.frame=next;try{return lab.renderer.draw({projected_world_visible:false,projected_frame:next}).status;}catch(error){return 'throw:'+error.message;}}};
  lab.calls.length=0;
  return f;
}
const changed=(frame,change)=>{const next=structuredClone(frame);change(next);return next;};
// Every kind of frame a player can meet, and everything the GPU was told for it.
async function journey(options){
  const f=await open(options),out=[f.draw(),f.draw(),f.draw()];                    // stable redraws
  out.push(f.draw(changed(f.frame,next=>{next.revision++;})));                      // new revision, same content
  out.push(f.draw(changed(f.frame,next=>{next.revision=1;})));                      // new Core revision 1
  f.pictures.hold('second');out.push(f.draw(changed(f.frame,next=>{next.draws[0].texture='second';}))); // pending
  const swap=f.frame;f.pictures.arrive('second');await Promise.resolve();await Promise.resolve();out.push(f.draw());
  out.push(f.draw(changed(swap,next=>{next.draws[0].texture='not-declared';})));    // missing spec
  f.renderer.clearTextures();f.pictures.fail('second',Error('TEXTURE_LOAD_FAILED: second'));out.push(f.draw(swap)); // load error
  f.renderer.clearTextures();f.pictures.fail('second',null);f.lose();f.restore();out.push(f.draw());                // context lifecycle
  const seen=f.calls.map(call=>JSON.stringify(call,(_,value)=>ArrayBuffer.isView(value)?[...value]:value)),metrics=f.renderer.metrics();
  f.renderer.dispose();
  return {out,seen,frame:Object.fromEntries(Object.entries(metrics).filter(([name])=>name.startsWith('frame_')))};
}

test('granted catalog: repeated draws and updates never re-enumerate a 113,776-row manifest',async()=>{
  const {manifest:m,reads}=counted(manifest(LARGE,base()));
  // adopt (as the official player does): a counting Proxy cannot be structured-cloned.
  const catalog=createAssetCatalog(m,{adopt:true});assert.ok(reads.n>=LARGE+2,'one enumeration at creation');
  const f=await open({getAssetManifest:()=>m,getAssetCatalog:()=>catalog}),opened=reads.n;
  for(let revision=2;revision<9;revision++)assert.equal(f.draw(changed(f.frame,next=>{next.revision=revision;next.draws[0].texture=revision%2?'white':'second';})),'completed');
  assert.equal(reads.n-opened,0,'zero manifest row reads across all draws');
  f.renderer.dispose();
});
test('legacy dynamic caller without a grant keeps the exact per-draw rebuild and sees in-place edits',async()=>{
  const {manifest:m,reads}=counted(manifest(50,base())),f=await open({getAssetManifest:()=>m});
  reads.n=0;f.draw();f.draw();assert.equal(reads.n,2*52,'legacy enumerates once per draw');
  m.assets[0].kind='audio';assert.equal(f.draw(),'throw:PROJECTED_FRAME_TEXTURE_MISSING: white','in-place mutation visible on the next legacy draw');
  f.renderer.dispose();
});
test('granted catalog tells the GPU exactly the same as legacy, and fails in the same places',async()=>{
  for(const rows of [0,50,LARGE]){
    const legacy=await journey({getAssetManifest:()=>manifest(rows,base())}),m=manifest(rows,base()),catalog=createAssetCatalog(m);
    const granted=await journey({getAssetManifest:()=>m,getAssetCatalog:()=>catalog});
    assert.deepEqual(granted,legacy,`rows=${rows}`);
    assert.deepEqual(legacy.out,['completed','completed','completed','completed','completed','skipped','completed',
      'throw:PROJECTED_FRAME_TEXTURE_MISSING: not-declared','throw:TEXTURE_LOAD_FAILED: second','completed']);
  }
});
test('replacement is explicit by generation; ungranted objects are rejected before any GPU resource change',async()=>{
  let current=createAssetCatalog(manifest(10,base()));
  const f=await open({getAssetManifest:()=>current.manifest,getAssetCatalog:()=>current});
  assert.equal(f.draw(),'completed');
  const replaced=createAssetCatalog({assets:[{id:'white',kind:'audio',source:'x.wav'}]});assert(replaced.generation>current.generation);
  current=replaced;assert.equal(f.draw(),'throw:PROJECTED_FRAME_TEXTURE_MISSING: white','replacement takes effect at the next draw');
  current={kind:'unone.asset-catalog',generation:999,manifest:{assets:[]},size:0,specs:new Map()};
  const made=()=>f.calls.filter(([name])=>/^(create|delete|texImage|texStorage|bufferData)/.test(name)).length,before=made();
  assert.match(f.draw(),/^throw:ASSET_CATALOG_REQUIRED/);
  assert.equal(made(),before,'rejected draws changed no frame resources');
  f.renderer.dispose();
});
test('profile records the index kind and size per draw',async()=>{
  const profiler=createPlayerProfiler({limit:16}),catalog=createAssetCatalog(manifest(5,base()));
  const f=await open({getAssetManifest:()=>catalog.manifest,getAssetCatalog:()=>catalog,profiler});
  const e=profiler.begin('draw');profiler.within(e,'renderer_draw',()=>f.draw());const {attrs}=profiler.end(e,'completed');
  assert.deepEqual([attrs.asset_index,attrs.asset_index_size,attrs.asset_catalog_generation],['catalog',7,catalog.generation]);
  f.renderer.dispose();
});
