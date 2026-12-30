// Run by the CLI with the same header reader and validator as the Web publisher.
import {createAssetCatalog,validateImagePreloadPlan,inspectAuthoredImageDimensions} from '../web/shared/asset-encoding.js';
import fs from 'node:fs';

function check(ok,why){if(!ok)throw Error('player.scenes.json: '+why);}
function record(value,label,keys){
 check(value&&typeof value==='object'&&!Array.isArray(value),label+' must be an object');
 if(keys)for(const key of Object.keys(value))check(keys.includes(key),'unknown field '+label+'.'+key);
 return value;
}
function list(value,label){
 check(Array.isArray(value)&&value.every(id=>typeof id==='string'&&id.length),label+' must be an array of names');
 return [...new Set(value)];
}

/** Things about the scenes that a creator may want to change. The declaration alone says them; nothing here is wrong.
 *  A play can tell more: scripts/play-report.mjs. `size` = bytes a picture takes once it is drawn. */
export function sceneAdvice({scenes,bundles,loose=[]},pictures,size){
 const mb=n=>(n/1048576).toFixed(0)+' MB',sum=ids=>ids.reduce((n,id)=>n+size(id),0),some=(list,n)=>list.slice(0,n).join(', ')+(list.length>n?' and '+(list.length-n)+' more':'');
 const advice=[],held=s=>[...new Set(s.bundles.flatMap(name=>bundles[name]))].filter(id=>pictures.has(id));
 const heavy=Object.entries(scenes).map(([name,s])=>({name,ids:held(s)})).map(row=>({...row,bytes:sum(row.ids)})).sort((a,b)=>b.bytes-a.bytes)[0];
 if(heavy?.bytes>=HEAVY){
  const top=heavy.ids.map(id=>({id,memory_bytes:size(id)})).sort((a,b)=>b.memory_bytes-a.memory_bytes).slice(0,3);
  advice.push({kind:'heaviest_scene',scene:heavy.name,memory_bytes:heavy.bytes,pictures:top,
   text:heavy.name+' is the heaviest scene, '+mb(heavy.bytes)+' of pictures. Its largest: '+top.map(row=>row.id+' '+mb(row.memory_bytes)).join(', ')+'. A smaller picture or KTX2 saves the most here.'});
 }
 const placed=new Set([...loose,...Object.values(bundles).flat()]),homeless=[...pictures.keys()].filter(id=>!placed.has(id)).sort((a,b)=>size(b)-size(a));
 if(homeless.length)advice.push({kind:'in_no_scene',pictures:homeless,memory_bytes:sum(homeless),
  text:homeless.length+(homeless.length>1?' pictures belong':' picture belongs')+' to no bundle ('+some(homeless,3)+', '+mb(sum(homeless))+'). No scene waits for '+(homeless.length>1?'them or lets go of them. Put each into the bundle of the scene that shows it.':'it or lets go of it. Put it into the bundle of the scene that shows it.')});
 return advice;
}
// A phone's browser gives a page a few hundred MB for everything. Below this a scene's pictures are not what fills it.
const HEAVY=64<<20;

const byBytes=(a,b)=>Buffer.compare(Buffer.from(a),Buffer.from(b));

// The assets a declaration may name, and the kind of each one it did name.
function namedAssets(manifest){
 const assets=new Map(manifest.assets.map(a=>[a.id,a])),ids=[...assets.keys()].sort(byBytes),kinds=new Map();
 function expand(entries,label){
  const result=new Set();
  for(const entry of list(entries,label)){
   const prefix=entry.endsWith('*')?entry.slice(0,-1):null;
   check(!entry.includes('*')||(prefix!==null&&!prefix.includes('*')),'invalid pattern '+entry);
   const matches=prefix===null?[entry]:ids.filter(id=>id.startsWith(prefix));
   check(matches.length,'no matches for '+entry);
   for(const id of matches){
    const asset=assets.get(id);
    check(asset&&['texture2d','audio','data'].includes(asset.kind),'unknown or unsupported asset '+id);
    kinds.set(id,asset.kind);result.add(id);
   }
  }
  return [...result];
 }
 return {assets,kinds,expand};
}

function readScenes(input,bundles){
 const scenes=Object.create(null);
 const declared=record(input.scenes,'scenes'),held=new Set(),hints=new Set();
 function scene(name){check(typeof name==='string'&&name.length&&Object.hasOwn(declared,name),'unknown scene '+name);}
 scene(input.start);
 for(const [name,s] of Object.entries(declared)){
  scene(name);record(s,name,['bundles','next','fetch']);
  const names=list(s.bundles,name+'.bundles'),next=list(s.next===undefined?[]:s.next,name+'.next');
  const fetch=list(s.fetch===undefined?[]:s.fetch,name+'.fetch');
  for(const key of [...names,...fetch])check(Object.hasOwn(bundles,key),'unknown bundle '+key+' in '+name);
  names.forEach(key=>held.add(key));fetch.forEach(key=>hints.add(key));
  next.forEach(scene);scenes[name]={bundles:names,next,...(fetch.length?{fetch}:{})};
 }
 return {scenes,held,hints};
}

