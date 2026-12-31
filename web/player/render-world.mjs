// The only translation from a runtime observation to the graphics protocol.
// A publication owns its bytes. Neither the producer nor a reader retains the
// runtime, a heap accessor, a Worker transfer buffer, or a renderer.
import {worldFieldPublication} from '../shared/world-field-publication.mjs';
import {uiTreePublication} from '../shared/ui-tree-publication.mjs';
import {retainedImageGeneration} from '../shared/retained-image-generation.mjs';
import {keepTable,keepsEntries,lastStep} from '../shared/world-tables.mjs';
import {createMaterialJoin} from '../shared/shader-definitions.mjs';
import {publishParticles} from '../shared/particle-rows.mjs';

// Explicit allow-list: a new Core field stays private until reviewed here.
const fields = [
  'frame','time_seconds','camera','camera3d','lighting','materials',
  'projected_geometry','projected_frame','projected_viewport','projected_world_visible',
  'heightfields','effects','fx_kinds','particle_effects','render_pipeline','geometry3d_shown_aspect',
  'ui','ui_image_batches','ui_cursor',
];
// Tables of entries; those whose bytes cross have a `memory`.
const tables = ['instances3d','geometry3d','geometry3d_instances','geometry3d_placements','data_textures','geometry3d_shown','picture','fx_draw',
  'shader_materials','shader_uniforms'];
// Without kept entries these may still be one leased value, which its readers know again.
const leasedWhole = new Set(['geometry3d_placements','shader_materials']);
const entityFields = ['id','name','transform','rotation','scale','transform3d','sprite','shader_material',
  'sprite_uniforms','sprite_appearance','mesh3d','animation'];
const own = Object.hasOwn;
const freeze = Object.freeze;

// Retain only immutable trees sealed by the engine, never merely shallow-frozen
// caller objects.
function copy(value) {
  if (value === null || typeof value !== 'object') {
    if (typeof value === 'function' || typeof value === 'symbol') throw Error('RENDER_DATA_INVALID');
    return value;
  }
  if (worldFieldPublication(value) || uiTreePublication(value) || retainedImageGeneration(value)) return value;
  if (Array.isArray(value)) return freeze(value.map(copy));
  if (ArrayBuffer.isView(value) || value instanceof ArrayBuffer) throw Error('RENDER_DATA_UNDECLARED_BUFFER');
  const out = {};
  for (const key of Object.keys(value)) {
    if (key === '__proto__') Object.defineProperty(out,key,{value:copy(value[key]),enumerable:true});
    else out[key] = copy(value[key]);
  }
  return freeze(out);
}
function select(source,keys) {
  const out = {};
  for (const key of keys) if (own(source,key)) out[key] = copy(source[key]);
  return out;
}
function mapValues(entries,fn) {
  return freeze(Object.fromEntries(Object.entries(entries).map(([id,value])=>[id,fn(value,id)])));
}

