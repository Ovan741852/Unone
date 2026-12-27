import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createHash} from 'node:crypto';
import {spawnSync} from 'node:child_process';
import {prepareWebImageAssets,portablePath,webGeneration} from './prepare-web-image-assets.mjs';
import {resolveScenes} from './scene-bundles.mjs';
import {createAssetCatalog,validateImagePreloadPlan} from '../web/shared/asset-encoding.js';

const repo=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
test('scene exports share the publisher format, including sounds, streams and header dimensions',()=>{
 const read=name=>fs.readFileSync(path.join(repo,'examples/scenes',name));
 const manifest=JSON.parse(read('assets.json')),input=JSON.parse(read('player.scenes.json'));
 const files=Object.fromEntries(manifest.assets.map(a=>[a.source,{source:a.source,bytes:read(a.source).length}]));
 const resolve=()=>resolveScenes(input,manifest,files,f=>read(f.source));
 const canonical=fs.readFileSync(path.join(repo,'tests/fixtures/scene-image-assets.json'),'utf8');
 assert.equal(resolve().plan,canonical);
 const raw={version:1,groups:{coast:['audio://beep'],garage:['texture://garage'],routes:['texture://coast']},startup:['garage'],
  streamable:['texture://coast'],dimensions:Object.fromEntries(['garage','coast'].map(n=>['texture://'+n,{format:'png',width:640,height:360}]))};
 assert.equal(JSON.stringify(validateImagePreloadPlan(raw,createAssetCatalog(manifest))),canonical);
 input.bundles.garage=['texture://*','texture://garage','data://track/length'];
 input.budget={max_entries:1};
 const r=resolve();
 assert.deepEqual(r.image_order,['texture://coast','texture://garage']);
 assert.deepEqual(r.declaration.deferred,[]);
 assert.match(r.report.menu.warning,/SCENE_OVER_BUDGET/);
 assert.equal(r.report.menu.decoded_bytes,640*360*8);
 assert.equal(r.report.menu.bytes.data,1);
});
test('scene declarations name bad references and use the plan validator for limits',()=>{
 const base={version:1,bundles:{a:[]},scenes:{menu:{bundles:['a']}},start:'menu'};
 for(const [change,reason] of [
  [{typo:1},/typo/],[{start:'missing'},/missing/],[{version:2},/version/],[{packs:1},/packs/],
  [{scenes:{menu:{bundles:[],bad:true}}},/bad/],[{scenes:{menu:{bundles:[],next:['park']}}},/park/],
  [{scenes:{menu:{bundles:[],fetch:['other']}}},/other/],[{scenes:{menu:{bundles:[],fetch:'a'}}},/menu.fetch/],
  [{scenes:{menu:{bundles:['other']}}},/other/],[{loose:['gone']},/gone/],[{loose:['a*']},/a\*/],
  [{loose:['ab*c']},/ab\*c/],[{budget:{max_bytes:0}},/budget/],[{budget:{bad:true}},/unknown/],
  [{bundles:{a:[],...Object.fromEntries(Array.from({length:128},(_,i)=>[i,[]]))}},/groups exceeds128/],
 ])assert.throws(()=>resolveScenes({...base,...change},{assets:[]},{},()=>null),reason);
});
test('scene packs follow startup and bundle order, excluding loose, shared and single files',()=>{
 const manifest={assets:['menu','icon','unlisted','level'].map(id=>({kind:'texture2d',id,source:id+'.png'}))};
 for(const id of ['eager','first','a','b','shared','alias','loose','only','lazy'])manifest.assets.push({kind:'data',id,source:id,encoding:{on_demand:id==='lazy'}});
 for(const id of ['beep','ding','music'])manifest.assets.push({kind:'audio',id,source:id+'.wav'});
 const files=Object.fromEntries(manifest.assets.map(a=>[a.source,{bytes:1}]));
 files.alias.shared='shared';
 const input={version:1,start:'one',scenes:{one:{bundles:['z','intro']}},loose:['loose'],
  bundles:{z:['ding','menu','first'],intro:['icon','beep'],'../A':['level','b','music','shared','a','loose','icon'],other:['only','alias']}};
 const resolve=()=>resolveScenes(input,manifest,files,()=>png());
 const result=resolve();
 assert.deepEqual(result.packs,[
  {name:'start',files:['eager','first','scenes.json','menu.png','icon.png','ding.wav','beep.wav']},
  {name:'_A',bundle:'../A',files:['level.png','b','music.wav','a']},
 ]);
 assert.deepEqual(resolve().packs,result.packs);
 input.packs=false;
 const {packs,...without}=result;
 assert.deepEqual(resolve(),without);
});
test('the declaration suggests what a creator may change: twin scenes, the heaviest one, pictures without a scene',()=>{
 const size={ui:[512,512],sky:[4096,2048],map:[4096,4096],packed:[4096,4096],lost:[1024,1024],odd:[1,1]};
 const assets=Object.keys(size).map(id=>({kind:'texture2d',id,source:id}));
 const files=Object.fromEntries(assets.map(a=>[a.source,{id:a.id,bytes:1}]));
 const ktx2=(w,h)=>{const b=Buffer.from('ab4b5458203230bb0d0a1a0a00000000010000000000000000000000','hex');b.writeUInt32LE(w,20);b.writeUInt32LE(h,24);return b;};
 const header=f=>f.id==='odd'?Buffer.from('<svg/>'):f.id==='packed'?ktx2(...size.packed):png(...size[f.id]);
 const input={version:1,start:'home',bundles:{menu:['ui'],air:['sky'],land:['map','packed'],later:['ui']},
  scenes:{home:{bundles:['menu','air']},shop:{bundles:['air','menu'],next:['home']},road:{bundles:['menu','land']}}};
 const {advice}=resolveScenes(input,{assets},files,header);
 assert.deepEqual(advice.map(row=>row.kind),['same_contents','heaviest_scene','in_no_scene']);
 assert.deepEqual(advice[0].scenes,[['home','shop']]);assert.match(advice[0].text,/3 scenes hold 2 different sets.*home = shop/);
 assert.deepEqual([advice[1].scene,advice[1].memory_bytes,advice[1].pictures.map(p=>p.id)],['road',(512*512+4096*4096)*4+4096*4096,['map','packed','ui']]);
 assert.deepEqual(advice[2].pictures,['lost']); // a vector picture has no place in a bundle
 assert.match(advice[2].text,/1 picture belongs to no bundle \(lost, 4 MB\)/);
 const small=resolveScenes({...input,scenes:{home:{bundles:['menu']}},loose:['lost'],bundles:{menu:['ui']}},{assets:assets.filter(a=>['ui','lost'].includes(a.id))},files,header);
 assert.deepEqual(small.advice,[]);
});
test('fetch pools follow start and held packs, splitting physical files without making overlaps single',()=>{
 const assets=['boot','shared','level','alias','a','b','c','d','e'].map(id=>({kind:'data',id,source:id}));
 assets.push({kind:'texture2d',id:'car',source:'car.png'});
 const files=Object.fromEntries(assets.map(a=>[a.source,{bytes:2<<20}]));
 files.alias.shared='shared';
 const input={version:1,start:'home',bundles:{boot:['boot'],cars:['boot','alias','a','b','c','d','e','car'],track:['shared','level'],more:['c','d']},
  scenes:{home:{bundles:['boot'],fetch:['cars','more','cars']},race:{bundles:['track']}}};
 const resolve=()=>resolveScenes(input,{assets},files,()=>png());
 const r=resolve();
 assert.deepEqual(r.packs.map(p=>p.files),[['boot','scenes.json'],['shared','level'],['a','b'],['c','d'],['e','car.png']]);
 assert.deepEqual(r.packs[3].fetch,['cars','more']);
 assert.equal(new Set(r.packs.map(p=>p.name)).size,r.packs.length);
 assert.deepEqual(r.declaration.scenes.home.fetch,['cars','more']);
 assert.deepEqual(r.declaration.loose,input.bundles.cars);
 assert.deepEqual(JSON.parse(r.plan).streamable,['car']);
 assert.deepEqual(r.image_order,[]);
 assert.equal(r.report.home.bytes.data,2<<20);
 input.scenes.race.fetch=['track'];
 assert.deepEqual(resolve().packs[1].fetch,['cars','track']);
 input.packs=false;
 const off=resolve();
 assert.equal(off.packs,undefined);assert.deepEqual(off.declaration.loose.includes('car'),true);
 assert.deepEqual(JSON.parse(off.plan).streamable,['car']);
});
test('only four or more automatic sounds are packed, in manifest order, splitting after a MiB',()=>{
 const input={version:1,start:'one',scenes:{one:{bundles:[]}},bundles:{sounds:['group']}};
 const assets=['group','later','z','a','c','b','d'].map(id=>({kind:'audio',id,source:id,encoding:id==='later'?{decoder:'audio',format:'wav',mime:'audio/wav',on_demand:true}:null}));
 const files=Object.fromEntries(assets.map(a=>[a.source,{bytes:600000}]));
 const packs=n=>resolveScenes(input,{assets:assets.slice(0,n)},files,()=>null).packs.filter(p=>p.later);
 assert.deepEqual(packs(5),[]);
 assert.deepEqual(packs(6),[{name:'sounds-1',later:true,files:['z','a']},{name:'sounds-2',later:true,files:['c','b']}]);
 assert.deepEqual(packs(7),packs(6));
});
test('startup dimensions use the publisher header reader, and bundles keep their order',()=>{
 const headers={
  png:png(7,8),
  jpeg:Buffer.from('ffd8ffc0000b080008000701011100','hex'),
  webp:Buffer.from('524946461600000057454250565038580a00000000000000060000070000','hex'),
  ktx2:Buffer.from('ab4b5458203230bb0d0a1a0a00000000010000000700000008000000','hex'),
 };
 const assets=Object.keys(headers).map(id=>({kind:'texture2d',id,source:id}));
 const files=Object.fromEntries(assets.map(a=>[a.id,{id:a.id,bytes:headers[a.id].length}]));
 const input={version:1,bundles:{z:['webp','png'],a:['*']},scenes:{menu:{bundles:['z','a']}},start:'menu'};
 const result=resolveScenes(input,{assets},files,f=>headers[f.id]);
 assert.deepEqual(result.image_start,['webp','png','jpeg','ktx2']);
 const {dimensions}=JSON.parse(result.plan);
 for(const format of Object.keys(headers))assert.deepEqual(dimensions[format],{format,width:7,height:8});
 assert.throws(()=>resolveScenes(input,{assets},files,()=>Buffer.alloc(3)),/raster header for jpeg/);
});
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const encoding=fs.readFileSync(path.join(repo,'web/shared/asset-encoding.js'));
const dimensions=fs.readFileSync(path.join(repo,'web/shared/image-dimensions.mjs'));
const png=(width=2,height=3)=>{const b=Buffer.alloc(24);Buffer.from([137,80,78,71,13,10,26,10]).copy(b);b.writeUInt32BE(13,8);b.write('IHDR',12);b.writeUInt32BE(width,16);b.writeUInt32BE(height,20);return b;};
const write=(root,name,bytes)=>{const file=path.join(root,...name.split('/'));fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,bytes);};
function fixture(t,{html='<html><head><meta name="unone-image-preload-version" content="1"></head><body></body></html>',staleRoot=false}={}){
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'unone-image-plan-'));t.after(()=>fs.rmSync(root,{recursive:true,force:true}));
 const project=path.join(root,'project'),input=path.join(root,'input'),output=path.join(root,'output');fs.mkdirSync(project);fs.mkdirSync(input);
 const script='return {start=function(api) end,update=function(api,dt) end}\n';
 const config={name:'publisher fixture',entry_script:'scripts/main.luau',main_scene:'scenes/main.scene.json',asset_manifest:'assets/manifest.json'};
 const assets={version:1,assets:[{id:'image://fixture/a',kind:'texture2d',source:'assets/a.png',files:[],encoding:{decoder:'image',format:'png',mime:'image/png'}},{id:'image://fixture/b',kind:'texture2d',source:'assets/b.webp',files:[],encoding:{decoder:'image',format:'webp',mime:'image/webp'}}]};
 const plan={version:1,groups:{map:['image://fixture/a'],ui:['image://fixture/a','image://fixture/b']},startup:['map']};
 const logical=new Map([
  ['web/shared/asset-encoding.js',encoding],['web/shared/image-dimensions.mjs',dimensions],['web/player/main.js',Buffer.from('// authored wheel adapter stays intact\nfunction readImagePreloadPlan(){}\n')],
  ['runtime/runtime.wasm',Buffer.from([0,97,115,109,1,0,0,0])],['runtime/runtime.json',Buffer.from('{"variant":"production"}')],
  ['content/project.json',Buffer.from(JSON.stringify({config,script,scene:{version:1,entities:[]},job_sources:{}}))],
  ['content/assets.json',Buffer.from(JSON.stringify(assets))],['content/presentation.json',Buffer.from('{"renderer_mode":"official"}')],
  ['content/assets/a.png',png()],['content/assets/b.webp',Buffer.from('browser must inspect this format')],
  ['content/\uE000.bin',Buffer.from('bmp')],['content/\u{10000}.bin',Buffer.from('nonbmp')],
 ]);
 for(const [name,bytes]of [['project.unone.json',JSON.stringify(config)],['scripts/main.luau',script],['scenes/main.scene.json','{"version":1,"entities":[]}'],['assets/manifest.json',JSON.stringify(assets)],['assets/a.png',png()],['assets/b.webp',Buffer.from('browser must inspect this format')],['player.image-assets.json',JSON.stringify(plan)]])write(project,name,bytes);
 let release;
 const seal=()=>{
  release=staleRoot?'releases/'+'f'.repeat(64)+'/':webGeneration(html,[...logical].map(([name,bytes])=>({path:name,sha256:hash(bytes)})));
  fs.rmSync(input,{recursive:true,force:true});fs.mkdirSync(input);
  for(const [name,bytes]of logical){write(input,name,bytes);write(input,release+name,bytes);}
  write(input,'index.html',html.replace('<head>','<head><base href="'+release+'">'));
  reindex();
 };
 function reindex(){const files=[];const visit=(dir='')=>{for(const item of fs.readdirSync(path.join(input,dir),{withFileTypes:true})){const name=dir?dir+'/'+item.name:item.name;if(item.isDirectory())visit(name);else if(name!=='export.json'){const bytes=fs.readFileSync(path.join(input,name));files.push({path:name,bytes:bytes.length,sha256:hash(bytes)});}}};visit();files.sort((a,b)=>Buffer.compare(Buffer.from(a.path),Buffer.from(b.path)));write(input,'export.json',JSON.stringify({version:1,renderer_mode:'official',renderer:'three-webgl',release_root:release,module_dependencies_checked:5,total_bytes:files.reduce((n,f)=>n+f.bytes,0),files}));}
 seal();
 return{root,project,input,output,logical,assets,plan,seal,reindex,get release(){return release},args:()=>({project,inputExport:input,output})};
}
async function rejectsBeforeOutput(f,error){await assert.rejects(prepareWebImageAssets(f.args()),error);assert.equal(fs.existsSync(f.output),false);}
function relocatedSdk(f,{entry=encoding,leaf=dimensions,omitDependency=false,joined}={}){
 const sdk=path.join(f.root,'sdk'),script=fs.readFileSync(path.join(repo,'scripts/prepare-web-image-assets.mjs'));
 const files=new Map([['scripts/prepare-web-image-assets.mjs',script],['templates/web/shared/asset-encoding.js',entry],['templates/web/shared/image-dimensions.mjs',leaf]]);
 if(joined)files.set('templates/joined/shared/common-1.js',joined);
 for(const [name,bytes]of files)write(sdk,name,bytes);
 write(sdk,'sdk.json',JSON.stringify({version:1,templates:'templates',files:[...files].filter(([name])=>!omitDependency||!name.endsWith('/image-dimensions.mjs')).map(([name,bytes])=>({path:name,bytes:bytes.length,sha256:hash(bytes)}))}));
 return{sdk,invoke:(output=f.output)=>spawnSync(process.execPath,[path.join(sdk,'scripts/prepare-web-image-assets.mjs'),'--project',f.project,'--input-export',f.input,'--output',output],{encoding:'utf8',windowsHide:true})};
}

