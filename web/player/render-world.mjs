// The only translation from a runtime observation to the graphics protocol.
// A publication owns its bytes. Neither the producer nor a reader retains the
// runtime, a heap accessor, a Worker transfer buffer, or a renderer.
import {worldFieldPublication} from '../shared/world-field-publication.mjs';
import {uiTreePublication} from '../shared/ui-tree-publication.mjs';
import {retainedImageGeneration} from '../shared/retained-image-generation.mjs';

// Explicit allow-list: a new Core field stays private until reviewed here.
const fields = [
  'frame','time_seconds','camera','camera3d','lighting','materials','shader_materials',
  'projected_geometry','projected_frame','projected_viewport','projected_world_visible',
  'heightfields','geometry3d_placements','effects','fx_kinds','render_pipeline',
  'ui','ui_image_batches','ui_cursor',
];
const packed = ['instances3d','geometry3d','geometry3d_instances','data_textures','geometry3d_shown','fx_draw'];
const entityFields = ['id','name','transform','rotation','scale','transform3d','sprite','shader_material',
  'sprite_uniforms','sprite_appearance','mesh3d','animation'];
const own = Object.hasOwn;
const freeze = Object.freeze;

// Retain only immutable trees sealed by the engine, never merely shallow-frozen
// caller objects. ParticleRecord exposes part of its public shape via getters.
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

export function createRenderWorld(interpolator) {
  let latest=null, pages=new Map(), handles=new WeakMap(), serial=0;
  function bytesFor({memory},table=handles) {
    const bytes=table.get(memory);
    if (!bytes) throw Error('RENDER_MEMORY_STALE_OR_FOREIGN');
    return bytes;
  }

  function publish(source,read,{reset=false,newSession=false}={}) {
    if (!source?.world) throw Error('RENDER_WORLD_MISSING');
    const next=new Map(), incoming=new WeakMap(), input=source.world;
    let copied=0;
    function capture(field,id,entry,part,view) {
      const length=view?.byte_length, offset=view?.offset;
      if (!Number.isSafeInteger(offset) || offset<0 || !Number.isSafeInteger(length) || length<0 ||
          length>(field==='instances3d'?4_000_000:16*1024*1024)) throw Error('RENDER_MEMORY_RANGE');
      const key=JSON.stringify([field,id,part]);
      const revision=field==='instances3d'?view.revision:entry.revision;
      const prior=newSession?null:pages.get(key);
      let bytes;
      if (prior && revision!=null && prior.revision===revision && prior.length===length &&
          prior.asset===entry.asset && prior.count===entry.count) bytes=prior.bytes;
      else {
        const buffer=read({memory:view});
        if (!(buffer instanceof ArrayBuffer) || offset+length>buffer.byteLength) throw Error('RENDER_MEMORY_RANGE');
        bytes=buffer.slice(offset,offset+length);
        copied+=length;
      }
      const descriptor=freeze({offset:0,byte_length:length,revision:view.revision,buffer_id:id});
      incoming.set(descriptor,bytes);
      next.set(key,{bytes,revision,length,asset:entry.asset,count:entry.count});
      return descriptor;
    }
    const world=select(input,fields);
    if (input.particles!=null) world.particles=freeze(input.particles.map(p=>copy(
      typeof p?.toJSON==='function'?p.toJSON():p)));
    if (input.physics3d?.bodies) world.physics3d=freeze({bodies:mapValues(input.physics3d.bodies,
      body=>freeze(select(body,['rotation'])))});
    if (input.entities) world.entities=mapValues(input.entities,e=>freeze(select(e,entityFields)));
    for (const field of packed) {
      const entries=input[field];
      if (entries==null) continue;
      world[field]=mapValues(entries,(entry,id)=>{
        if (!entry?.memory) return copy(entry);
        const {memory,...rest}=entry;
        return freeze({...copy(rest),memory:field==='geometry3d'
          ? freeze({vertices:capture(field,id,entry,'vertices',memory.vertices),indices:capture(field,id,entry,'indices',memory.indices)})
          : capture(field,id,entry,null,memory)});
      });
    }
    const publication=freeze({world:freeze(world)});
    if (reset || newSession) interpolator.reset();
    interpolator.accept(publication,({memory})=>incoming.get(memory));
    latest=publication;pages=next;handles=incoming;serial++;
    return {serial,copied};
  }

  // A renderer gets this capability only. Buffer IDs are not authority:
  // even a lookalike descriptor (or a descriptor from yesterday's frame)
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
