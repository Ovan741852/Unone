// Renderer transport only. Canonical simulation observations are never modified.
import {retainImageResource,retainedImageGeneration} from './retained-image-generation.mjs';
import {createSavePublication,attachSavePublication,savePublication} from './save-publication.mjs';
import {applyUiTreeDifference,createUiTreePublication,uiTreeDifference,uiTreePublication} from './ui-tree-publication.mjs';
import {createWorldFieldPublication,worldFieldPublication} from './world-field-publication.mjs';
import {ParticleRows,placeParticles} from './particle-rows.mjs';
import {TABLE_FIELDS,advanceTable,isDifference,keepTable,lastStep} from './world-tables.mjs';
const imageFormat='ui-image-delta-v1';
const imageEncoder=new TextEncoder();
const validId=id=>typeof id==='string'&&/\S/.test(id)&&(id.length<=256||imageEncoder.encode(id).length<=1024);
const validGeneration=value=>typeof value==='string'&&/^[1-9][0-9]{0,15}$/.test(value)&&Number.isSafeInteger(Number(value));
/** Every buffer of a packet, to transfer with it. */
export const packetBuffers=packet=>[...packet.updates.map(update=>update.buffer),...(packet.particles?[packet.particles.rows.buffer]:[])];
const MAX_VIEW_BYTES=16*1024*1024;
// World fields whose entries carry memory views: named parts, or one view.
// fx_draw holds one view each for the effect table, rows, records and members, beside plain values (format, clocks).
const BYTE_FIELDS=[['geometry3d',['vertices','indices']],['geometry3d_instances',null],['data_textures',null],['geometry3d_shown',null],['fx_draw',null]];
// The buffers an entry of a byte field has: one for each named part, or one.
const BYTE_PARTS=new Map(BYTE_FIELDS);
const bufferIds=(field,id)=>BYTE_PARTS.has(field)?BYTE_PARTS.get(field)?.map(part=>`${field}:${part}:${id}`)??[`${field}:${id}`]:[];

/** Content the page keeps between packets: it crosses once, and from then on by the generation it got. */
class Generations {
  constructor(refusal){this.refusal=refusal;this.serial=0;this.held=new Map();this.next=new Map();this.fresh=0;this.sent=0;this.unchanged=0;}
  begin(){this.next.clear();this.fresh=0;}
  /** `key` is what `id` holds in this packet. True when the page does not have it: its content must cross. */
  take(id,key){
    const old=this.held.get(id);
    if(old?.key===key){this.next.set(id,old);return false;}
    if(this.serial===Number.MAX_SAFE_INTEGER)throw Error(this.refusal);
    this.next.set(id,{key,generation:String(++this.serial)});this.fresh++;return true;
  }
  of(id){return this.next.get(id).generation;}
  /** The packet is whole: the page will hold what it names, and nothing else. */
  commit(){const old=this.held;this.held=this.next;this.next=old;this.sent+=this.fresh;this.unchanged+=this.held.size-this.fresh;}
  forget(){this.held.clear();}
}

