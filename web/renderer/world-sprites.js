// The world's sprites: a mesh for each entity that shows one, whichever way its picture and its program are kept.
import {compareSpriteEntities} from '../shared/webgpu-snapshot.js';
import {syncSpriteCell,spriteDepth} from './sprite-cells.js';
import {createShaderMaterials} from './shader-materials.js';
import {createSpriteResourcePool} from './sprite-resources.js';
import {createSpritePresentation} from './sprite-presentation.js';
import {createSpriteBatcher} from './sprite-batches.js';

const UNSUPPORTED=Object.freeze({prepare(){throw Error('SPRITE_RESOURCE_BACKEND_UNSUPPORTED');},reset(){},takeUpdates(){return {resources:[],appearances:[]};}});

// Only gaining or losing a map changes a basic material's program (USE_MAP); swapping one ready texture for another
// is a uniform. Invalidating on every frame made three.js rebuild each sprite's program parameters and cache key.
export function setSpriteMap(material,map){if(Boolean(material.map)!==Boolean(map))material.needsUpdate=true;material.map=map;}

/**
 * On WebGL with decoded pictures and a catalog, a sprite's picture and material come from a pool that a game can fill
 * ahead (`managed`); everywhere else a sprite asks `assets` for its texture and is there once that is.
 */
export function createWorldSprites(THREE,renderer,{root,backend,assets,linkLoss,stager,getAssetCatalog,getImageAssets,budget,preparing}){
  const geometry=new THREE.PlaneGeometry(1,1),records=new Map();
  const materials=createShaderMaterials(THREE,renderer,backend,{linkLoss});

  function recordFor(entity){
    const id=String(entity.id);
    let record=records.get(id);
    if(record)return record;
    const material=new THREE.MeshBasicMaterial({transparent:true,opacity:1}),mesh=new THREE.Mesh(geometry,material);
    mesh.frustumCulled=false;
    record={mesh,material,assetId:null};
    records.set(id,record);root.add(mesh);
    return record;
  }

  function drawPlain(record,entity,world,specs=assets.specs()){
    record.material??=new THREE.MeshBasicMaterial({transparent:true,opacity:1});
    const {mesh,material}=record,sprite=entity.sprite,scale=entity.scale??{x:1,y:1};
    mesh.position.set(entity.transform.x,entity.transform.y,spriteDepth(sprite));material.opacity=sprite.opacity??1;
    mesh.scale.set((sprite.size?.x??1)*(scale.x??1),(sprite.size?.y??1)*(scale.y??1),1);
    mesh.rotation.z=entity.rotation??0;syncSpriteCell(record,sprite,geometry);
    const id=String(sprite.asset??''),texture=assets.texture(specs.get(id),'whileUsed'),ready=texture?.state==='ready';
    record.assetId=id;setSpriteMap(material,ready?texture.texture:null);
    mesh.material=materials.assign(entity,material,world);mesh.renderOrder=Number(sprite.layer??0);
    return mesh.visible=ready;
  }

  function remove(id,record){root.remove(record.mesh);record.material.dispose();record.cellGeometry?.dispose();records.delete(id);}

  function drawAllPlain(world,specs){
    const entities=world.entities??{},alive=new Set();
    for(const entity of Object.values(entities).filter(entity=>entity.sprite&&entity.sprite.visible!==false).sort(compareSpriteEntities)){
      drawPlain(recordFor(entity),entity,world,specs);
      alive.add(String(entity.id));
    }
    for(const [id,record]of records){
      if(alive.has(id))continue;
      record.mesh.visible=false;record.material.map=null;
      if(!entities[id]?.sprite)remove(id,record);
    }
    materials.retain(new Set([...alive].filter(id=>Boolean(entities[id]?.shader_material))));
  }

  let presentation=null;
  const pool=backend==='webgl'&&getImageAssets&&getAssetCatalog?createSpriteResourcePool({THREE,renderer,textureCache:assets.cache,
    getCatalog:getAssetCatalog,getImages:getImageAssets,budget,backend,linkLoss,stager,onReset:()=>presentation?.reset(),withPreparationTargets:preparing}):null;
  if(pool)presentation=createSpritePresentation({THREE,root,geometry,records,recordFor,resources:pool,legacy:drawPlain});
  const batches=pool&&renderer.capabilities.maxTextures>=8?createSpriteBatcher(THREE,root,records,geometry):null;

  return {
    managed:pool?.public??UNSUPPORTED,
    /** Whether a managed sprite is still on its way; a plain one that is makes `assets.missing` true. */
    draw(world,specs){
      if(!presentation){drawAllPlain(world,specs);return false;}
      const complete=presentation.draw(world);
      materials.retain(presentation.legacyEntities());
      return !complete;
    },
    // A batch hides the meshes it packs for this submission only. The presentation's own visibility comes back
    // afterwards, even when it throws, so a record the presentation did not touch this frame keeps its state.
    packed(camera,eligible,submit){
      try{batches?.draw(eligible,camera);submit();}
      finally{batches?.restore();}
    },
    submitted(sceneDrawn){presentation?.submitted(sceneDrawn);},
    ready:async()=>pool?.ready(),
    images:()=>pool?.images()??{loading:[],failed:[]},
    contextLost(retire){
      pool?.contextLost();batches?.clear();
      retire(geometry);
      for(const record of records.values()){retire(record.material);retire(record.cellGeometry);}
      materials.contextLost(retire);
    },
    contextRestored(){pool?.contextRestored();},
    clear(){
      batches?.clear();pool?.public.reset();
      materials.clear();
      for(const record of records.values()){record.mesh.material=record.material;record.material.map=null;record.material.needsUpdate=true;}
    },
    dispose(){
      pool?.dispose();batches?.clear();materials.dispose();
      for(const [id,record]of records)remove(id,record);
      geometry.dispose();
    },
    metrics:()=>({sprite_resources:pool?{...pool.metrics(),legacy_fallback_sprites:presentation.legacyEntities().size}:{supported:false},shader_materials:materials.count}),
  };
}
