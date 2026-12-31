// The compact main-thread player wire changes no semantic WorldSnapshot fields.
// Its two memory views are valid only during synchronous publication admission.
// Visible sprites send a pose each; hidden ones ride in the metadata (`still`), which is
// parsed again only when the metadata revision changes.
import {keepTable,keepsEntries} from './world-tables.mjs';
const decoder=new TextDecoder('utf-8',{fatal:true});
// A pose: style index, x, y, rotation, scale x, scale y, sheet frame, painter order.
const format='entity-sprite-poses-memory-v2',valueCount=8,minSprites=64,maxEntities=16384,maxMetadata=16*1024*1024;
const object=value=>value!==null&&typeof value==='object'&&!Array.isArray(value);
const invalid=()=>{throw Error('ENTITY_TRANSPORT_INVALID');};
const revisionOf=value=>{if(value===undefined)return null;if(typeof value!=='string'||!/^[1-9][0-9]{0,19}$/.test(value))invalid();return value;};
// Per module: what the last admitted publication decoded. An unchanged revision
// reuses its metadata, the entity objects built from unchanged poses, and the
// whole entity map when the JSON remainder is the same retained object.
const reuse=new WeakMap();
function bytesOf(heap,view){
 if(!object(view)||!Number.isSafeInteger(view.offset)||view.offset<0||
    !Number.isSafeInteger(view.byte_length)||view.byte_length<=0||view.offset+view.byte_length>heap.byteLength)invalid();
 return heap.subarray(view.offset,view.offset+view.byte_length);
}
function readStyles(styles){
 if(!Array.isArray(styles)||styles.length===0||styles.length>maxEntities)invalid();
 for(const style of styles){
  const sprite=style?.sprite;
  if((style?.name!==undefined&&typeof style.name!=='string')||typeof sprite?.asset!=='string'||!object(sprite.size)||
     !Number.isFinite(sprite.size.x)||!Number.isFinite(sprite.size.y)||typeof sprite.visible!=='boolean'||!Number.isInteger(sprite.layer)||
     (sprite.sheet!==undefined&&(!object(sprite.sheet)||!Number.isInteger(sprite.sheet.columns)||!Number.isInteger(sprite.sheet.rows)))||
     (sprite.opacity!==undefined&&!(Number.isFinite(sprite.opacity)&&sprite.opacity>=0&&sprite.opacity<=1))||
     (sprite.flip_x!==undefined&&sprite.flip_x!==true)||sprite.frame!==undefined||sprite.order!==undefined)invalid();
  Object.freeze(sprite.size);
  if(sprite.sheet)Object.freeze(sprite.sheet);
  Object.freeze(sprite);
 }
 return styles;
}
function put(entities,id,entity){
 if(id==='__proto__')Object.defineProperty(entities,id,{value:entity,enumerable:true});
 else entities[id]=entity;
}
function sameEntry(a,b){return Object.is(a.x,b.x)&&Object.is(a.y,b.y);}
// One pose (style index and seven values) as an immutable entity, or the previous object when identical.
function poseEntity(id,styles,values,at,was){
 const index=values[at];
 if(!Number.isInteger(index)||index<0||index>=styles.length)invalid();
 const {name=id,sprite:style}=styles[index],x=values[at+1],y=values[at+2],rotation=values[at+3],sx=values[at+4],sy=values[at+5],frame=values[at+6],order=values[at+7];
 if(!Number.isFinite(x)||!Number.isFinite(y)||!Number.isFinite(rotation)||!Number.isFinite(sx)||!Number.isFinite(sy)
  ||!Number.isInteger(frame)||frame<0||frame>0xffffffff||!Number.isFinite(order))invalid();
 // Metadata is unchanged, so the same slot is the same id; keep its object when its pose is identical.
 if(was&&was.id===id&&was.style===style&&sameEntry(was.entity.transform,{x,y})&&Object.is(was.entity.rotation,rotation)
  &&sameEntry(was.entity.scale,{x:sx,y:sy})&&Object.is(was.frame,frame)&&Object.is(was.order,order))return was;
 // The JSON wire omits a zero frame and order; so does this one, sharing the style's sprite.
 // (Core skips -0 like 0.)
 const sprite=frame===0&&order===0?style:Object.freeze({...style,...(frame?{frame}:{}),...(order===0?{}:{order})});
 return {id,style,frame,order,entity:Object.freeze({id,name,transform:Object.freeze({x,y}),rotation,scale:Object.freeze({x:sx,y:sy}),
  transform3d:null,sprite,mesh3d:null,rigidbody:null})};
}
// Hidden sprites: [index into ids, [eight pose values]], in ascending index order.
function readStill(still,ids,styles){
 if(still===undefined)return new Map();
 if(!Array.isArray(still)||still.length>ids.length)invalid();
 const result=new Map();let last=-1;
 for(const entry of still){
  if(!Array.isArray(entry)||entry.length!==2||!Number.isInteger(entry[0])||entry[0]<=last||entry[0]>=ids.length
   ||!Array.isArray(entry[1])||entry[1].length!==valueCount)invalid();
  last=entry[0];
  const id=ids[last];if(typeof id!=='string')invalid();
  result.set(last,poseEntity(id,styles,entry[1],0,null));
 }
 return result;
}
function readPoses(heap,wire){
 if(wire.count===0){
  if(!object(wire.poses)||wire.poses.byte_length!==0)invalid();
  return new Float64Array(0);
 }
 const bytes=bytesOf(heap,wire.poses);
 if(bytes.byteOffset%8!==0||bytes.byteLength!==wire.count*valueCount*8)invalid();
 return new Float64Array(bytes.buffer,bytes.byteOffset,wire.count*valueCount);
}
function readMetadata(bytes){
 let meta;try{meta=JSON.parse(decoder.decode(bytes));}catch{invalid();}
 const ids=meta?.ids;
 if(!Array.isArray(ids)||ids.length>maxEntities)invalid();
 const styles=readStyles(meta.styles);
 return {ids,styles,still:readStill(meta.still,ids,styles)};
}
// The same poses and metadata: nothing in WASM memory needs reading again.
function readmit(previous,remainder,count){
 if(previous.ids.length!==Object.keys(remainder).length+count+previous.still.size)invalid();
 if(remainder===previous.remainder)return previous;
 const entities={};let packed=0;
 previous.ids.forEach((id,index)=>{
  if(Object.hasOwn(remainder,id)){put(entities,id,remainder[id]);return;}
  const entry=previous.still.get(index)??previous.packed[packed++];
  if(entry?.id!==id)invalid();put(entities,id,entry.entity);
 });
 if(packed!==count)invalid();
 return {...previous,remainder,entities:Object.freeze(entities)};
}
// Reads the poses, and the metadata unless `known` (the last publication) has the same.
function admit(heap,wire,remainder,known,mark){
 const poses=readPoses(heap,wire),metadata=bytesOf(heap,wire.metadata);
 if(metadata.byteLength>maxMetadata)invalid();
 const {ids,styles,still}=known??readMetadata(metadata);
 if(mark)mark('entity_poses/metadata_decode',undefined,{field:'entities',bytes:(known?0:metadata.byteLength)+poses.byteLength,changed:true});
 if(ids.length!==Object.keys(remainder).length+wire.count+still.size||wire.count+still.size<minSprites)invalid();
 const entities={},packed=new Array(wire.count);
 let i=0,k=0;
 ids.forEach((id,index)=>{
  if(typeof id!=='string'||Object.hasOwn(entities,id))invalid();
  let entity=remainder[id];
  if(!Object.hasOwn(remainder,id)){
   const hidden=still.get(index);
   if(hidden)entity=hidden.entity;
   else{
    if(i>=poses.length)invalid();
    const entry=poseEntity(id,styles,poses,i,known?.packed[k]);
    packed[k++]=entry;entity=entry.entity;
    i+=valueCount;
   }
  }else if(still.has(index))invalid();
  put(entities,id,entity);
 });
 if(i!==poses.length)invalid();
 return {revision:wire.revision,metadataRevision:wire.metadata_revision,count:wire.count,ids,styles,still,packed,remainder,entities:Object.freeze(entities)};
}
export function restoreEntityPoses(module,value,mark){
 const wire=value?.entity_poses;
 if(wire===undefined)return value;
 if(!object(value.world?.entities)||wire?.format!==format||!Number.isSafeInteger(wire.count)||wire.count<0||wire.count>maxEntities)invalid();
 const revision=revisionOf(wire.revision),metadataRevision=revisionOf(wire.metadata_revision);
 if((revision===null)!==(metadataRevision===null))invalid();
 const remainder=value.world.entities,previous=revision===null?undefined:reuse.get(module);
 let next;
 if(previous?.revision===revision&&previous.count===wire.count){
  next=readmit(previous,remainder,wire.count);
  if(mark)mark('entity_poses/metadata_decode',undefined,{field:'entities',bytes:0,changed:false});
 }else next=admit(module.HEAPU8,wire,remainder,previous?.metadataRevision===metadataRevision?previous:null,mark);
 // An entity that is the same object as in the last publication did not change.
 if(!keepsEntries(next.entities))keepTable(next.entities);
 value.world.entities=next.entities;delete value.entity_poses;
 if(revision===null)reuse.delete(module);
 else reuse.set(module,next);
 if(mark)mark('entity_poses/restore');
 return value;
}
