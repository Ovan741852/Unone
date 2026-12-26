import { restoreEntityPoses } from './entity-poses.mjs';
import { restoreParticles } from './particle-rows.mjs';
import {retainImageResource} from './retained-image-generation.mjs';
import {createSavePublication,attachSavePublication} from './save-publication.mjs';
import {applyUiTreeDelta,decodeUiTreePublication,UI_TREE_MAX_ENCODED_BYTES} from './ui-tree-publication.mjs';
import {createWorldFieldPublication,WORLD_FIELD_MAX_ENCODED_BYTES} from './world-field-publication.mjs';
import {TABLE_FIELDS,advanceTable,isDifference,keepTable} from './world-tables.mjs';
// Session selection belongs to the host load boundary; deterministic callers
// continue passing their explicit seeds directly to loadProject.
const MAX_SESSION_SEED = (1n << 64n) - 1n;
export function playerSeed(search, random = globalThis.crypto) {
  const requested = new URLSearchParams(search).get('seed');
  if (requested !== null) {
    if (!/^(0|[1-9][0-9]{0,19})$/.test(requested) || BigInt(requested) > MAX_SESSION_SEED) {
      throw new Error(`PLAYER_SEED_INVALID: ?seed= must be a decimal integer in 0..${MAX_SESSION_SEED}`);
    }
    return {seed: requested, source: 'url'};
  }
  const words = random.getRandomValues(new Uint32Array(2));
  return {seed: ((BigInt(words[0]) << 32n) | BigInt(words[1])).toString(), source: 'random'};
}
// Sprite resources accept only declared textures. Hosts derive this catalog
// from the asset manifest they already load instead of shipping a copy.
export function textureCatalog(manifest) {
  return (manifest?.assets ?? []).filter(({kind}) => kind === 'texture2d').map(({id, kind}) => ({id, kind}));
}
// One config contract: never pick individual ProjectConfig declarations here.
export async function assembleProject(config, readText, readJson) {
  const job_sources=Object.fromEntries(await Promise.all(Object.entries(config.job_scripts??{}).map(async([id,path])=>[id,await readText(path)])));
  const asset_catalog=config.asset_manifest?textureCatalog(await readJson(config.asset_manifest)):[];
  return {...(Object.keys(job_sources).length?{job_sources}:{}),...(asset_catalog.length?{asset_catalog}:{}),config,script:await readText(config.entry_script??'scripts/main.luau'),scene:config.main_scene?await readJson(config.main_scene):null};
}
const observationDecoder=new TextDecoder(),projectEncoder=new TextEncoder();
export const SCRIPT_BYTECODE_DATA_ID='unone:script-bytecode';
export const SCRIPT_MODULE_BYTECODE_DATA_ID='unone:script-module-bytecode';
// Files a host stages at startup: eager data assets and a
// production export's precompiled entry script and modules, as content-relative sources.
export function payloadDataSources(payload){
  return [...(payload?.data_assets??[]).filter(asset=>asset.on_demand!==true).map(({id,source})=>({id,source})),
    ...(payload?.script_bytecode?[{id:SCRIPT_BYTECODE_DATA_ID,source:payload.script_bytecode.source}]:[]),
    ...(payload?.script_module_bytecode?[{id:SCRIPT_MODULE_BYTECODE_DATA_ID,source:payload.script_module_bytecode.source}]:[])];
}
export async function fetchContentBytes(source,baseURI,fetchImpl,signal){
  const response=await fetchImpl(new URL('content/'+source,baseURI),{signal});
  if(!response.ok)throw Error(`CONTENT_LOAD_FAILED: ${source} (${response.status})`);
  return new Uint8Array(await response.arrayBuffer());
}
export function fetchProjectData(payload,baseURI,onProgress,fetchImpl=globalThis.fetch){
  const sources=payloadDataSources(payload);
  const pendingBySource=new Map();
  let loaded=0;
  return Promise.all(sources.map(async({id,source})=>{
    if(!pendingBySource.has(source))pendingBySource.set(source,fetchContentBytes(source,baseURI,fetchImpl));
    const bytes=await pendingBySource.get(source);
    onProgress?.(++loaded,sources.length);
    return {id,bytes};
  }));
}
// Optional trusted Core ABI grant: immutable resource generations are leased by
// the runtime until its next successful publication. Never retain a heap view.
const imageResources=new WeakMap();
const saves=new WeakMap();
const uiTrees=new WeakMap(),uiTreeDecoder=new TextDecoder('utf-8',{fatal:true});
const worldFields=new WeakMap();
const worldTables=new WeakMap();
const uint64=value=>typeof value==='string'&&/^[1-9][0-9]{0,19}$/.test(value)&&BigInt(value)<=18446744073709551615n;
export function releaseObservationResources(module){imageResources.delete(module);saves.delete(module);uiTrees.delete(module);worldFields.delete(module);worldTables.delete(module);}
// Large world fields arrive as leased canonical JSON by revision. An unchanged
// revision reuses the previous frozen value without decoding or parsing.
function restoreWorldFields(module,value,staged,mark){
 const wire=value?.world_transport;
 if(wire===undefined){staged.worldFields=null;return value;}
 const fields=wire?.fields,invalid=()=>{throw Error('WORLD_TRANSPORT_INVALID');};
 if(!value.world||typeof value.world!=='object'||Array.isArray(value.world)||!wire||Object.keys(wire).some(k=>!['format','epoch','fields'].includes(k))
  ||wire.format!=='world-fields-memory-v1'||!uint64(wire.epoch)||!fields||typeof fields!=='object'||Array.isArray(fields))invalid();
 const previous=worldFields.get(module),old=previous?.epoch===wire.epoch?previous.fields:null,next=new Map();
 for(const [key,field]of Object.entries(fields)){
  const memory=field?.memory;
  if(!/^[a-z0-9_]{1,64}$/.test(key)||['ui','ui_image_batches','instances3d','geometry3d','geometry3d_instances','geometry3d_shown'].includes(key)||Object.hasOwn(value.world,key)
   ||!field||Object.keys(field).some(k=>!['revision','memory'].includes(k))||!uint64(field.revision)
   ||!memory||Object.keys(memory).some(k=>!['offset','byte_length'].includes(k))||!Number.isSafeInteger(memory.offset)||memory.offset<0
   ||!Number.isSafeInteger(memory.byte_length)||memory.byte_length<1||memory.byte_length>WORLD_FIELD_MAX_ENCODED_BYTES
   ||memory.offset+memory.byte_length>module.HEAPU8.byteLength)invalid();
  let entry=old?.get(key);
  const changed=!entry||entry.revision!==field.revision||entry.bytes!==memory.byte_length;
  if(mark)mark('world_field/'+key+(changed?'/descriptor':'/reuse'),undefined,{field:key,bytes:memory.byte_length,changed});
  if(changed){
   let publication;
   try{const text=uiTreeDecoder.decode(module.HEAPU8.subarray(memory.offset,memory.offset+memory.byte_length));if(mark)mark('world_field/'+key+'/utf8');
    publication=createWorldFieldPublication(text,mark?stage=>mark('world_field/'+key+'/'+stage):undefined);}catch{invalid();}
   entry={revision:field.revision,bytes:memory.byte_length,publication};
  }
  next.set(key,entry);value.world[key]=entry.publication.value;
 }
 delete value.world_transport;staged.worldFields={epoch:wire.epoch,fields:next};return value;
}
// Keyed tables arrive as their difference from the revision this reader last named to the Core, or complete.
function restoreWorldTables(value,staged,held,mark){
 if(!value?.world)return value;
 const wire=value.world_tables;
 if(wire===undefined){staged.worldTables=null;return value;}
 const invalid=()=>{throw Error('WORLD_TABLES_INVALID');};
 if(!wire||Object.keys(wire).some(k=>!['format','revision','base','removed'].includes(k))||wire.format!=='world-tables-v1'||!Number.isSafeInteger(wire.revision)||wire.revision<1
  ||!wire.removed||typeof wire.removed!=='object'||Object.keys(wire.removed).some(k=>!TABLE_FIELDS.includes(k)))invalid();
 if(wire.base!==undefined&&held?.revision!==wire.base)throw Error('WORLD_TABLES_MISSING');
 const tables={},steps=[];
 for(const field of TABLE_FIELDS){
  const changed=value.world[field]??{},removed=wire.removed[field]??[];
  if(!isDifference(changed,removed))invalid();
  tables[field]=wire.base===undefined?keepTable(changed):held.tables[field];
  if(wire.base!==undefined)steps.push([tables[field],changed,removed]);
  // A world names a table only while it has entries.
  if(Object.hasOwn(value.world,field))value.world[field]=tables[field];
 }
 delete value.world_tables;staged.worldTables={revision:wire.revision,tables,steps};if(mark)mark('world_tables_restore');return value;
}
function restoreUiTree(module,value,staged){
 const wire=value?.ui_tree_transport;
 if(wire===undefined){staged.uiTree=null;return value;}
 const memory=wire?.memory,invalid=()=>{throw Error('UI_TREE_TRANSPORT_INVALID');};
 if(!value.world||typeof value.world!=='object'||Array.isArray(value.world)||!wire
  ||Object.keys(wire).some(k=>!['format','epoch','revision','memory','delta'].includes(k))||wire.format!=='ui-tree-memory-v1'||!uint64(wire.epoch)||!uint64(wire.revision)
  ||Object.hasOwn(value.world,'ui')||!memory||Object.keys(memory).some(k=>!['offset','byte_length'].includes(k))
  ||!Number.isSafeInteger(memory.offset)||memory.offset<0||!Number.isSafeInteger(memory.byte_length)||memory.byte_length<1||memory.byte_length>UI_TREE_MAX_ENCODED_BYTES
  ||!Number.isSafeInteger(memory.offset+memory.byte_length)||memory.offset+memory.byte_length>module.HEAPU8.byteLength)invalid();
 let entry=uiTrees.get(module);
 if(!entry||entry.epoch!==wire.epoch||entry.revision!==wire.revision||entry.bytes!==memory.byte_length){
  let publication;
  // A delta against the generation this reader holds decodes only the changed children.
  const base=entry?.epoch===wire.epoch?entry:null;
  try{publication=wire.delta!==undefined&&base&&base.revision===wire.delta?.base
   ?applyUiTreeDelta(module.HEAPU8,memory,base.publication,wire.delta)
   :decodeUiTreePublication(module.HEAPU8.subarray(memory.offset,memory.offset+memory.byte_length),base?.publication??null);}catch{invalid();}
  entry={epoch:wire.epoch,revision:wire.revision,bytes:memory.byte_length,publication};
 }
 // This is the reader's fresh private JSON envelope. Restoring its one field
 // in place avoids another complete world spread for every unchanged tree.
 value.world.ui=entry.publication.value;delete value.ui_tree_transport;
 staged.uiTree=entry;return value;
}
function restoreSave(module,value,staged){
 if(!value?.world)return value;
 const wire=value.save_transport;
 if(wire===undefined){staged.save=null;return value;}
 const memory=wire?.memory,invalid=()=>{throw Error('SAVE_TRANSPORT_INVALID');};
 if(!wire||Object.keys(wire).some(k=>!['format','epoch','revision','memory'].includes(k))||wire.format!=='save-memory-v1'||!uint64(wire.epoch)||!uint64(wire.revision)
  ||Object.hasOwn(value,'save_payload')||!memory||Object.keys(memory).some(k=>!['offset','byte_length'].includes(k))||!Number.isSafeInteger(memory.offset)||memory.offset<0
  ||!Number.isSafeInteger(memory.byte_length)||memory.byte_length<1||!Number.isSafeInteger(memory.offset+memory.byte_length)||memory.offset+memory.byte_length>module.HEAPU8.byteLength)invalid();
 let entry=saves.get(module);
 if(!entry||entry.epoch!==wire.epoch||entry.revision!==wire.revision||entry.bytes!==memory.byte_length){
  entry={epoch:wire.epoch,revision:wire.revision,bytes:memory.byte_length,publication:createSavePublication(observationDecoder.decode(module.HEAPU8.subarray(memory.offset,memory.offset+memory.byte_length)))};
 }
 const {save_transport,...observation}=value,result=attachSavePublication(observation,entry.publication);
 staged.save=entry;return result;
}
function restoreImages(module,value,staged){
 if(!value?.world)return value;
 const transport=value.ui_transport;
 if(transport===undefined){staged.images=null;return value;}
 const invalid=()=>{throw Error('UI_IMAGE_TRANSPORT_INVALID');};
 if(!transport||Object.keys(transport).some(k=>!['format','epoch','resources'].includes(k))||transport.format!=='retained-image-batches-v1'||!uint64(transport.epoch)
   ||!transport.resources||typeof transport.resources!=='object'||Array.isArray(transport.resources)||Object.keys(transport.resources).length>256
   ||value.world.ui_image_batches!==undefined)invalid();
 const previous=imageResources.get(module),old=previous?.epoch===transport.epoch?previous.resources:new Map(),next=new Map(),definitions={};let total=0;
 for(const [id,descriptor]of Object.entries(transport.resources)){
  const memory=descriptor?.memory;
  if(!/\S/.test(id)||(id.length>256&&projectEncoder.encode(id).length>1024)||!descriptor||Object.keys(descriptor).some(k=>!['revision','memory'].includes(k))||!uint64(descriptor.revision)
    ||!memory||Object.keys(memory).some(k=>!['offset','byte_length'].includes(k))||!Number.isSafeInteger(memory.offset)||memory.offset<0
    ||!Number.isSafeInteger(memory.byte_length)||memory.byte_length<1||memory.byte_length>16*1024*1024
    ||memory.offset+memory.byte_length>module.HEAPU8.byteLength)invalid();
  total+=memory.byte_length;if(total>32*1024*1024)invalid();
  let entry=old.get(id);
  if(!entry||entry.revision!==descriptor.revision||entry.bytes!==memory.byte_length){
   const definition=JSON.parse(observationDecoder.decode(module.HEAPU8.subarray(memory.offset,memory.offset+memory.byte_length)));
   if(!definition||Object.keys(definition).some(k=>!['revision','bounds','quads'].includes(k))||String(definition.revision)!==descriptor.revision||!Array.isArray(definition.quads)||!definition.bounds)invalid();
   entry={revision:descriptor.revision,bytes:memory.byte_length,definition:retainImageResource(definition)};
  }
  next.set(id,entry);Object.defineProperty(definitions,id,{value:entry.definition,enumerable:true});
 }
 staged.images={epoch:transport.epoch,resources:next};
 // Raw memory descriptors are private to this synchronous reader, not hooks.
 const {ui_transport,...observation}=value;
 return {...observation,world:{...value.world,ui_image_batches:Object.freeze(definitions)}};
}
// Decode synchronously from the current WASM heap. No WASM call or async boundary occurs
// while the borrowed view is in use; returned objects never retain the heap or its bytes.
// `mark` is the host profiler's synchronous callback. Restore phases include
// their validation, leased reads and immutable publication construction.
// `particles:'rows'` leaves packed particles as ParticleRows for a host that passes them on.
export function readObservation(module,mark,{particles='records'}={}) {
  const pointer=module._unone_web_observation_ptr(),length=module._unone_web_observation_len();
  const bytes=module.HEAPU8.subarray(pointer,pointer+length);
  if(mark)mark('observation_view',bytes.length);
  const text=observationDecoder.decode(bytes);if(mark)mark('observation_utf8');
  const value=JSON.parse(text);if(mark)mark('observation_parse');
  const staged={};
  let restored=restoreWorldFields(module,value,staged,mark);if(mark)mark('world_fields_restore');
  restored=restoreWorldTables(restored,staged,worldTables.get(module),mark);
  restored=restoreEntityPoses(module,restored,mark);
  restored=restoreUiTree(module,restored,staged);if(mark)mark('ui_tree_restore');
  restored=restoreImages(module,restored,staged);if(mark)mark('ui_images_restore');
  restored=restoreSave(module,restored,staged);if(mark)mark('save_restore');
  // Last: the others copy the world, which would put an overlay's rows together as records.
  restored=restoreParticles(module,restored,{rows:particles==='rows'});
  // Advance no generation cache until every descriptor in this publication
  // has validated. A malformed companion resource/save cannot replace UI.
  if(Object.hasOwn(staged,'uiTree')){if(staged.uiTree)uiTrees.set(module,staged.uiTree);else uiTrees.delete(module);}
  if(Object.hasOwn(staged,'worldFields')){if(staged.worldFields)worldFields.set(module,staged.worldFields);else worldFields.delete(module);}
  if(Object.hasOwn(staged,'worldTables')){
    if(staged.worldTables){
      const {steps,...held}=staged.worldTables;for(const step of steps)advanceTable(...step);
      worldTables.set(module,held);
    }else worldTables.delete(module);
    module._unone_web_world_tables_read?.(staged.worldTables?.revision??0);
  }
  if(Object.hasOwn(staged,'images')){if(staged.images)imageResources.set(module,staged.images);else imageResources.delete(module);}
  if(Object.hasOwn(staged,'save')){if(staged.save)saves.set(module,staged.save);else saves.delete(module);}
  if(mark)mark('publication_commit');
  return restored;
}
// Data assets travel beside the JSON payload: each is copied once into a
// buffer the core reserves, and the next load consumes them all.
export function stageDataAssets(module,data=[]) {
  if(data.length&&typeof module._unone_web_stage_data!=='function')throw Error('RUNTIME_DATA_ASSETS_UNSUPPORTED: rebuild the player runtime');
  for(const {id,bytes} of data){
    const name=projectEncoder.encode(id),view=bytes instanceof Uint8Array?bytes:new Uint8Array(bytes);
    module.HEAPU8.set(name,module._unone_web_alloc(name.length));
    const target=module._unone_web_stage_data(name.length,view.length);
    if(!target)throw Error(`DATA_ASSET_STAGE_FAILED: ${id}: ${JSON.stringify(readObservation(module))}`);
    module.HEAPU8.set(view,target);
  }
}
export function loadProject(module,payload,seed=42n,data=[]) {
  stageDataAssets(module,data);
  const bytes=projectEncoder.encode(JSON.stringify(payload));
  const address=module._unone_web_alloc(bytes.length);module.HEAPU8.set(bytes,address);
  const status=module._unone_web_load_project(address,bytes.length,seed);
  const observation=readObservation(module);
  if(status!==0){
    // The cause in words: a reader, or a channel that drops JSON, gets the engine's code and explanation.
    const cause=observation?.diagnostic??observation?.diagnostics?.[0];
    const error=new Error(`HOST_PROJECT_REJECTED: ${cause?`${cause.code}: ${cause.explanation}`:JSON.stringify(observation)}`);
    error.code='HOST_PROJECT_REJECTED';error.result=observation;throw error;
  }
  return observation;
}
