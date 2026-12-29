// Live particles cross from WebAssembly as rows of numbers (particle_transport.rs): what an emitter's particles share
// travels once as a style. A Worker host passes the rows on as one transferred buffer; the page turns them into the
// same records the complete JSON would hold. What is drawn above the UI ("layer": "overlay") stays rows all the way to
// its renderer: the engine lists it after the world's particles, in the order it is drawn.
export const PARTICLE_VALUES=23;
const FORMAT='particle-rows-memory-v1',MAX_PARTICLES=1<<20,SHAPES=new Set(['soft_circle','diamond','ring','streak']);
const STYLE_KEYS=new Set(['id','instance','emitter','sprite_shape','texture','additive','layer']);
const invalid=()=>{throw Error('PARTICLE_TRANSPORT_INVALID');};
const plain=value=>value!==null&&typeof value==='object'&&!Array.isArray(value);

/** What a Worker sends on: styles plus the rows' own buffer. Not a list; particleRecords() makes one. */
export class ParticleRows{
 constructor(styles,rows){
  if(!Array.isArray(styles)||!(rows instanceof Float64Array)||rows.length%PARTICLE_VALUES!==0||rows.length/PARTICLE_VALUES>MAX_PARTICLES)invalid();
  for(const style of styles)if(!plain(style)||Object.keys(style).some(key=>!STYLE_KEYS.has(key))||typeof style.id!=='string'||typeof style.instance!=='string'
   ||typeof style.emitter!=='string'||!SHAPES.has(style.sprite_shape)||typeof style.additive!=='boolean'||style.texture!==undefined&&typeof style.texture!=='string'||style.layer!==undefined&&style.layer!=='overlay')invalid();
  this.styles=styles;this.rows=rows;
 }
}

// One particle as the renderer reads it. Its id is only put together when something asks for it.
class ParticleRecord{
 constructor(style,rows,at){
  this.style=style;this.index=rows[at+1];
  this.position={x:rows[at+2],y:rows[at+3],z:rows[at+4]};this.size=rows[at+5];
  this.color=[rows[at+6],rows[at+7],rows[at+8],rows[at+9]];this.rotation=rows[at+10];this.frame_blend=rows[at+11];
  this.erosion=rows[at+12]===rows[at+12]?[rows[at+12],rows[at+13]]:undefined;
  this.uv=rows[at+14]===rows[at+14]?[rows[at+14],rows[at+15],rows[at+16],rows[at+17]]:undefined;
  this.uv_next=rows[at+18]===rows[at+18]?[rows[at+18],rows[at+19],rows[at+20],rows[at+21]]:undefined;
  // Where the list of what is drawn has it (picture-list.mjs); no part of the complete JSON.
  this.place=rows[at+22]===rows[at+22]?rows[at+22]:undefined;
 }
 get id(){return `${this.style.id}/${this.index}`;}
 get instance(){return this.style.instance;}
 get emitter(){return this.style.emitter;}
 get sprite_shape(){return this.style.sprite_shape;}
 get texture(){return this.style.texture;}
 get additive(){return this.style.additive;}
 get layer(){return this.style.layer;}
 /** The record in the complete JSON, with the defaults it leaves out. */
 toJSON(){
  return {id:this.id,instance:this.instance,emitter:this.emitter,position:this.position,size:this.size,color:this.color,
   ...(this.rotation===0?{}:{rotation:this.rotation}),...(this.sprite_shape==='soft_circle'?{}:{sprite_shape:this.sprite_shape}),
   ...(this.texture===undefined?{}:{texture:this.texture}),...(this.uv?{uv:this.uv}:{}),...(this.uv_next?{uv_next:this.uv_next}:{}),
   ...(this.frame_blend===0?{}:{frame_blend:this.frame_blend}),...(this.erosion?{erosion:this.erosion}:{}),additive:this.additive,...(this.layer?{layer:this.layer}:{})};
 }
}
export function particleRecords({styles,rows}){
 const records=new Array(rows.length/PARTICLE_VALUES);
 for(let i=0,at=0;i<records.length;i++,at+=PARTICLE_VALUES){
  const style=styles[rows[at]];if(!style)invalid();
  records[i]=new ParticleRecord(style,rows,at);
 }
 return records;
}

