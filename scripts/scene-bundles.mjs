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

export function resolveScenes(input,manifest,files,header,options={}){
 record(input,'root',['version','bundles','scenes','start','loose','budget','packs']);
 check(input.packs===undefined||typeof input.packs==='boolean','packs must be a boolean');
 check(input.version===1,'expected version 1');
 const compare=(a,b)=>Buffer.compare(Buffer.from(a),Buffer.from(b));
 const assets=new Map(manifest.assets.map(a=>[a.id,a])),ids=[...assets.keys()].sort(compare);
 const bundles=Object.create(null),scenes=Object.create(null),groups=Object.create(null),data=[];
 const pictures=new Map(),kinds=new Map();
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
 for(const name of Object.keys(record(input.bundles,'bundles')).sort(compare)){
  const all=bundles[name]=expand(input.bundles[name],name);
  groups[name]=all.filter(id=>kinds.get(id)!=='data');
 }
 const loose=expand(input.loose===undefined?[]:input.loose,'loose');
 for(const id of loose)check(kinds.get(id)!=='audio','loose audio '+id+' needs a named bundle. Only textures can be streamable');
 const declared=record(input.scenes,'scenes');
 function scene(name){check(typeof name==='string'&&name.length&&Object.hasOwn(declared,name),'unknown scene '+name);}
 scene(input.start);
 for(const [name,s] of Object.entries(declared)){
  scene(name);record(s,name,['bundles','next']);
  const names=list(s.bundles,name+'.bundles'),next=list(s.next===undefined?[]:s.next,name+'.next');
  for(const key of names)check(Object.hasOwn(bundles,key),'unknown bundle '+key+' in '+name);
  next.forEach(scene);scenes[name]={bundles:names,next};
 }
 const start=scenes[input.start],members=s=>[...new Set(s.bundles.flatMap(key=>bundles[key]))];
 const first=new Set(members(start)),image=id=>kinds.get(id)==='texture2d';
 const image_start=[...first].filter(image);
 const image_order=[...new Set([...image_start,...start.next.flatMap(name=>members(scenes[name]).filter(image))])];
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
   try{d=inspectAuthoredImageDimensions(header(files[asset.source]));}catch(e){throw Error(id+': '+e.message);}
   check(d&&(!asset.encoding||asset.encoding.format===d.format),'missing or mismatched raster header for '+id);
   pictures.set(id,d);
  }
 }
 // Every size, or the player reads the head of a file before it asks for the file itself.
 const raw={version:1,groups,startup:start.bundles,streamable:loose.filter(image),dimensions:Object.fromEntries(pictures)};
 if(Object.hasOwn(input,'budget'))raw.budget=input.budget;
 const plan=validateImagePreloadPlan(raw,createAssetCatalog(manifest));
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
  if(entries>plan.budget.max_entries||decoded_bytes>plan.budget.max_bytes)row.warning='SCENE_OVER_BUDGET: '+name+' exceeds the picture budget';
 }
 const declaration={version:1,start:input.start,scenes,bundles,loose,data,deferred};
 const result={plan:JSON.stringify(plan),declaration,report,image_start,image_order};
 if(input.packs!==false)result.packs=scenePacks(declaration,assets,files,options.image_start??image_start);
 return result;
}

// Count physical files, including different data IDs the CLI serves from one source.
function scenePacks({scenes,start,bundles,loose,data,deferred},assets,files,pictures){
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
 for(const ids of Object.values(bundles))for(const path of new Set(ids.map(source))){
  if(bundled.has(path))single.add(path);
  bundled.add(path);
 }
 const names=new Set(['start']);
 for(const [name,ids] of Object.entries(bundles)){
  if(startup.has(name))continue;
  const paths=[...new Set(ids.map(source))].filter(path=>!first.has(path)&&!single.has(path));
  if(paths.length<2)continue;
  let stem=name.replace(/[^a-zA-Z0-9_-]+/g,'_');
  if(/^(con|prn|aux|nul|com\d|lpt\d|sounds(-\d+)?)$/i.test(stem))stem='_'+stem;
  let safe=stem;
  for(let i=2;names.has(safe.toLowerCase());i++)safe=stem+'-'+i;
  names.add(safe.toLowerCase());packs.push({name:safe,files:paths});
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
 const {input,manifest,files,options}=JSON.parse(fs.readFileSync('input.json','utf8'));
 const fd=fs.openSync('headers','r');
 const result=resolveScenes(input,manifest,files,({offset,length})=>{
  const prefix=Buffer.alloc(length);
  check(fs.readSync(fd,prefix,0,length,offset)===length,'short image header');
  return prefix;
 },options);
 fs.closeSync(fd);
 process.stdout.write(JSON.stringify(result));
}