test('fresh publication preserves every source byte and uses the exact engine hash primitive',async t=>{
 const f=fixture(t),before=hash(fs.readFileSync(path.join(f.input,'export.json'))),report=await prepareWebImageAssets(f.args());
 assert.equal(hash(fs.readFileSync(path.join(f.input,'export.json'))),before);
 assert.notEqual(report.release_root,f.release);assert.equal(report.image_assets.input_generation_matches_content,true);
 const html=fs.readFileSync(path.join(f.output,'index.html'),'utf8'),unbased=html.replace('<head><base href="'+report.release_root+'">','<head>');
 assert.equal((html.match(/name="unone-image-assets"/g)||[]).length,1);assert.equal(fs.existsSync(path.join(f.output,report.release_root,'index.html')),false);
 const aliases=report.files.filter(file=>file.path!=='index.html'&&!file.path.startsWith('releases/'));
 // Independent expression of Rust's serde_json tuple, using bytewise Rust String ordering.
 const inventory=aliases.map(file=>[file.path,file.sha256]).sort((a,b)=>Buffer.compare(Buffer.from(a[0]),Buffer.from(b[0])));
 assert.equal(report.release_root,'releases/'+hash(Buffer.from(JSON.stringify([unbased,inventory])))+'/');
 for(const file of report.files){const bytes=fs.readFileSync(path.join(f.output,file.path));assert.equal(bytes.length,file.bytes);assert.equal(hash(bytes),file.sha256);}
 for(const [name,bytes]of f.logical){assert.deepEqual(fs.readFileSync(path.join(f.output,name)),bytes);assert.deepEqual(fs.readFileSync(path.join(f.output,report.release_root,name)),bytes);}
 assert.deepEqual(report.image_assets.startup_preflight,{required_entries:1,known_rgba_bytes_estimate:24,unknown_dimension_assets:[],scope:'authored dimensions (checked against each file header) or the 24-byte PNG IHDR; the official browser still validates decoding and admission before READY'});
 assert.deepEqual(JSON.parse(fs.readFileSync(path.join(f.output,'content/image-assets.json'))),{...f.plan,budget:{max_bytes:67108864,max_entries:128}});
 assert.deepEqual(report.image_assets.validator_dependencies,[{path:'web/shared/image-dimensions.mjs',bytes:dimensions.length,sha256:hash(dimensions)}]);
});
test('UTF-8 inventory ordering differs from UTF-16 and matches the explicit tuple',()=>{
 const a={path:'\uE000',sha256:'a'},b={path:'\u{10000}',sha256:'b'},html='<head>\n\u2028\\"</head>';
 assert.notEqual([a.path,b.path].sort()[0],a.path);
 assert.equal(webGeneration(html,[b,a]),'releases/'+hash(Buffer.from(JSON.stringify([html,[[a.path,'a'],[b.path,'b']]])))+'/');
});
test('validated old root mismatch is disclosed and resealed after host finalization',async t=>{
 const f=fixture(t,{staleRoot:true}),report=await prepareWebImageAssets(f.args());assert.equal(report.image_assets.input_generation_matches_content,false);assert.notEqual(report.release_root,f.release);
});
test('reapplying an owned sidecar is deterministic and creates no inner index',async t=>{
 const f=fixture(t),first=await prepareWebImageAssets(f.args()),second=await prepareWebImageAssets({project:f.project,inputExport:f.output,output:path.join(f.root,'second')});
 assert.equal(second.release_root,first.release_root);assert.equal(second.image_assets.input_generation_matches_content,true);assert.equal(second.files.filter(x=>x.path.endsWith('/index.html')).length,0);
});
test('stale script or asset project bytes fail before output',async t=>{
 for(const name of ['scripts/main.luau','assets/a.png']){const f=fixture(t);fs.appendFileSync(path.join(f.project,name),'changed');await rejectsBeforeOutput(f,/IMAGE_PRELOAD_PROJECT_STALE/);}
});
test('a production export ships bytecode and is checked against the source hashes the CLI recorded',async t=>{
 const bytecode=()=>{const f=fixture(t);const payload=JSON.parse(f.logical.get('content/project.json'));delete payload.script;
  payload.script_bytecode={source:'script.luaubc',format:'luau-bytecode-v6/o2/t0/unone-engine-0.2.0',byte_length:4};
  f.logical.set('content/project.json',Buffer.from(JSON.stringify(payload)));f.logical.set('content/script.luaubc',Buffer.from([1,2,3,4]));f.seal();return f;};
 const record=(f,sources)=>{const m=JSON.parse(fs.readFileSync(path.join(f.input,'export.json')));m.script_sources=sources;write(f.input,'export.json',JSON.stringify(m));};
 await rejectsBeforeOutput(bytecode(),/IMAGE_PRELOAD_PROJECT_STALE.*no source hash/);
 const stale=bytecode();record(stale,{entry_sha256:'0'.repeat(64)});await rejectsBeforeOutput(stale,/IMAGE_PRELOAD_PROJECT_STALE.*entry script/);
 const fresh=bytecode(),entry=hash(fs.readFileSync(path.join(fresh.project,'scripts/main.luau')));record(fresh,{entry_sha256:entry});
 const report=await prepareWebImageAssets(fresh.args());
 assert.equal(report.script_sources.entry_sha256,entry,'a republished export keeps the hashes');
});
test('the plan must still hold every group the export recorded for scripts',async t=>{
 const withGroups=names=>{const f=fixture(t);const payload=JSON.parse(f.logical.get('content/project.json'));payload.image_groups=names;f.logical.set('content/project.json',Buffer.from(JSON.stringify(payload)));f.seal();return f;};
 await rejectsBeforeOutput(withGroups(['map','town']),/IMAGE_PRELOAD_GROUPS_STALE.*town/);
 await rejectsBeforeOutput(withGroups('map'),/IMAGE_PRELOAD_EXPORT_INVALID.*image_groups/);
 assert.equal((await prepareWebImageAssets(withGroups(['map','ui']).args())).image_assets.startup_preflight.required_entries,1);
});
test('individual image declarations must match the Core export independently of group membership',async t=>{
 const make=declared=>{
  const f=fixture(t),id='image://fixture/b';
  write(f.project,'player.image-assets.json',JSON.stringify({...f.plan,streamable:[id]}));
  const payload=JSON.parse(f.logical.get('content/project.json'));payload.image_streams=declared;
  f.logical.set('content/project.json',Buffer.from(JSON.stringify(payload)));f.seal();return f;
 };
 for(const list of [[],['image://fixture/a'],['image://fixture/b','image://fixture/b']])
  await rejectsBeforeOutput(make(list),/IMAGE_PRELOAD_STREAMS_STALE/);
 const f=make(['image://fixture/b']);await prepareWebImageAssets(f.args());
 assert.deepEqual(JSON.parse(fs.readFileSync(path.join(f.output,'content/image-assets.json'))).streamable,['image://fixture/b']);
});

