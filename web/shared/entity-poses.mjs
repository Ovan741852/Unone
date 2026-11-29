// The compact main-thread player wire changes no semantic WorldSnapshot fields.
// Its two memory views are valid only during synchronous publication admission.
const decoder=new TextDecoder('utf-8',{fatal:true});
const format='entity-sprite-poses-memory-v1',valueCount=6,maxEntities=16384,maxMetadata=16*1024*1024;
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
     (sprite.sheet!==undefined&&(!object(sprite.sheet)||!Number.isInteger(sprite.sheet.columns)||!Number.isInteger(sprite.sheet.rows))))invalid();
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
export function restoreEntityPoses(module,value,mark){
 const wire=value?.entity_poses;
 if(wire===undefined)return value;
 if(!object(value.world?.entities)||wire?.format!==format||!Number.isSafeInteger(wire.count)||wire.count<64||wire.count>maxEntities)invalid();
 const revision=revisionOf(wire.revision),metadataRevision=revisionOf(wire.metadata_revision);
 if((revision===null)!==(metadataRevision===null))invalid();
 const remainder=value.world.entities,previous=revision===null?null:reuse.get(module);
 const remainderCount=Object.keys(remainder).length;
 if(previous&&previous.revision===revision&&previous.count===wire.count){
  // The same poses and metadata: nothing in WASM memory needs reading again.
  if(previous.ids.length!==remainderCount+wire.count)invalid();
  let entities=previous.entities;
  if(remainder!==previous.remainder){
   entities={};let packed=0;
   for(const id of previous.ids){
    if(Object.hasOwn(remainder,id))put(entities,id,remainder[id]);
    else{const entity=previous.packed[packed++];if(entity?.id!==id)invalid();put(entities,id,entity);}
   }
   if(packed!==wire.count)invalid();
   entities=Object.freeze(entities);
  }
  if(mark)mark('entity_poses/metadata_decode',undefined,{field:'entities',bytes:0,changed:false});
  value.world.entities=entities;delete value.entity_poses;
  reuse.set(module,{...previous,remainder,entities});
  if(mark)mark('entity_poses/restore');
  return value;
 }
 const heap=module.HEAPU8,bytes=bytesOf(heap,wire.poses);
 if(bytes.byteOffset%8!==0||bytes.byteLength!==wire.count*valueCount*8)invalid();
 const poses=new Float64Array(bytes.buffer,bytes.byteOffset,wire.count*valueCount);
 const metadata=bytesOf(heap,wire.metadata);
 if(metadata.byteLength>maxMetadata)invalid();
 const sameMetadata=previous!==null&&previous!==undefined&&previous.metadataRevision===metadataRevision;
 let ids,styles;
 if(sameMetadata)({ids,styles}=previous);
 else{
  let meta;try{meta=JSON.parse(decoder.decode(metadata));}catch{invalid();}
  ids=meta?.ids;
  if(!Array.isArray(ids)||ids.length>maxEntities)invalid();
  styles=readStyles(meta.styles);
 }
 if(mark)mark('entity_poses/metadata_decode',undefined,{field:'entities',bytes:(sameMetadata?0:metadata.byteLength)+bytes.byteLength,changed:true});
 if(ids.length!==remainderCount+wire.count)invalid();
 const entities={},packed=new Array(wire.count),old=sameMetadata?previous:null;
 let i=0,k=0;
 for(const id of ids){
  if(typeof id!=='string'||Object.hasOwn(entities,id))invalid();
  let entity=remainder[id];
  if(!Object.hasOwn(remainder,id)){
   if(i>=poses.length)invalid();
   const index=poses[i];
   if(!Number.isInteger(index)||index<0||index>=styles.length)invalid();
   const {name=id,sprite}=styles[index],x=poses[i+1],y=poses[i+2],rotation=poses[i+3],sx=poses[i+4],sy=poses[i+5];
   if(!Number.isFinite(x)||!Number.isFinite(y)||!Number.isFinite(rotation)||!Number.isFinite(sx)||!Number.isFinite(sy))invalid();
   const was=old?.packed[k];
   // Metadata is unchanged, so the same slot is the same id; keep its object when its pose is identical.
   if(was&&was.id===id&&was.sprite===sprite&&sameEntry(was.transform,{x,y})&&Object.is(was.rotation,rotation)&&sameEntry(was.scale,{x:sx,y:sy}))entity=was;
   else entity=Object.freeze({id,name,transform:Object.freeze({x,y}),rotation,scale:Object.freeze({x:sx,y:sy}),
      transform3d:null,sprite,mesh3d:null,rigidbody:null});
   packed[k++]=entity;
   i+=valueCount;
  }
  put(entities,id,entity);
 }
 if(i!==poses.length)invalid();
 value.world.entities=Object.freeze(entities);
 delete value.entity_poses;
 if(revision===null)reuse.delete(module);
 else reuse.set(module,{revision,metadataRevision,count:wire.count,ids,styles,packed,remainder,entities:value.world.entities});
 if(mark)mark('entity_poses/restore');
 return value;
}