// What the named assets need before the game runs: the size of every picture, and the data that can wait.
function readNamed({assets,kinds},first,picture){
 const data=[],pictures=new Map();
 const deferred=[];
 for(const [id,kind] of kinds){
  const asset=assets.get(id);
  if(kind==='data')data.push(id);
  if(kind==='data'&&!first.has(id)){
   check((asset.encoding?.decoder??'bytes')==='bytes',id+' needs the bytes decoder for on_demand. Put it in a start bundle to keep its loader');
   deferred.push(id);
  }
  if(kind==='texture2d'){
   let d;
   try{d=picture(asset);}catch(e){throw Error(id+': '+e.message);}
   check(d&&(!asset.encoding||asset.encoding.format===d.format),'missing or mismatched raster header for '+id);
   pictures.set(id,d);
  }
 }
 return {data,deferred,pictures};
}

// What each scene costs: file bytes by kind, and its pictures decoded.
function weighScenes(scenes,members,{assets,kinds},{files,pictures,budget}){
 const report=Object.create(null);
 for(const [name,s] of Object.entries(scenes)){
  const bytes={texture2d:0,audio:0,data:0};
  let decoded_bytes=0,entries=0;
  for(const id of members(s)){
   bytes[kinds.get(id)]+=files[assets.get(id).source].bytes;
   const d=pictures.get(id);
   if(d){entries++;decoded_bytes+=d.width*d.height*4;}
  }
  const row=report[name]={bytes,decoded_bytes,entries};
  if(entries>budget.max_entries||decoded_bytes>budget.max_bytes)row.warning='SCENE_OVER_BUDGET: '+name+' exceeds the picture budget';
 }
 return report;
}

export function resolveScenes(input,manifest,files,header){
 record(input,'root',['version','bundles','scenes','start','loose','budget','packs']);
 check(input.packs===undefined||typeof input.packs==='boolean','packs must be a boolean');
 check(input.version===1,'expected version 1');
 const named=namedAssets(manifest),{assets,kinds,expand}=named;
 const bundles=Object.create(null),groups=Object.create(null);
 const picture=asset=>inspectAuthoredImageDimensions(header(files[asset.source]));
 for(const name of Object.keys(record(input.bundles,'bundles')).sort(byBytes)){
  const all=bundles[name]=expand(input.bundles[name],name);
  groups[name]=all.filter(id=>kinds.get(id)!=='data');
 }
 const loose=expand(input.loose===undefined?[]:input.loose,'loose');
 for(const id of loose)check(kinds.get(id)!=='audio','loose audio '+id+' needs a named bundle. Only textures can be streamable');
 const {scenes,held,hints}=readScenes(input,bundles);
 const start=scenes[input.start],members=s=>[...new Set(s.bundles.flatMap(key=>bundles[key]))];
 const first=new Set(members(start)),image=id=>kinds.get(id)==='texture2d';
 // Old copies of scenes.luau already understand loose. Keep the author's singles separate for packing.
 const selectable=new Set(loose);
 for(const [name,ids] of Object.entries(bundles))if(hints.has(name)||!held.has(name)){
  for(const id of ids)if(kinds.get(id)!=='audio')selectable.add(id);
 }
 const image_start=[...first].filter(image);
 const image_order=[...new Set([...image_start,...start.next.flatMap(name=>members(scenes[name]).filter(image))])];
 const {data,deferred,pictures}=readNamed(named,first,picture);
 // Every size, or the player reads the head of a file before it asks for the file itself.
 const raw={version:1,groups,startup:start.bundles,streamable:[...selectable].filter(image),dimensions:Object.fromEntries(pictures)};
 if(Object.hasOwn(input,'budget'))raw.budget=input.budget;
 const plan=validateImagePreloadPlan(raw,createAssetCatalog(manifest));
 const every=new Map(pictures);
 // KTX2 stays packed on the graphics card: one byte for a pixel in place of four.
 const weight=id=>{const d=every.get(id);return d?d.width*d.height*(d.format==='ktx2'?1:4):0;};
 // Vector pictures and others without a raster header cannot be in a bundle, so there is nothing to say about them.
 for(const a of assets.values())if(a.kind==='texture2d'&&!every.has(a.id)){let d=null;try{d=picture(a);}catch{}if(d)every.set(a.id,d);}
 const report=weighScenes(scenes,members,named,{files,pictures,budget:plan.budget});
 const declaration={version:1,start:input.start,scenes,bundles,loose:[...selectable],data,deferred};
 const result={plan:JSON.stringify(plan),declaration,report,advice:sceneAdvice(declaration,every,weight),image_start,image_order};
 if(input.packs!==false)result.packs=scenePacks(declaration,assets,files,image_start,loose,held,hints);
 return result;
}