test('scene values must match while object key order and tool-only save fixtures do not matter',async t=>{
 const stale=fixture(t);write(stale.project,'scenes/main.scene.json','{"entities":[{"id":"changed"}],"version":1}');await rejectsBeforeOutput(stale,/PROJECT_STALE.*main scene/);
 const f=fixture(t);write(f.project,'scenes/main.scene.json','{"entities":[],"version":1}');
 const config=JSON.parse(fs.readFileSync(path.join(f.project,'project.unone.json')));config.ui_previews=[{name:'fixture',save_fixture:'tests/private-save.json'}];config.runtime_packages={};config.job_scripts={};config.types_script='types/main.luau';write(f.project,'project.unone.json',JSON.stringify(config));
 const payload=JSON.parse(f.logical.get('content/project.json'));payload.config.ui_previews=[{name:'fixture'}];f.logical.set('content/project.json',Buffer.from(JSON.stringify(payload)));f.seal();assert.equal((await prepareWebImageAssets(f.args())).image_assets.startup_preflight.required_entries,1);
});
test('hash tampering and self-consistently indexed alias drift both fail',async t=>{
 const tamper=fixture(t);fs.appendFileSync(path.join(tamper.input,'runtime/runtime.wasm'),'bad');await rejectsBeforeOutput(tamper,/HASH_MISMATCH/);
 const drift=fixture(t);fs.appendFileSync(path.join(drift.input,'web/player/main.js'),'drift');drift.reindex();await rejectsBeforeOutput(drift,/ALIAS_MISMATCH/);
});
test('unindexed files and missing indexed files fail closed',async t=>{
 const extra=fixture(t);write(extra.input,'extra.txt','unindexed');await rejectsBeforeOutput(extra,/UNINDEXED_FILE/);
 const missing=fixture(t);fs.unlinkSync(path.join(missing.input,'runtime/runtime.wasm'));await rejectsBeforeOutput(missing,/ENOENT/);
});
test('custom renderer and unsupported or mismatched host capability are rejected',async t=>{
 for(const alter of [f=>{const m=JSON.parse(fs.readFileSync(path.join(f.input,'export.json')));m.renderer_mode='custom';write(f.input,'export.json',JSON.stringify(m));},f=>{f.logical.set('web/shared/asset-encoding.js',Buffer.from('throw Error("input code must NEVER execute")'));f.seal();},f=>{f.logical.set('web/player/main.js',Buffer.from('// old host'));f.seal();}]){const f=fixture(t);alter(f);await rejectsBeforeOutput(f,/EXPORT_INVALID|HOST_UNSUPPORTED/);}
 const noMarker=fixture(t,{html:'<html><head></head><body></body></html>'});await rejectsBeforeOutput(noMarker,/HOST_UNSUPPORTED/);
});
test('plan is bounded before parsing and strict UTF-8 rejects replacement decoding',async t=>{
 for(const [bytes,error]of [[Buffer.alloc(1048577,32),/PLAN_LIMIT/],[Buffer.from([123,34,97,34,58,34,0xc3,0x28,34,125]),/encoded data|encoding/i],[JSON.stringify({version:1,groups:{a:['missing']},startup:['a']}),/PLAN_INVALID/]]){const f=fixture(t);write(f.project,'player.image-assets.json',bytes);await rejectsBeforeOutput(f,error);}
 const bom=fixture(t);write(bom.project,'player.image-assets.json',Buffer.concat([Buffer.from([239,187,191]),Buffer.from(JSON.stringify(bom.plan))]));assert.equal((await prepareWebImageAssets(bom.args())).image_assets.startup_preflight.required_entries,1);
});
test('required unique entry and known PNG byte budgets fail before writing',async t=>{
 for(const budget of [{max_bytes:23,max_entries:128},{max_bytes:1024,max_entries:1}]){const f=fixture(t);write(f.project,'player.image-assets.json',JSON.stringify({...f.plan,startup:['ui'],budget}));await rejectsBeforeOutput(f,/STARTUP_BUDGET/);}
 const f=fixture(t);write(f.project,'player.image-assets.json',JSON.stringify({...f.plan,startup:['ui']}));await rejectsBeforeOutput(f,/STARTUP_DIMENSIONS_UNSUPPORTED/);
});
test('unquoted sidecar metadata is recognized rather than duplicated',async t=>{
 const missing=fixture(t,{html:'<head><meta name=unone-image-preload-version content=1><meta name=unone-image-assets content=content/image-assets.json></head>'});await rejectsBeforeOutput(missing,/CONTENT_MISSING/);
 const duplicate=fixture(t,{html:'<head><meta name=unone-image-preload-version content=1><meta name=unone-image-assets content=content/image-assets.json><meta name="unone-image-assets" content="content/image-assets.json"></head>'});await rejectsBeforeOutput(duplicate,/META_CONFLICT/);
 const f=fixture(t,{html:'<head><meta name=unone-image-preload-version content=1><meta name=unone-image-assets content=content/image-assets.json></head>'});f.logical.set('content/image-assets.json',Buffer.from(JSON.stringify(f.plan)));f.seal();await prepareWebImageAssets(f.args());const html=fs.readFileSync(path.join(f.output,'index.html'),'utf8');assert.equal((html.match(/name="unone-image-assets"/g)||[]).length,1);assert.equal(html.includes('name=unone-image-assets'),false);
});
test('duplicate or conflicting plan metadata and unowned content are rejected',async t=>{
 for(const html of ['<head><meta name="unone-image-preload-version" content="1"><meta name="unone-image-assets" content="elsewhere"></head>','<head><meta name="unone-image-preload-version" content="1"><meta name="unone-image-assets" content="content/image-assets.json"><meta name="unone-image-assets" content="content/image-assets.json"></head>']){const f=fixture(t,{html});await rejectsBeforeOutput(f,/META_CONFLICT/);}
 const f=fixture(t);f.logical.set('content/image-assets.json',Buffer.from('{}'));f.seal();await rejectsBeforeOutput(f,/CONTENT_CONFLICT/);
});
test('portable paths, fresh output and non-reparse roots are enforced',async t=>{
 for(const bad of ['../a','/a','C:/a','a\\b','a//b','a/./b','con.txt','a.','a:stream','\ud800'])assert.throws(()=>portablePath(bad),/PATH_INVALID/);
 const f=fixture(t);fs.mkdirSync(f.output);await assert.rejects(prepareWebImageAssets(f.args()),/OUTPUT_NOT_FRESH/);assert.deepEqual(fs.readdirSync(f.output),[]);
 const linked=fixture(t),junction=path.join(linked.root,'linked');try{fs.symlinkSync(linked.input,junction,process.platform==='win32'?'junction':'dir');}catch(error){t.diagnostic('symlink/junction unavailable: '+error.code);return;}
 await assert.rejects(prepareWebImageAssets({...linked.args(),inputExport:junction}),/REPARSE_PATH/);
});
test('an SDK relocation imports only its indexed trusted template and tool',async t=>{
 const f=fixture(t),s=relocatedSdk(f),run=s.invoke();assert.equal(run.status,0,run.stderr);assert.equal(JSON.parse(fs.readFileSync(path.join(f.output,'export.json'))).image_assets.validator_origin,'sdk');
 write(s.sdk,'templates/web/shared/asset-encoding.js','throw Error("tampered trusted template")');const failed=s.invoke(path.join(f.root,'other'));assert.equal(failed.status,1);assert.match(failed.stderr,/HASH_MISMATCH/);
});
test('the joined validator host must match the SDK and never runs during publication',t=>{
 const f=fixture(t),joined=Buffer.from('throw Error("export code ran")'),s=relocatedSdk(f,{joined});
 f.logical.delete('web/shared/asset-encoding.js');f.logical.delete('web/shared/image-dimensions.mjs');
 f.logical.set('web/shared/common.js',joined);f.seal();
 const run=s.invoke();assert.equal(run.status,0,run.stderr);
 f.logical.set('web/shared/common.js',Buffer.from('changed'));f.seal();
 const stale=s.invoke(path.join(f.root,'stale'));assert.equal(stale.status,1);assert.match(stale.stderr,/HOST_UNSUPPORTED/);
});
test('an export must contain the exact trusted dependency and never executes stale export code',async t=>{
 for(const missing of [true,false]){
  const f=fixture(t);
  if(missing)f.logical.delete('web/shared/image-dimensions.mjs');
  else f.logical.set('web/shared/image-dimensions.mjs',Buffer.from('throw Error("input dependency must never execute")'));
  f.seal();await rejectsBeforeOutput(f,/HOST_UNSUPPORTED.*image-dimensions/);
 }
});
test('SDK dependency needs its own exact index record, existing file and captured byte hash',t=>{
 for(const kind of ['unlisted','missing','tampered']){
  const f=fixture(t),s=relocatedSdk(f,{omitDependency:kind==='unlisted'}),file=path.join(s.sdk,'templates/web/shared/image-dimensions.mjs');
  if(kind==='missing')fs.unlinkSync(file);if(kind==='tampered')fs.appendFileSync(file,'\n// changed after indexing');
  const result=s.invoke();assert.equal(result.status,1);
  assert.match(result.stderr,kind==='unlisted'?/SDK_FILE_UNLISTED/:kind==='missing'?/ENOENT/:/HASH_MISMATCH/);
  assert(!fs.existsSync(f.output));
 }
});
test('the fixed SDK closure rejects bare, escaping, dynamic and comment-separated imports',t=>{
 for(const extra of ["import 'node:fs';","import {x} from '../escape.mjs';","const pending=import('node:fs');","import/* hidden */ 'node:fs';","export {readFileSync} from 'node:fs';"]){
  const f=fixture(t),s=relocatedSdk(f,{entry:Buffer.concat([encoding,Buffer.from('\n'+extra)])}),result=s.invoke();
  assert.equal(result.status,1);assert.match(result.stderr,/VALIDATOR_IMPORTS_UNSUPPORTED/);assert(!fs.existsSync(f.output));
 }
});
test('the only permitted SDK dependency must itself remain import-free',t=>{
 for(const extra of ["import('node:fs');","export * from 'node:fs';","export/* hidden */ * from 'node:fs';","export // hidden\n{readFileSync} from 'node:fs';"]){
  const f=fixture(t),s=relocatedSdk(f,{leaf:Buffer.concat([dimensions,Buffer.from('\n'+extra)])}),result=s.invoke();
  assert.equal(result.status,1);assert.match(result.stderr,/VALIDATOR_IMPORTS_UNSUPPORTED/);assert(!fs.existsSync(f.output));
 }
});