/** The bytes that cross: which revision of each buffer the page holds, and the buffers that came back to be used again. */
class Copies {
  constructor(){this.revisions=new Map();this.retired=new Set();this.pool=[];this.poolBytes=0;this.serial=0;this.heap=null;this.updates=[];this.alive=new Set();this.metrics={copied_bytes:0,allocated_bytes:0,reused_bytes:0,unchanged_batches:0};}
  recycle(buffers){for(const b of buffers){if(!(b instanceof ArrayBuffer))throw Error('TRANSFER_RECYCLE_INVALID');if(this.pool.length<32&&this.poolBytes+b.byteLength<=16*1024*1024){this.pool.push(b);this.poolBytes+=b.byteLength;}}}
  begin(heap){this.heap=heap;this.updates=[];this.alive.clear();}
  // Copies one memory view into a pooled or new transferable buffer, and gives it its revision.
  copy(id,m,limit=MAX_VIEW_BYTES){
    if(!Number.isSafeInteger(m?.byte_length)||m.byte_length<0||m.byte_length>limit||!Number.isSafeInteger(m.offset)||m.offset<0||m.offset+m.byte_length>this.heap.byteLength)throw Error('TRANSFER_SOURCE_INVALID');
    const index=this.pool.findIndex(buffer=>buffer.byteLength===m.byte_length);
    let buffer;if(index<0){buffer=new ArrayBuffer(m.byte_length);this.metrics.allocated_bytes+=m.byte_length;}else{buffer=this.pool.splice(index,1)[0];this.poolBytes-=buffer.byteLength;this.metrics.reused_bytes+=buffer.byteLength;}
    new Uint8Array(buffer).set(new Uint8Array(this.heap,m.offset,m.byte_length));this.metrics.copied_bytes+=m.byte_length;
    this.updates.push({id,buffer});return String(++this.serial);
  }
  /** The revision the page knows buffer `id` by. Its bytes cross when `key` is not what the page holds; without a key every time. */
  send(id,key,m,limit){
    this.alive.add(id);
    const old=this.revisions.get(id);
    if(key!==null&&old?.key===key){this.metrics.unchanged_batches++;return old.revision;}
    const revision=this.copy(id,m,limit);
    this.revisions.set(id,{key,revision});return revision;
  }
  // The buffers of entries that are gone.
  retire(field,ids){for(const id of ids)for(const buffer of bufferIds(field,id))this.retired.add(buffer);}
  forget(){for(const id of this.revisions.keys())this.retired.add(id);this.revisions.clear();}
  /** The buffers the page can let go of: nothing in this packet names them. */
  finish(){
    const removed=[...this.retired].filter(id=>!this.alive.has(id));this.retired.clear();
    for(const id of this.revisions.keys())if(!this.alive.has(id)){this.revisions.delete(id);removed.push(id);}
    this.heap=null;return removed;
  }
}

/** Tables that keep their entries cross by difference: the changed ones, with copies of their bytes, and the ids that are gone. */
class SentTables {
  constructor(copies){this.copies=copies;this.held=new Map();this.next=null;this.entries=0;}
  /** Takes the kept tables out of `world`. */
  packet(world){
    const fields={};this.next=new Map();
    for(const field of TABLE_FIELDS){
      const table=world[field],step=lastStep(table);if(!step)continue;
      fields[field]=this.difference(field,table,step);
      delete world[field];
    }
    for(const [field,{ids}]of this.held)if(!this.next.has(field))this.copies.retire(field,ids);
    return this.next.size?{format:'world-tables-delta-v1',fields}:null;
  }
  difference(field,table,step){
    // A page that holds this generation needs nothing; the one before it, the last step; any other, the whole table.
    const held=this.held.get(field),same=held?.generation===step.generation,next=held?.generation===step.base;
    const changed=same?{}:next?step.changed:table,removed=next&&!same?step.removed:[],ids=same||next?held.ids:new Set();
    if(held&&ids!==held.ids)this.copies.retire(field,held.ids);
    this.copies.retire(field,removed);for(const id of removed)ids.delete(id);
    const entries=Object.entries(changed).map(([id,entry])=>[id,this.withCopies(field,id,entry)]);
    for(const [id]of entries)ids.add(id);this.entries+=entries.length;
    this.next.set(field,{generation:step.generation,ids});
    return {generation:step.generation,...(same||next?{base:held.generation}:{}),changed:Object.fromEntries(entries),removed};
  }
  // A changed table entry with each memory view it names copied into a buffer of its own.
  withCopies(field,id,entry){
    if(!entry.memory)return entry;
    const [first,second]=bufferIds(field,id);
    return {...entry,memory:second?{vertices:this.copied(first,entry.memory.vertices),indices:this.copied(second,entry.memory.indices)}:this.copied(first,entry.memory)};
  }
  copied(buffer_id,m){const revision=this.copies.copy(buffer_id,m);return {offset:0,byte_length:m.byte_length,buffer_id,revision};}
  commit(){this.held=this.next;}
  forget(){for(const [field,{ids}]of this.held)this.copies.retire(field,ids);this.held.clear();}
}

/**
 * The world's entities cross by difference: those that are other objects than in the last packet, and the list of ids when
 * it changed. Only a frozen entity is known by its object (entity-poses.mjs keeps the ones that did not change); any other
 * may have been written to and crosses every time.
 */
