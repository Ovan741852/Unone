// Which images the GPU keeps. One on screen stays, whatever it costs: the frame needs it. The only choice is how much
// memory to spend on images that are not on screen now and may be wanted again, so that is the only setting; when they
// take more, the ones unused longest go. docs/texture-cache.md says what to do about the rest.
const MAX_IDLE_BYTES=1073741824;
export const DEFAULT_TEXTURE_CACHE=Object.freeze({max_idle_bytes:64*1024*1024});
export function parseTextureCache(value) {
  if(value===undefined)return null;
  if(!value||typeof value!=='object'||Array.isArray(value))throw Error('TEXTURE_CACHE_INVALID: expected an object');
  const unknown=Object.keys(value).filter(key=>key!=='max_idle_bytes');
  if(unknown.length)throw Error(`TEXTURE_CACHE_INVALID: ${unknown.join(', ')}: the one setting is max_idle_bytes, what images that are not on screen may keep. Images on screen never count, so a limit that made room for them is not needed`);
  if(!Number.isSafeInteger(value.max_idle_bytes)||value.max_idle_bytes<0||value.max_idle_bytes>MAX_IDLE_BYTES)
    throw Error(`TEXTURE_CACHE_INVALID: max_idle_bytes must be an integer in 0..${MAX_IDLE_BYTES}`);
  return {max_idle_bytes:value.max_idle_bytes};
}
export function textureBytes(texture) {
  // A compressed upload is its block data; Three keeps it as mipmaps, its image only carries the size.
  if(texture?.isCompressedTexture)return (texture.mipmaps??[]).reduce((sum,level)=>sum+(level?.data?.byteLength??0),0);
  const image=texture?.image, width=image?.naturalWidth??image?.width??0,height=image?.naturalHeight??image?.height??0;
  return Math.ceil(width*height*4*(texture?.generateMipmaps?4/3:1));
}
// Another view of an image the GPU may already hold: its own sampling or UV transform, the same pixels. Texture.clone()
// marks the shared image as changed, so every new view would upload all of it again.
export function cloneTexture(texture) {
  const {source}=texture,{version}=source,view=texture.clone();
  source.version=version;return view;
}
// An image dropped and wanted again within this many frames was dropped too early.
const SOON=600,REMEMBERED=4096;
/**
 * The owners of GPU textures: world records (by id, through touch) and resources with a lifetime of their own (through
 * trackOwner). An owner is pinned while something on screen or prepared uses it; the others are idle, oldest first.
 */
