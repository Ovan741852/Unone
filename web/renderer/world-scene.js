// The world in the three.js scene: each kind of thing in a snapshot has a part here that keeps its objects between frames.
// A new kind joins `parts` (a lost context), `sync` (every frame; the part's draw returns whether something of it is still on
// its way), `clear` and `metrics`; the player publishes only the fields of a world its render-world module lists.
import {createLighting} from './lighting.js';
import {createEnvironment} from './hdr.js';
import {createInstanceRenderer} from './instances3d.js';
import {createMeshEntityRenderer} from './mesh-entities.js';
import {createGeometry3DRenderer} from './geometry3d.js';
import {createFxRenderer} from './fx-renderer.js';
import {createDataTextures} from './data-textures.js';
import {createWorldCurvature} from './world-curvature.js';
import {createMeshCompiler} from './mesh-compile.js';
import {createWorldSprites} from './world-sprites.js';
import {createHeightfieldRenderer} from '../shared/heightfields.js';
import {IMAGE_STAGE_WORLD} from '../shared/image-staging.mjs';
import {particleLayers} from '../shared/particle-rows.mjs';
import {particlePlace,placesOf} from '../shared/picture-list.mjs';

// Data assets keep their packaged path (content/<source>), not an image encoding.
const packaged=asset=>typeof document==='undefined'?asset.source:new URL('content/'+asset.source,document.baseURI).href;

/** `createParticles` is the particle system's renderer, `sprites` what world-sprites.js takes besides what is known here. */
export function createWorldScene(THREE,renderer,{backend,view,assets,linkLoss,stager,sceneTextures=null,createParticles,memory,sprites:spriteOptions,loadDataAssetUrl=packaged,profile}){
  const {scene,root,world3d}=view,frameTexture=asset=>assets.texture(asset,'whileUsed');
  const lighting=createLighting(THREE,renderer,world3d);
  const instances=createInstanceRenderer(THREE,world3d,assets.mesh,memory,lighting);
  const meshEntities=createMeshEntityRenderer(THREE,world3d,assets.mesh,lighting);
  // Image particles share the sprite texture cache: a texture is drawn once it is ready.
  const particles=createParticles(THREE,world3d,{imageTexture:id=>{const record=frameTexture(assets.specs().get(id));return record?.state==='ready'?record.texture:null;}});
  const sprites=createWorldSprites(THREE,renderer,{root,backend,assets,linkLoss,stager,...spriteOptions});
  const heightfields=createHeightfieldRenderer(THREE,world3d,assets.texture,lighting);
  const curvature=createWorldCurvature(),dataTextures=createDataTextures(THREE,{memory}),compiler=createMeshCompiler(THREE,renderer,backend);
  const geometry3d=createGeometry3DRenderer(THREE,world3d,{textureFor:frameTexture,memory,curvature,dataTextures,sceneTextures,compileMesh:compiler.compile,
    uploadTexture:backend==='webgl'&&typeof renderer.initTexture==='function'?texture=>renderer.initTexture(texture):null,
    // A picture is staged as the world uploads one: rows turned over, alpha straight.
    stageTexture:stager?texture=>texture.isDataTexture||texture.isCompressedTexture||!texture.flipY||texture.premultiplyAlpha?null:stager.take(texture.source.data,IMAGE_STAGE_WORLD):null});
  // Timed effects (api.fx): drawn on the GPU from each piece's age.
  const fx=createFxRenderer(THREE,world3d,{textureFor:frameTexture,memory,compile:compiler.compile});
  const parts=[meshEntities,instances,particles,heightfields,geometry3d,fx,dataTextures];
  // Scene-level: Three's environment and background belong to the root scene. Made when a world first names one.
  let environment=null;

  /** Whether the environment map is still on its way. */
  function light(world,specs){
    lighting.apply(world.camera3d?world.lighting:null,world.camera3d);
    if(!world.lighting?.environment&&!environment)return false;
    environment??=createEnvironment(THREE,scene,loadDataAssetUrl);
    return environment.sync(world.camera3d?world.lighting?.environment:null,specs);
  }

  return {
    sprites,dataTextures,
    /**
     * Brings every part to this frame. Hiding the world (`visible`) leaves its sprites (docs/projected-geometry.md).
     * `whole`: everything of the world may be looked at, also what the core left out for its own camera.
     * Whether all of it is there; a texture that is not makes `assets.missing` true.
     */
    sync({world,visible,terrain,camera,specs,paced,whole}){
      const waiting=[sprites.draw(world,specs),light(world,specs),meshEntities.draw(world,visible,specs)];
      profile?.mark('scene_sync');
      heightfields.draw(visible?terrain:[],specs);
      dataTextures.sync(world.data_textures);
      const places=placesOf(world),shown=world.camera3d&&!whole?world.geometry3d_shown:null;
      waiting.push(geometry3d.draw(visible?world.geometry3d:{},world.geometry3d_placements,specs,world,paced,shown,places),
        fx.draw(visible?world:null,specs,places),instances.draw(visible?world.instances3d:{},specs));
      particles.draw(visible?particleLayers(world).particles:[],camera,particle=>particlePlace(world,particle),!world.camera3d);
      profile?.mark('subrenderer_prepare');
      return !waiting.some(Boolean);
    },
    /** The part of the drawing buffer the world is drawn in (view.area), for what is sized in pixels. */
    aim(world,area){
      curvature.prepare(scene,world.camera3d);
      if(!area)return;
      curvature.viewport(area.width,area.height);
      geometry3d.viewport(area.x,area.y,area.width,area.height);
    },
    /** `targets`: where the world is drawn, null for the canvas; both, where the game can turn post-processing on and off. */
    prepareMeshPrograms(world,targets){
      compiler.drawsTo(...targets);
      if(!compiler.inBackground)return;
      geometry3d.prepare(world,targets.length>1?'both':targets[0]?'post':'canvas');fx.prepare();
    },
    ready:()=>sprites.ready(),
    images(){
      const {loading,failed}=sprites.images();
      return {loading:environment?.loading?[...loading,'lighting.environment']:loading,failed};
    },
    contextLost(retire){sprites.contextLost(retire);for(const part of parts)part.contextLost(retire);},
    clear(){
      sprites.clear();
      instances.clear();heightfields.clear();geometry3d.clear();fx.clear();dataTextures.clear();meshEntities.clear();
    },
    /** The end, together with `clear`: this lets go of what stays through one. */
    dispose(){particles.dispose();sprites.dispose();dataTextures.dispose();lighting.dispose();environment?.dispose();},
    metrics:()=>({...sprites.metrics(),instances:instances.count,...instances.metrics(),mesh_entities:meshEntities.count,mesh_entity_batches:meshEntities.batches,
      ...heightfields.metrics(),...geometry3d.metrics(),...fx.metrics(),...dataTextures.metrics(),curvature:curvature.curvature,
      particles:particles.count,particle_pool:particles.metrics(),particle_batches:particles.debugBatches}),
  };
}