class SentEntities {
  constructor(){this.held=null;this.next=null;this.serial=0;this.sent=0;}
  /** Takes the entities out of `world`. */
  packet(world){
    const {entities}=world,held=this.held;this.next=null;
    if(!entities||typeof entities!=='object'||Array.isArray(entities))return null;
    const ids=Object.keys(entities),changed={};
    for(const id of ids){
      const entity=entities[id];
      if(held&&Object.isFrozen(entity)&&Object.hasOwn(held.entities,id)&&held.entities[id]===entity)continue;
      if(id==='__proto__')Object.defineProperty(changed,id,{value:entity,enumerable:true});else changed[id]=entity;this.sent++;
    }
    delete world.entities;this.next={generation:++this.serial,ids,entities};
    if(!held)return {format:'entities-delta-v1',generation:this.serial,changed};
    const same=ids.length===held.ids.length&&ids.every((id,index)=>id===held.ids[index]);
    return {format:'entities-delta-v1',generation:this.serial,base:held.generation,...(same?{}:{ids}),changed};
  }
  commit(){this.held=this.next;}
  forget(){this.held=null;}
}

export class InstanceTransfer {
  constructor(){
    this.copies=new Copies();this.tables=new SentTables(this.copies);this.entities=new SentEntities();this.inlineTrees=0;this.tree=null;
    this.images=new Generations('TRANSFER_UI_IMAGE_LIMIT');this.saves=new Generations('TRANSFER_SAVE_LIMIT');
    this.trees=new Generations('TRANSFER_UI_TREE_LIMIT');this.fields=new Generations('TRANSFER_WORLD_FIELD_LIMIT');
    this.kept=[this.images,this.saves,this.trees,this.fields];
  }
  /** What the page holds of the save and of the UI tree, or null. */
  get save(){return this.saves.held.get('')??null;}
  get ui(){return this.trees.held.get('')??null;}
  recycle(buffers=[]){this.copies.recycle(buffers);}
  reset(){this.copies.forget();for(const one of this.kept)one.forget();this.tables.forget();this.entities.forget();}
  encode(value,heap){
    const source=value?.world?value:value?.observation;
    if(!source?.world)return {value,updates:[],removed:[]};
    for(const one of this.kept)one.begin();
    this.copies.begin(heap);
    const save=this.savePacket(source),uiTree=this.treePacket(source.world),fields=this.fieldsPacket(source.world);
    // What crosses in a form of its own leaves a copy; the caller's observation stays whole.
    const snapshot={...source,world:{...source.world,instances3d:Object.fromEntries(Object.entries(source.world.instances3d??{}).map(([id,b])=>[id,{...b,memory:b.memory?{...b.memory}:undefined}]))}},{world}=snapshot;
    if(save)delete snapshot.save_payload;
    const particles=world.particles instanceof ParticleRows?{styles:world.particles.styles,rows:world.particles.rows}:null;
    if(particles)delete world.particles;
    if(uiTree)delete world.ui;
    for(const key of this.fields.next.keys())delete world[key];
    const images=this.imagesPacket(world);
    this.sendInstances(world.instances3d);
    const tables=this.tables.packet(world),entities=this.entities.packet(world);
    this.sendViews(world);
    const {updates}=this.copies,removed=this.copies.finish();
    for(const one of this.kept)one.commit();
    this.tables.commit();this.entities.commit();this.tree=uiTreePublication(source.world.ui)??null;
    if(!uiTree&&Object.hasOwn(world,'ui'))this.inlineTrees++;
    return {value:value.world?snapshot:{...value,observation:snapshot},updates,removed,...(particles?{particles}:{}),...(images?{ui_images:images}:{}),...(save?{save}:{}),...(uiTree?{ui_tree:uiTree}:{}),...(fields?{world_fields:fields}:{}),...(tables?{tables}:{}),...(entities?{entities}:{})};
  }
  savePacket(snapshot){
    if(!Object.hasOwn(snapshot,'save_payload'))return null;
    const publication=savePublication(snapshot),text=publication?.text??JSON.stringify(snapshot.save_payload);
    if(typeof text!=='string')throw Error('TRANSFER_SAVE_INVALID');
    const fresh=this.saves.take('',publication?.token??text),generation=this.saves.of('');
    return fresh?{format:'save-delta-v1',generation,json:text}:{format:'save-delta-v1',generation};
  }
  // Only privately decoded, bounded immutable definitions may bypass the
  // ordinary structured clone. Raw caller trees (including oversized Core
  // inline fallback) keep their complete original transport semantics.
  treePacket(world){
    const publication=uiTreePublication(world.ui);if(!publication)return null;
    const held=this.ui,fresh=this.trees.take('',publication.token),generation=this.trees.of(''),packet={format:'ui-tree-delta-v1',generation};
    if(!fresh)return packet;
    const difference=held&&uiTreeDifference(this.tree,publication);
    return difference?{...packet,base:held.generation,...difference}:{...packet,json:publication.text};
  }
  // Leased world fields cross as a generation; text only when it changed.
  fieldsPacket(world){
    const fields={};
    for(const key in world){
      const publication=worldFieldPublication(world[key]);if(!publication)continue;
      const fresh=this.fields.take(key,publication.token),generation=this.fields.of(key);
      fields[key]=fresh?{generation,json:publication.text}:{generation};
    }
    return this.fields.next.size?{format:'world-fields-delta-v1',fields}:null;
  }
  // The worker sends definitions only on changed immutable generations. The
  // main receiver attaches its own retained definitions to every snapshot.
  imagesPacket(world){
    const definitions=world.ui_image_batches??{},updates=[],active=[];
    if(typeof definitions!=='object'||Array.isArray(definitions)||Object.keys(definitions).length>256)throw Error('TRANSFER_UI_IMAGE_INVALID');
    for(const [id,definition]of Object.entries(definitions)){
      if(!validId(id)||!definition||typeof definition!=='object')throw Error('TRANSFER_UI_IMAGE_INVALID');
      const fresh=this.images.take(id,retainedImageGeneration(definition)??JSON.stringify(definition)),generation=this.images.of(id);
      if(fresh)updates.push({id,generation,definition});
      active.push({id,generation});
    }
    delete world.ui_image_batches;
    return active.length||this.images.held.size?{format:imageFormat,active,updates}:null;
  }
  sendInstances(batches){
    for(const [id,b] of Object.entries(batches)){
      if(!b.memory)continue;
      const m=b.memory,revision=this.copies.send(id,[b.asset,b.count,m.revision,m.byte_length].join('|'),m,4_000_000);
      b.memory={...m,offset:0,buffer_id:id,revision};
    }
  }
  // Revisioned presentation bytes (mesh vertices and indices, data texture
  // texels) cross as copies only when their entry's revision changes.
  sendViews(world){
    for(const [field,parts]of BYTE_FIELDS){
      const entries=world[field];
      if(!entries||typeof entries!=='object'||Array.isArray(entries))continue;
      const out={};
      for(const [id,entry]of Object.entries(entries)){
        if(!entry?.memory){out[id]=entry;continue;}
        out[id]={...entry,memory:parts?Object.fromEntries(parts.map(part=>[part,this.sentView(`${field}:${part}:${id}`,entry.revision,entry.memory[part])])):this.sentView(`${field}:${id}`,entry.revision,entry.memory)};
      }
      world[field]=out;
    }
  }
  sentView(buffer_id,revision,m){
    // What is drawn of a mesh has no revision: as a field, not a table, it crosses every time.
    const sent=this.copies.send(buffer_id,revision===undefined?null:`${revision}|${m?.byte_length}`,m);
    return {offset:0,byte_length:m.byte_length,buffer_id,revision:sent};
  }
  report(){
    const {images,saves,trees,fields,copies}=this;
    return {...copies.metrics,image_definition_updates:images.sent,image_unchanged_resources:images.unchanged,save_definition_updates:saves.sent,save_unchanged_publications:saves.unchanged,
      ui_definition_updates:trees.sent,ui_unchanged_publications:trees.unchanged,ui_inline_publications:this.inlineTrees,world_field_updates:fields.sent,world_field_unchanged:fields.unchanged,
      table_entry_updates:this.tables.entries,entity_updates:this.entities.sent,pooled_bytes:copies.poolBytes,pooled_buffers:copies.pool.length};
  }
}