// The runtime can reuse and mutate its own objects. Compare by value against
// our last immutable projection, never against a retained producer reference.
// Only ordinary entity data takes this path. Packed handles remain per-frame.
function unchanged(value,prior) {
  if(Object.is(value,prior))return true;
  if(!value||!prior||typeof value!=='object'||typeof prior!=='object')return false;
  if(Array.isArray(value)){
    if(!Array.isArray(prior)||value.length!==prior.length)return false;
    for(let i=0;i<value.length;i++)if(!unchanged(value[i],prior[i]))return false;
    return true;
  }
  if(Array.isArray(prior)||ArrayBuffer.isView(value)||value instanceof ArrayBuffer)return false;
  const keys=Object.keys(prior);
  let i=0;
  for(const key in value)if(own(value,key)){
    if(keys[i++]!==key||!unchanged(value[key],prior[key]))return false;
  }
  return i===keys.length;
}
function sameEntity(entity,prior){
  if(!prior)return false;
  for(const field of entityFields){
    if(own(entity,field)){
      if(!own(prior,field)||!unchanged(entity[field],prior[field]))return false;
    }else if(own(prior,field))return false;
  }
  return true;
}
// `seen` holds the entities `prior` was taken from where the runtime keeps those that did not change, else null.
function projectEntities(entities,prior,seen){
  if(prior&&entities===seen)return prior;
  const ids=Object.keys(entities),oldIds=prior&&Object.keys(prior);
  let out=oldIds?.length===ids.length?null:{},misses=0;
  for(let i=0;i<ids.length;i++){
    const id=ids[i],e=entities[id],old=prior&&own(prior,id)?prior[id]:undefined;
    // In a fully animated batch, avoid comparing then copying every row.
    // Re-sample periodically so a static tail can still share its objects.
    const kept=old!==undefined&&seen!==null&&own(seen,id)&&seen[id]===e, reuse=kept || (misses<16 || i%32===0) && sameEntity(e,old);
    if(!kept)misses=reuse?0:misses+1;
    const next=reuse?old:freeze(select(e,entityFields));
    if(!out){
      if(next===old&&id===oldIds[i])continue;
      out={};
      for(let j=0;j<i;j++)putEntity(out,ids[j],prior[ids[j]]);
    }
    putEntity(out,id,next);
  }
  return out?freeze(out):prior;
}
function putEntity(target,id,value){
  if(id==='__proto__')Object.defineProperty(target,id,{value,enumerable:true});
  else target[id]=value;
}
export function createRenderWorld(interpolator) {
  // held: per table its last source generation, the projection and, by id, each entry's source, value and bytes.
  // kept: descriptors of kept entries, which stay valid as long as their entry; the others live for one publication.
  // entities: what the last ones were taken from, where the runtime keeps those that did not change.
  let latest=null, held=new Map(), handles=new WeakMap(), serial=0, entities=null;
  const kept=new WeakMap(), joinMaterials=createMaterialJoin();
  function bytesFor({memory},table=handles) {
    const bytes=table.get(memory)??kept.get(memory);
    if (!bytes) throw Error('RENDER_MEMORY_STALE_OR_FOREIGN');
    return bytes;
  }

  function publish(source,read,{reset=false,newSession=false}={}) {
    if (!source?.world) throw Error('RENDER_WORLD_MISSING');
    const next=new Map(), incoming=new WeakMap(), input=source.world;
    let copied=0;
    function capture(field,id,entry,part,view,prior,pages,target) {
      const length=view?.byte_length, offset=view?.offset;
      if (!Number.isSafeInteger(offset) || offset<0 || !Number.isSafeInteger(length) || length<0 ||
          length>(field==='instances3d'?4_000_000:16*1024*1024)) throw Error('RENDER_MEMORY_RANGE');
      const revision=field==='instances3d'?view.revision:entry.revision;
      let bytes;prior=prior?.pages[part];
      if (prior && revision!=null && prior.revision===revision && prior.length===length &&
          prior.asset===entry.asset && prior.count===entry.count) bytes=prior.bytes;
      else {
        const buffer=read({memory:view});
        if (!(buffer instanceof ArrayBuffer) || offset+length>buffer.byteLength) throw Error('RENDER_MEMORY_RANGE');
        bytes=buffer.slice(offset,offset+length);
        copied+=length;
      }
      const descriptor=freeze({offset:0,byte_length:length,revision:view.revision,buffer_id:id});
      target.set(descriptor,bytes);
      pages[part]={bytes,revision,length,asset:entry.asset,count:entry.count,descriptor};
      return descriptor;
    }
    // One projected table. The runtime writes a kept table's entry once, so there the same source object is the same
    // entry and its projection stays the same object too; the entries of any other table are taken anew every time.
    function project(field,source){
      const step=lastStep(source), old=newSession?null:held.get(field), stays=step!==undefined&&old?.generation!==undefined;
      if(stays&&old.generation===step.generation)return old;
      if(!step&&leasedWhole.has(field))return {entries:new Map(),table:copy(source)};
      const entries=new Map(), target=step?kept:incoming;
      for(const id of Object.keys(source)){
        const entry=source[id], prior=old?.entries.get(id);
        if(stays&&prior?.source===entry){entries.set(id,prior);continue;}
        const pages={};let value;
        if(!entry?.memory)value=copy(entry);
        else{
          const {memory,...rest}=entry,take=(part,view)=>capture(field,id,entry,part,view,prior,pages,target);
          value=freeze({...copy(rest),memory:field==='geometry3d'
            ? freeze({vertices:take('vertices',memory.vertices),indices:take('indices',memory.indices)}) : take('all',memory)});
        }
        entries.set(id,{source:step?entry:null,value,pages});
      }
      const table=freeze(Object.fromEntries(Array.from(entries,([id,{value}])=>[id,value])));
      return {generation:step?.generation,entries,table:step?keepTable(table):table};
    }
    const world=select(input,fields);
    publishParticles(input,world,copy);
    if (input.physics3d?.bodies) world.physics3d=freeze({bodies:mapValues(input.physics3d.bodies,
      body=>freeze(select(body,['rotation'])))});
    const keeps=keepsEntries(input.entities);
    if (input.entities) world.entities=projectEntities(input.entities,newSession?null:latest?.world.entities,keeps?entities:null);
    for (const field of tables) if (input[field]!=null) {
      const projection=project(field,input[field]);
      next.set(field,projection);world[field]=projection.table;
    }
    if (lastStep(input.shader_materials)) world.shader_materials=joinMaterials(world.shader_materials,world.shader_uniforms);
    delete world.shader_uniforms;
    const publication=freeze({world:freeze(world)});
    if (reset || newSession) interpolator.reset();
    interpolator.accept(publication,({memory})=>incoming.get(memory));
    // The handles of kept entries that changed or left go with them.
    for(const [field,{generation,entries}]of held)if(generation!==undefined&&next.get(field)?.entries!==entries)for(const [id,entry]of entries)
      if(next.get(field)?.entries.get(id)!==entry)for(const part in entry.pages)kept.delete(entry.pages[part].descriptor);
    latest=publication;entities=keeps?input.entities:null;held=next;handles=incoming;serial++;
    return {serial,copied};
  }

  // A renderer gets this capability only. Buffer IDs are not authority:
  // even a lookalike descriptor (or one of an entry that has changed since)
  // cannot address memory. A replacement gets a fresh set of local copies.
  function createReader() {
    let active=null, closed=false, local=new WeakMap();
    function memory(batch) {
      if (!active || closed || active.serial!==serial) throw Error('RENDER_MEMORY_OUTSIDE_DRAW');
      const view=batch?.memory;
      if (active.interpolated.has(view)) {
        // One private copy per submission, shared by its passes only.
        const row=active.interpolated.get(view);
        if (!row.copy || row.copy.byteLength!==row.source.byteLength) row.copy=row.source.slice(0);
        return row.copy;
      }
      const bytes=bytesFor(batch);
      let cached=local.get(bytes);
      if (!cached || cached.byteLength!==bytes.byteLength) { cached=bytes.slice(0);local.set(bytes,cached); }
      return cached;
    }
    function submit(snap,draw) {
      if (closed || active || !latest) throw Error('RENDER_READER_NOT_READY');
      const sample=interpolator.sample({snap}), interpolated=new WeakMap();
      let display=latest;
      if (sample.snapshot!==latest) {
        const {entities={},instances3d={}}=sample.snapshot.world;
        const batches=mapValues(instances3d,batch=>{
          if (!batch.memory || handles.has(batch.memory)) return batch;
          const bytes=sample.memory(batch);
          if (!bytes) throw Error('RENDER_INTERPOLATION_INVALID');
          interpolated.set(batch.memory,{source:bytes,copy:null});
          freeze(batch.memory);return freeze(batch);
        });
        display=freeze({world:freeze({...latest.world,entities:mapValues(entities,e=>
          Object.isFrozen(e)?e:copy(e)),instances3d:batches})});
      }
      active={serial,interpolated};
      try { return draw(display); } finally { active=null; }
    }
    return freeze({memory,submit,close(){closed=true;local=null;}});
  }
  return freeze({publish,createReader,get current(){return latest;},
    snap(){
      const table=handles;
      interpolator.reset();
      if(latest)interpolator.accept(latest,batch=>bytesFor(batch,table));
    },
    report:()=>interpolator.report()});
}