export function createTextureCachePolicy(records,value,{dispose=texture=>texture?.dispose?.()}={}) {
  const authored=parseTextureCache(value),policy=Object.freeze(authored??{...DEFAULT_TEXTURE_CACHE});
  const owners=new Map(),activeLegacy=new Set(),dropped=new Map(),failed=new Set();
  let head=null,tail=null,frame=0,changes=0,evicted=0,releasedBytes=0,reloaded=0,reloadedBytes=0;
  function unlink(node){if(!node.linked)return;changes++;if(node.previous)node.previous.next=node.next;else head=node.next;if(node.next)node.next.previous=node.previous;else tail=node.previous;node.previous=node.next=null;node.linked=false;}
  function append(node){unlink(node);changes++;node.previous=tail;if(tail)tail.next=node;else head=node;tail=node;node.linked=true;}
  function size(node){const bytes=node.adapter.bytes();if(!Number.isFinite(bytes)||bytes<0)throw Error('TEXTURE_CACHE_OWNER_INVALID: bytes');return bytes;}
  function pin(node,pinned,preserveStamp=false){if(node.pinned===pinned)return;node.pinned=pinned;if(pinned)unlink(node);else{if(!preserveStamp)node.lastUsed=frame;append(node);}}
  function untrackOwner(key){const node=owners.get(key);if(!node)return false;owners.delete(key);activeLegacy.delete(key);unlink(node);return true;}
  function trackOwner(key,adapter){
    if(owners.has(key)||!adapter||typeof adapter.bytes!=='function'||typeof adapter.loading!=='function'||typeof adapter.retire!=='function')throw Error('TEXTURE_CACHE_OWNER_INVALID');
    if(adapter.assetId!==undefined&&typeof adapter.assetId!=='string')throw Error('TEXTURE_CACHE_OWNER_INVALID: assetId');
    const before=dropped.get(adapter.assetId);
    if(before){dropped.delete(adapter.assetId);if(frame-before.frame<=SOON){reloaded++;reloadedBytes+=before.bytes;}}
    owners.set(key,{key,adapter,pinned:true,lastUsed:frame,linked:false,previous:null,next:null,legacy:null});return key;
  }
  function retire(node,bytes=size(node)){if(!untrackOwner(node.key))return;releasedBytes+=bytes;evicted++;node.adapter.retire();}
  function drop(node,bytes=size(node)){
    const id=node.adapter.assetId;
    if(id!==undefined){dropped.delete(id);dropped.set(id,{frame,bytes});if(dropped.size>REMEMBERED)dropped.delete(dropped.keys().next().value);}
    retire(node,bytes);
  }
  function legacyDrop(id,entry){
    if(records.get(id)===entry)records.delete(id);entry.discarded=true;
    // Physical GPU and decoded-image ownership retire independently.
    try{dispose(entry.texture);}finally{entry.texture=null;const lease=entry.imageLease;entry.imageLease=null;lease?.release();}
  }
  function legacy(id,entry){
    let node=owners.get(id);
    if(node&&node.legacy!==entry){retire(node);node=null;}
    if(!node){trackOwner(id,{assetId:id,bytes:()=>textureBytes(entry.texture),loading:()=>entry.state==='loading',retire:()=>legacyDrop(id,entry)});node=owners.get(id);node.legacy=entry;}
    return node;
  }
  function idleBytes(){let bytes=0;for(let node=head;node;node=node.next)bytes+=size(node);return bytes;}
  // Retires idle owners, oldest first, until the predicate holds. A retirement callback may change the list, so the
  // walk starts over when the next owner is gone from it, and ondrop hears whether only this owner left.
  function reclaim(predicate,{eligible=()=>true,ondrop=()=>{}}={}){
    let node=head,failure,count=0;
    while(node&&!predicate()){const next=node.next,key=node.key;if(eligible(key)){const bytes=size(node),before=changes;try{drop(node,bytes);count++;}catch(error){failure??=error;}ondrop(bytes,changes===before+1);}node=next?(owners.get(next.key)===next&&next.linked?next:head):(owners.has(key)?null:head);}
    if(failure)throw failure;return count;
  }
  for(const [id,entry] of records){const node=legacy(id,entry);if(!entry.persistent)pin(node,false);}
  return {
    policy,policySource:authored?'authored':'default',get frame(){return frame;},trackOwner,untrackOwner,reclaim,
    touchOwner(key){const node=owners.get(key);if(!node)throw Error('TEXTURE_CACHE_OWNER_UNKNOWN');node.lastUsed=frame;if(!node.pinned)append(node);},
    pinOwner(key,pinned){if(typeof pinned!=='boolean')throw Error('TEXTURE_CACHE_OWNER_INVALID: pin');const node=owners.get(key);if(!node)throw Error('TEXTURE_CACHE_OWNER_UNKNOWN');pin(node,pinned);},
    begin(){frame++;for(const id of activeLegacy){const node=owners.get(id);if(node&&!node.legacy?.persistent){pin(node,false,true);if(node.legacy?.state==='error')failed.add(node);}}activeLegacy.clear();},
    touch(id,entry,{persistent=false}={}){const node=legacy(id,entry);entry.lastUsed=frame;if(persistent)entry.persistent=true;node.lastUsed=frame;pin(node,true);activeLegacy.add(id);},
    sweep(){
      // A record that failed to load holds nothing, so it never counts; let go of it so that its next use tries again.
      for(const node of [...failed]){if(!node.linked)failed.delete(node);else if(frame-node.lastUsed>=SOON){failed.delete(node);retire(node);}}
      let bytes=idleBytes();reclaim(()=>bytes<=policy.max_idle_bytes,{ondrop:(dropped,alone)=>{bytes=alone?bytes-dropped:idleBytes();}});
    },
    clear(){const retiring=[...owners.values()];owners.clear();activeLegacy.clear();dropped.clear();failed.clear();head=tail=null;let failure;
      for(const node of retiring){node.linked=false;node.previous=node.next=null;try{releasedBytes+=size(node);evicted++;node.adapter.retire();}catch(error){failure??=error;}}
      if(failure)throw failure;
    },
    owners(){return [...owners.values()].map(node=>({asset_id:node.adapter.assetId??null,bytes:size(node),in_use:node.pinned||node.lastUsed===frame}));},
    metrics(){let bytes=0,pinnedBytes=0,loading=0;for(const node of owners.values()){const n=size(node);bytes+=n;if(node.pinned)pinnedBytes+=n;if(node.adapter.loading())loading++;}
      return {enabled:true,entries:owners.size,decoded_texture_bytes_estimate:bytes,pinned_bytes_estimate:pinnedBytes,idle_bytes_estimate:bytes-pinnedBytes,loading,evicted,released_bytes_estimate:releasedBytes,
      reloaded,reloaded_bytes_estimate:reloadedBytes,
      scope:'Registered world and catalog-image UI GPU owners share this one policy. Active/prepared/persistent owners are protected; UI and sprite samplers remain distinct physical textures.',
      policy,policy_source:authored?'authored':'default',estimate_excludes:'driver allocation, encoded files, browser decode copies, glyph atlases, data textures and render targets'};},
  };
}