// What each part of a packet leaves the page holding, given what it holds now. They only read: a packet that is refused
// changes nothing.
const onlyKeys=(value,keys)=>Object.keys(value).every(key=>keys.includes(key));
function readTables(wire,snapshot,held){
  const invalid=()=>{throw Error('TRANSFER_TABLES_INVALID');};
  if(!snapshot?.world||!onlyKeys(wire,['format','fields'])||wire.format!=='world-tables-delta-v1'||!wire.fields||typeof wire.fields!=='object')invalid();
  const next=new Map();
  for(const [field,part]of Object.entries(wire.fields)){
    if(!TABLE_FIELDS.includes(field)||Object.hasOwn(snapshot.world,field)||!Number.isSafeInteger(part?.generation)||!isDifference(part.changed,part.removed))invalid();
    const old=held.get(field),{generation,base}=part;
    if(base!==undefined&&old?.generation!==base)throw Error('TRANSFER_TABLES_MISSING');
    next.set(field,base===undefined?{generation,table:keepTable(part.changed),step:null}:{generation,table:old.table,step:part});
  }
  return next;
}
function readEntities(wire,snapshot,held){
  const {generation,base,changed}=wire,ids=wire.ids??(base===undefined?Object.keys(changed??{}):held?.ids);
  if(!snapshot?.world||Object.hasOwn(snapshot.world,'entities')||wire.format!=='entities-delta-v1'||!onlyKeys(wire,['format','generation','base','ids','changed'])
    ||!Number.isSafeInteger(generation)||!changed||typeof changed!=='object'||!Array.isArray(ids??[]))throw Error('TRANSFER_ENTITIES_INVALID');
  if(base!==undefined&&held?.generation!==base)throw Error('TRANSFER_ENTITIES_MISSING');
  const entities={};
  for(const id of ids??[]){
    const from=Object.hasOwn(changed,id)?changed:held?.entities;
    if(!from||!Object.hasOwn(from,id))throw Error('TRANSFER_ENTITIES_INVALID');
    if(id==='__proto__')Object.defineProperty(entities,id,{value:from[id],enumerable:true});else entities[id]=from[id];
  }
  return {generation,ids,entities:keepTable(Object.freeze(entities))};
}
function readFields(wire,snapshot,held){
  const invalid=()=>{throw Error('TRANSFER_WORLD_FIELD_INVALID');};
  if(!snapshot?.world||!wire||!onlyKeys(wire,['format','fields'])||wire.format!=='world-fields-delta-v1'||!wire.fields||typeof wire.fields!=='object'||Array.isArray(wire.fields))invalid();
  const next=new Map();
  for(const [key,field]of Object.entries(wire.fields)){
    if(!field||!onlyKeys(field,['generation','json'])||!validGeneration(field.generation)||Object.hasOwn(snapshot.world,key))invalid();
    const old=held.get(key);
    if(Object.hasOwn(field,'json')){
      if(typeof field.json!=='string'||(old?.generation===field.generation&&old.publication.text!==field.json))invalid();
      next.set(key,old?.generation===field.generation?old:{generation:field.generation,publication:createWorldFieldPublication(field.json)});
    }else if(old?.generation!==field.generation)throw Error('TRANSFER_WORLD_FIELD_MISSING');
    else next.set(key,old);
  }
  return next;
}
function readTree(ui,snapshot,held){
  if(!ui||!snapshot?.world||Object.hasOwn(snapshot.world,'ui')||!onlyKeys(ui,Object.hasOwn(ui,'base')?['format','generation','base','count','kept','changed']:['format','generation','json'])||ui.format!=='ui-tree-delta-v1'||!validGeneration(ui.generation))throw Error('TRANSFER_UI_TREE_INVALID');
  if(Object.hasOwn(ui,'base')){
    if(held?.generation!==ui.base)throw Error('TRANSFER_UI_TREE_MISSING');
    return {generation:ui.generation,publication:applyUiTreeDifference(held.publication,ui)};
  }
  const same=held?.generation===ui.generation;
  if(!Object.hasOwn(ui,'json')){if(!same)throw Error('TRANSFER_UI_TREE_MISSING');return held;}
  if(typeof ui.json!=='string'||(held&&Number(ui.generation)<Number(held.generation))||(same&&held.publication.text!==ui.json))throw Error('TRANSFER_UI_TREE_INVALID');
  return same?held:{generation:ui.generation,publication:createUiTreePublication(ui.json)};
}
function readSave(save,snapshot,held){
  if(!snapshot?.world||Object.hasOwn(snapshot,'save_payload')||!onlyKeys(save,['format','generation','json'])||save.format!=='save-delta-v1'||!validGeneration(save.generation))throw Error('TRANSFER_SAVE_INVALID');
  const same=held?.generation===save.generation;
  if(!Object.hasOwn(save,'json')){if(!same)throw Error('TRANSFER_SAVE_MISSING');return held;}
  if(typeof save.json!=='string'||(same&&held.publication.text!==save.json))throw Error('TRANSFER_SAVE_INVALID');
  return {generation:save.generation,publication:createSavePublication(save.json)};
}
function readImages(images,snapshot,held){
  if(!onlyKeys(images,['format','active','updates'])||images.format!==imageFormat||!Array.isArray(images.active)||!Array.isArray(images.updates)||images.active.length>256||images.updates.length>256)throw Error('TRANSFER_UI_IMAGE_INVALID');
  const candidates=new Map(held),updated=new Set(),next=new Map();
  for(const update of images.updates){
    if(!update||!onlyKeys(update,['id','generation','definition'])||!validId(update.id)||!validGeneration(update.generation)||updated.has(update.id)||!update.definition)throw Error('TRANSFER_UI_IMAGE_INVALID');
    updated.add(update.id);candidates.set(update.id,{generation:update.generation,definition:retainImageResource(update.definition)});
  }
  for(const active of images.active){
    if(!active||!onlyKeys(active,['id','generation']))throw Error('TRANSFER_UI_IMAGE_INVALID');
    const entry=candidates.get(active.id);
    if(!validId(active.id)||!validGeneration(active.generation)||next.has(active.id)||entry?.generation!==active.generation)throw Error('TRANSFER_UI_IMAGE_MISSING');
    next.set(active.id,entry);
  }
  if([...updated].some(id=>!next.has(id))||!snapshot?.world)throw Error('TRANSFER_UI_IMAGE_INVALID');
  return next;
}
/** A world with the retained image definitions, and none that came by themselves. */
function withImages(world,images){
  const next={...world};delete next.ui_image_batches;
  if(images.size)next.ui_image_batches=Object.freeze(Object.fromEntries([...images].map(([id,entry])=>[id,entry.definition])));
  return next;
}
export class InstanceReceiver {
  constructor(){this.buffers=new Map();this.recycled=[];this.images=new Map();this.save=null;this.ui=null;this.fields=new Map();this.tables=new Map();this.entities=null;}
  clear(){this.buffers.clear();this.recycled=[];this.images.clear();this.save=null;this.ui=null;this.fields.clear();this.tables.clear();this.entities=null;}
  accept(packet){
    const {value}=packet,source=value?.world?value:value?.observation,hasWorld=Boolean(source?.world),hasTree=Object.hasOwn(packet,'ui_tree');
    // A world ends what it does not name; a packet without one leaves everything held.
    const tables=packet.tables?readTables(packet.tables,source,this.tables):hasWorld?new Map():this.tables;
    const fields=packet.world_fields?readFields(packet.world_fields,source,this.fields):hasWorld?new Map():this.fields;
    const ui=hasTree?readTree(packet.ui_tree,source,this.ui):hasWorld?null:this.ui;
    const save=packet.save?readSave(packet.save,source,this.save):hasWorld?null:this.save;
    const images=packet.ui_images?readImages(packet.ui_images,source,this.images):hasWorld?new Map():this.images;
    const entities=packet.entities?readEntities(packet.entities,source,this.entities):hasWorld?null:this.entities;
    this.takeBuffers(packet);
    let snapshot=source;
    if(packet.ui_images)snapshot={...snapshot,world:withImages(snapshot.world,images)};
    if(hasTree)snapshot={...snapshot,world:{...snapshot.world,ui:ui.publication.value}};
    if(packet.save)snapshot=attachSavePublication({...snapshot},save.publication);
    // The structured clone is this receiver's fresh object; attach retained values in place.
    if(packet.world_fields)for(const [key,entry]of fields)snapshot.world[key]=entry.publication.value;
    if(packet.tables)for(const [field,entry]of tables){
      if(entry.step)advanceTable(entry.table,entry.step.changed,entry.step.removed);
      entry.step=null;snapshot.world[field]=entry.table;
    }
    if(packet.entities)snapshot.world.entities=entities.entities;
    if(packet.particles)placeParticles(snapshot.world,new ParticleRows(packet.particles.styles,packet.particles.rows));
    this.images=images;this.save=save;this.ui=ui;this.fields=fields;this.tables=tables;this.entities=entities;
    return snapshot===source?value:value.world?snapshot:{...value,observation:snapshot};
  }
  takeBuffers({removed,updates}){
    for(const id of removed??[]){const old=this.buffers.get(id);if(old)this.recycled.push(old);this.buffers.delete(id);}
    for(const {id,buffer}of updates??[]){const old=this.buffers.get(id);if(old)this.recycled.push(old);this.buffers.set(id,buffer);}
  }
  memory(batch){const b=this.buffers.get(batch.memory.buffer_id);if(!b)throw Error('TRANSFER_BATCH_MISSING');return b;}
  takeRecycled(){return this.recycled.splice(0);}
}