const LAYERS=Symbol('particle layers'),listed=new WeakMap();
const layers=(particles,overlay)=>({particles,overlay});
/**
 * Gives a page's world its particles. Without an overlay they are records, as ever. With one only the world's are; the
 * complete list is put together when something reads `world.particles`, which no frame of the player does.
 */
export function placeParticles(world,{styles,rows}){
 const above=styles.findIndex(style=>style.layer==='overlay');let first=rows.length;
 if(above>=0)for(first=0;first<rows.length&&rows[first]<above;)first+=PARTICLE_VALUES;
 const below=particleRecords({styles,rows:first<rows.length?rows.subarray(0,first):rows});
 if(first===rows.length){world.particles=below;return world;}
 const overlay={styles,rows:rows.slice(first)};
 world[LAYERS]=layers(below,overlay);
 const own=value=>Object.defineProperty(world,'particles',{value,writable:true,enumerable:true,configurable:true});
 Object.defineProperty(world,'particles',{enumerable:true,configurable:true,set:own,get(){const all=below.concat(particleRecords(overlay));own(all);return all;}});
 return world;
}
/** What the scene draws, as records, and what is drawn above the UI, as `{styles, rows}` or null. */
export function particleLayers(world){
 const placed=world?.[LAYERS];if(placed)return placed;
 // The complete JSON: a few particles, or a publication with a digest.
 const list=world?.particles??[];if(list[list.length-1]?.layer!=='overlay')return layers(list,null);
 let split=listed.get(list);if(split)return split;
 const first=list.findIndex(particle=>particle.layer==='overlay'),styles=list.slice(first),rows=new Float64Array(styles.length*PARTICLE_VALUES).fill(NaN);
 styles.forEach((p,i)=>rows.set([i,i,p.position.x,p.position.y,p.position.z,p.size,...p.color,p.rotation??0,p.frame_blend??0,...(p.erosion??[NaN,NaN]),...(p.uv??[NaN,NaN,NaN,NaN]),...(p.uv_next??[])],i*PARTICLE_VALUES));
 split=layers(list.slice(0,first),{styles,rows});listed.set(list,split);return split;
}
/**
 * Gives a published world its particles: copies of what the scene draws, and what is drawn above the UI as the rows it
 * came in, which nobody writes any more. There too the complete list is only put together for who reads `world.particles`.
 */
export function publishParticles(source,world,copy){
 const placed=source[LAYERS],record=p=>typeof p?.toJSON==='function'?Object.assign(p.toJSON(),p.place===undefined?null:{place:p.place}):p,copies=list=>Object.freeze(list.map(p=>copy(record(p))));
 if(!placed){if(source.particles!=null)world.particles=copies(source.particles);return;}
 const below=copies(placed.particles),{styles,rows}=placed.overlay,overlay=Object.freeze({styles:copy(styles),rows});let all;
 world[LAYERS]=Object.freeze(layers(below,overlay));
 Object.defineProperty(world,'particles',{enumerable:true,get:()=>all??=Object.freeze([...below,...copies(particleRecords(overlay))])});
}

/**
 * Replaces the descriptor of a fresh observation with its particles: records for a page, ParticleRows for a Worker
 * (`rows`). The rows are copied out of WebAssembly memory here, so nothing keeps a view of it.
 */
export function restoreParticles(module,value,{rows:asRows=false}={}){
 const wire=value?.particle_rows;if(wire===undefined)return value;
 const memory=wire?.rows,count=wire?.count;
 if(!plain(value.world)||!Array.isArray(value.world.particles)||value.world.particles.length!==0||wire.format!==FORMAT||!Number.isSafeInteger(count)||count<1||count>MAX_PARTICLES
  ||!plain(memory)||!Number.isSafeInteger(memory.offset)||memory.offset<0||memory.offset%8!==0||memory.byte_length!==count*PARTICLE_VALUES*8
  ||memory.offset+memory.byte_length>module.HEAPU8.byteLength)invalid();
 const source=new Float64Array(module.HEAPU8.buffer,module.HEAPU8.byteOffset+memory.offset,count*PARTICLE_VALUES);
 const particles=new ParticleRows(wire.styles,asRows?source.slice():source);
 if(asRows)value.world.particles=particles;else placeParticles(value.world,particles);
 delete value.particle_rows;
 return value;
}
