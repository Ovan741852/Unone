// The compact main-thread player wire changes no semantic WorldSnapshot fields.
// Its two memory views are valid only during synchronous publication admission.
const decoder=new TextDecoder('utf-8',{fatal:true});
const format='entity-sprite-poses-memory-v1',valueCount=6,maxEntities=16384,maxMetadata=16*1024*1024;
const object=value=>value!==null&&typeof value==='object'&&!Array.isArray(value);
const invalid=()=>{throw Error('ENTITY_TRANSPORT_INVALID');};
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
export function restoreEntityPoses(module,value,mark){
 const wire=value?.entity_poses;
 if(wire===undefined)return value;
 if(!object(value.world?.entities)||wire?.format!==format||!Number.isSafeInteger(wire.count)||wire.count<64||wire.count>maxEntities)invalid();
 const heap=module.HEAPU8,bytes=bytesOf(heap,wire.poses);
 if(bytes.byteOffset%8!==0||bytes.byteLength!==wire.count*valueCount*8)invalid();
 const poses=new Float64Array(bytes.buffer,bytes.byteOffset,wire.count*valueCount);
 const metadata=bytesOf(heap,wire.metadata);
 if(metadata.byteLength>maxMetadata)invalid();
 let meta;try{meta=JSON.parse(decoder.decode(metadata));}catch{invalid();}
 if(mark)mark('entity_poses/metadata_decode',undefined,{field:'entities',bytes:metadata.byteLength+bytes.byteLength,changed:true});
 const remainder=value.world.entities,ids=meta?.ids;
 if(!Array.isArray(ids)||ids.length>maxEntities||ids.length!==Object.keys(remainder).length+wire.count)invalid();
 const styles=readStyles(meta.styles),entities={};
 let i=0;
 for(const id of ids){
  if(typeof id!=='string'||Object.hasOwn(entities,id))invalid();
  let entity=remainder[id];
  if(!Object.hasOwn(remainder,id)){
   const index=poses[i];
   if(!Number.isInteger(index)||index<0||index>=styles.length||i>=poses.length)invalid();
   const {name=id,sprite}=styles[index],x=poses[i+1],y=poses[i+2],rotation=poses[i+3],sx=poses[i+4],sy=poses[i+5];
   if(!Number.isFinite(x)||!Number.isFinite(y)||!Number.isFinite(rotation)||!Number.isFinite(sx)||!Number.isFinite(sy))invalid();
   entity=Object.freeze({id,name,transform:Object.freeze({x,y}),rotation,scale:Object.freeze({x:sx,y:sy}),
      transform3d:null,sprite,mesh3d:null,rigidbody:null});
   i+=valueCount;
  }
  if(id==='__proto__')Object.defineProperty(entities,id,{value:entity,enumerable:true});
  else entities[id]=entity;
 }
 if(i!==poses.length)invalid();
 value.world.entities=Object.freeze(entities);
 delete value.entity_poses;
 if(mark)mark('entity_poses/restore');
 return value;
}
