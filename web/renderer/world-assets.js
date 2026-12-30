// What the parts of the world draw with, loaded once for all of them: pictures as textures, and mesh files.
import {createTextureCachePolicy} from './texture-cache-policy.js';
import {nameTexture} from './image-fit.js';
import {imageTexture} from './image-textures.js';
import {configureTexture} from './presentation3d.js';
import {meshGeometry,validateMesh} from './mesh.js';
import {assetCatalogSpecs} from '../shared/asset-encoding.js';

/**
 * A texture is {state: 'loading' | 'ready' | 'error', texture, error, promise}, a mesh {geometry, material, litMaterial, error, promise}.
 * Asking for one starts it; what is asked for on the next frames is the same one. `loadAssetUrl(asset)` gives a file's
 * address; `getImageAssets()` pictures that are decoded already, for all who draw them.
 */
export function createWorldAssets(THREE,{loadAssetUrl,getImageAssets,getAssetCatalog,getAssetManifest,textureCache:limits}){
  const textures=new Map(),meshes=new Map(),cache=createTextureCachePolicy(textures,limits);
  let missing=false;
  const files=()=>[...meshes.values(),...textures.values()];

  // The immutable picture stays leased across a lost context and is never closed here; its texture is this renderer's own.
  function fromPictures(pictures,id,record,persistent){
    textures.set(id,record);cache.touch(id,record,{persistent});
    const current=()=>!record.discarded&&textures.get(id)===record;
    const fail=error=>{if(current()){record.state='error';record.error=error;}};
    const attach=()=>{
      if(!current())return;
      const lease=record.imageLease;
      if(lease.state==='error')throw lease.error??Error('IMAGE_ASSET_FAILED: '+id);
      if(lease.state!=='ready'||!lease.image)throw Error('IMAGE_ASSET_NOT_READY: '+id);
      const texture=nameTexture(imageTexture(THREE,lease.image),id);
      try{record.texture=configureTexture(THREE,texture);}catch(error){texture.dispose();throw error;}
      record.state='ready';
    };
    try{
      const lease=record.imageLease=pictures.acquire(id);
      if(lease.state==='ready'){attach();record.promise=Promise.resolve();}
      else if(lease.state==='error'){fail(lease.error??Error('IMAGE_ASSET_FAILED: '+id));record.promise=lease.promise.catch(fail);}
      else record.promise=lease.promise.then(attach).catch(fail);
    }catch(error){fail(error);record.promise=Promise.resolve();}
    if(record.state!=='ready')missing=true;
  }

  function fromFile(asset,id,record,persistent){
    missing=true;
    record.promise=loadAssetUrl(asset)
      .then(url=>new Promise((resolve,reject)=>{new THREE.TextureLoader().load(url,resolve,undefined,reject);}))
      .then(texture=>{
        if(record.discarded||textures.get(id)!==record){texture.dispose();return;}
        record.texture=configureTexture(THREE,nameTexture(texture,id));
        record.state='ready';
      })
      .catch(error=>{record.state='error';record.error=error;});
    textures.set(id,record);cache.touch(id,record,{persistent});
  }

  // What every frame asks for again is kept `whileUsed`: while frames do, and for as long as the cache has room after that.
  // What a material holds on to is kept 'always', which is until `clear`; once asked for so, a texture stays so.
  function texture(asset,keep='always'){
    const id=String(asset?.id??''),persistent=keep!=='whileUsed',pictures=getImageAssets?.();
    if(!id||(!pictures&&typeof loadAssetUrl!=='function')){missing=true;return null;}
    const existing=textures.get(id);
    if(existing){if(existing.state!=='ready')missing=true;cache.touch(id,existing,{persistent});return existing;}
    const record={state:'loading',texture:null,error:null};
    if(pictures)fromPictures(pictures,id,record,persistent);else fromFile(asset,id,record,persistent);
    return record;
  }

  async function loadMesh(id,record,asset,specs){
    const gone=()=>record.discarded||meshes.get(id)!==record;
    const url=await loadAssetUrl(asset),response=await fetch(url);
    if(gone())return;
    if(!response.ok)throw new Error(`MESH_LOAD_FAILED: ${id} (${response.status})`);
    const raw=await response.json();
    if(gone())return;
    const data=validateMesh(raw),spec=specs.get(data.texture);
    if(spec?.kind!=='texture2d')throw new Error(`MESH_TEXTURE_MISSING: ${data.texture}`);
    const picture=texture(spec);
    if(!picture)throw new Error(`MESH_TEXTURE_LOADER_MISSING: ${data.texture}`);
    await picture.promise;
    if(gone())return;
    if(picture.error)throw picture.error;
    if(picture.discarded||!picture.texture)return;
    record.geometry=meshGeometry(THREE,data);
    record.material=new THREE.MeshBasicMaterial({map:picture.texture,side:THREE.DoubleSide,alphaTest:0.05});
    record.litMaterial=new THREE.MeshLambertMaterial({map:picture.texture,side:THREE.DoubleSide,alphaTest:0.05});
  }

  function mesh(id,specs){
    if(meshes.has(id))return meshes.get(id);
    const asset=specs.get(id);
    if(asset?.kind!=='mesh3d'||!asset.source.endsWith('.mesh.json'))throw new Error(`MESH_DECODER_UNAVAILABLE: ${id}`);
    const record={geometry:null,material:null,error:null};
    meshes.set(id,record);
    record.promise=loadMesh(id,record,asset,specs)
      .catch(error=>{if(!record.discarded&&meshes.get(id)===record)record.error=new Error(`${error.message} [/${asset.source}]`);});
    return record;
  }

  return {
    texture,mesh,
    // Whose textures are kept how long; the UI's and the sprites' are in it too.
    cache,
    /** The declared assets by id. */
    specs:getAssetCatalog
      // An explicit immutable catalog grant reuses one index across draws; callers that only
      // pass getAssetManifest keep the exact per-draw rebuild, so their in-place edits stay visible.
      ?()=>assetCatalogSpecs(getAssetCatalog())
      :()=>new Map((getAssetManifest?.()?.assets??[]).map(asset=>[String(asset.id),asset])),
    /** Starts a frame: from here on `missing` tells whether a texture was asked for that is not there. Of meshes their part tells. */
    begin(){missing=false;cache.begin();},
    get missing(){return missing;},
    /** Resolves when nothing asked for so far is on its way; `check` throws what failed. */
    settled:()=>Promise.all(files().map(record=>record.promise)),
    check(){for(const record of files())if(record.error)throw record.error;},
    images(){
      const loading=[],failed=[];
      for(const [id,record]of [...textures,...meshes]){
        if(record.error)failed.push({id,error:String(record.error.message??record.error)});
        else if(!record.texture&&!record.geometry)loading.push(id);
      }
      return {loading,failed};
    },
    contextLost(retire){
      for(const record of meshes.values()){retire(record.geometry);retire(record.material);retire(record.litMaterial);}
      for(const record of textures.values())retire(record.texture);
    },
    clear(){
      for(const record of meshes.values()){record.discarded=true;record.geometry?.dispose();record.material?.dispose();record.litMaterial?.dispose();}
      meshes.clear();
      cache.clear();
    },
    metrics:()=>({texture_cache:cache.metrics(),
      world_image_leases:{enabled:!!getImageAssets?.(),active:[...textures.values()].filter(record=>record.imageLease).length}}),
  };
}