test('authored raster dimensions are verified against sealed image bytes before publication',async t=>{
 const f=fixture(t);f.plan.dimensions={'image://fixture/a':{format:'png',width:2,height:3}};write(f.project,'player.image-assets.json',JSON.stringify(f.plan));
 const result=await prepareWebImageAssets(f.args());const content=JSON.parse(fs.readFileSync(path.join(f.output,'content/image-assets.json')));assert.deepEqual(content.dimensions,f.plan.dimensions);assert.equal(result.image_assets.startup_preflight.required_entries,1);
 const stale=fixture(t);stale.plan.dimensions={'image://fixture/a':{format:'png',width:4,height:3}};write(stale.project,'player.image-assets.json',JSON.stringify(stale.plan));await rejectsBeforeOutput(stale,/AUTHORED_DIMENSIONS_MISMATCH/);
});

const webp=(width,height)=>{const bits=(width-1)|((height-1)<<14),bytes=Buffer.alloc(26),view=new DataView(bytes.buffer);bytes.set([82,73,70,70]);view.setUint32(4,18,true);bytes.set([87,69,66,80,86,80,56,76],8);view.setUint32(16,5,true);bytes[20]=0x2f;view.setUint32(21,bits,true);return bytes;};
test('a WebP startup image is accepted when its authored dimensions match the file header',async t=>{
 const f=fixture(t),image=webp(3,2);f.logical.set('content/assets/b.webp',image);write(f.project,'assets/b.webp',image);
 write(f.project,'player.image-assets.json',JSON.stringify({...f.plan,startup:['ui'],dimensions:{'image://fixture/b':{format:'webp',width:3,height:2}}}));f.seal();
 const report=await prepareWebImageAssets(f.args());assert.equal(report.image_assets.startup_preflight.required_entries,2);assert.equal(report.image_assets.startup_preflight.known_rgba_bytes_estimate,24+24);assert.deepEqual(report.image_assets.startup_preflight.unknown_dimension_assets,[]);
 const g=fixture(t);g.logical.set('content/assets/b.webp',image);write(g.project,'assets/b.webp',image);
 write(g.project,'player.image-assets.json',JSON.stringify({...g.plan,startup:['ui'],dimensions:{'image://fixture/b':{format:'webp',width:4,height:2}}}));g.seal();await rejectsBeforeOutput(g,/AUTHORED_DIMENSIONS_MISMATCH/);
});