// Count physical files, including different data IDs the CLI serves from one source.
function scenePacks({scenes,start,bundles,data,deferred},assets,files,pictures,loose,held,hints){
 const source=id=>{const a=assets.get(id);return a.kind==='data'?files[a.source].shared??a.source:a.source;};
 const startup=new Set(scenes[start].bundles),managed=new Set(data),lazy=new Set(deferred);
 const first=new Set(),single=new Set(loose.map(source)),bundled=new Set(),packs=[];
 for(const a of assets.values())if(a.kind==='data'&&!(managed.has(a.id)?lazy.has(a.id):a.encoding?.on_demand))first.add(source(a.id));
 first.add('scenes.json');
 for(const id of pictures){
  check(assets.get(id)?.kind==='texture2d','IMAGE_START_UNKNOWN: '+id);
  first.add(source(id));
 }
 for(const name of startup)for(const id of bundles[name])if(assets.get(id).kind==='audio')first.add(source(id));
 // Production bytecode is prepended by the exporter before it drops singletons.
 packs.push({name:'start',files:[...first]});
 const entries=Object.entries(bundles).map(([name,ids])=>[name,[...new Set(ids.map(source))]]);
 for(const [name,paths] of entries)if(held.has(name))for(const path of paths){
  if(bundled.has(path))single.add(path);
  bundled.add(path);
 }
 const names=new Set(['start']),assigned=new Map(),suffix=new Map();
 function add(name,paths,background){
  if(!paths.length)return;
  let stem=name.replace(/[^a-zA-Z0-9_-]+/g,'_');
  if(/^(con|prn|aux|nul|com\d|lpt\d|sounds(-\d+)?)$/i.test(stem))stem='_'+stem;
  let safe=stem;
  let i=suffix.get(stem)??2;
  while(names.has(safe.toLowerCase()))safe=stem+'-'+i++;
  suffix.set(stem,i);
  names.add(safe.toLowerCase());
  const pack={name:safe,files:paths,bundle:name};
  if(background)pack.background=true;
  packs.push(pack);
  for(const path of paths)assigned.set(path,pack);
 }
 function split(name,paths,background){
  let bytes=0,part=[];
  for(const path of paths){
   part.push(path);bytes+=files[path].bytes;
   if(bytes>=4<<20){add(name,part,background);bytes=0;part=[];}
  }
  add(name,part,background);
 }
 // A pool never makes an ordinary bundle's otherwise private file shared.
 for(const [name,paths] of entries)if(!startup.has(name)&&held.has(name)){
  const own=paths.filter(path=>!first.has(path)&&!single.has(path));
  if(hints.has(name))split(name,own,false);
  else if(own.length>1)add(name,own,false);
 }
 for(const [name,paths] of entries)if(hints.has(name)){
  for(const path of paths)bundled.add(path);
  split(name,paths.filter(path=>!first.has(path)&&!assigned.has(path)),true);
 }
 // A save may be the only place a bundle is named. Keep the usual on-demand packs
 // for these, after declared scenes and downloads have claimed their files.
 const dynamic=entries.filter(([name])=>!held.has(name)&&!hints.has(name));
 for(const [,paths] of dynamic)for(const path of paths){
  if(bundled.has(path))single.add(path);
  bundled.add(path);
 }
 for(const [name,paths] of dynamic){
  const own=paths.filter(path=>!first.has(path)&&!single.has(path)&&!assigned.has(path));
  if(own.length>1)split(name,own,false);
 }
 // An overlapping pool can start the owning pack too, without a second copy.
 for(const [name,paths] of entries)if(hints.has(name)){
  for(const pack of new Set(paths.map(path=>assigned.get(path))))if(pack)(pack.fetch??=[]).push(name);
 }
 const sounds=new Set();
 for(const a of assets.values())if(a.kind==='audio'&&!a.encoding?.on_demand&&!bundled.has(a.source)&&!first.has(a.source))sounds.add(a.source);
 if(sounds.size>=4){
  let bytes=0,part=[],n=0,left=sounds.size;
  for(const path of sounds){
   part.push(path);bytes+=files[path].bytes;left--;
   if(!left||bytes>1024*1024){
    if(part.length>1)packs.push({name:'sounds-'+(++n),files:part,later:true});
    bytes=0;part=[];
   }
  }
 }
 return packs;
}

export function compile(){
 const {input,manifest,files}=JSON.parse(fs.readFileSync('input.json','utf8'));
 const fd=fs.openSync('headers','r');
 const result=resolveScenes(input,manifest,files,({offset,length})=>{
  const prefix=Buffer.alloc(length);
  check(fs.readSync(fd,prefix,0,length,offset)===length,'short image header');
  return prefix;
 });
 fs.closeSync(fd);
 process.stdout.write(JSON.stringify(result));
}
