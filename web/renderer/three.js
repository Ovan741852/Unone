import {isSuspectedContextLoss} from './link-loss.js';
import {parseTextureCache} from './texture-cache-policy.js';
import {createImageFit} from './image-fit.js';
import { createParticleRenderer } from "./particles.js?build=particle-fx-v1";
import {createBloom,normalizePostProcessing} from './bloom.js';
import {createSceneTextures} from './scene-textures.js';
import {createEffects} from './effekseer.js';
import {createGpuUi} from './ui-gpu.js';
import {createParticleOverlay} from './particle-overlay.js';
import {createUiImageBatchPrefix} from './ui-image-batch-prefix.js';
import {parseSpriteResourceBudget} from './sprite-resources.js';
import {assertProjectedBackend} from './projected.js';
import {createProjectedOutput} from './projected-output.js';
import {parseProjectedRaster,assertRasterBackend,assertRasterSnapshot} from './projected-raster-policy.js';
import {parseFrameProfile,assertFrameOptions} from './projected-frame-policy.js';
import {createSurfaceRenderer,webglDesynchronizedMetrics} from './open-surface.js';
import {choosesWebGpu,openThree,resetForNextRenderer,releaseContext} from './open-three.js';
import {createView} from './view.js';
import {createWorldAssets} from './world-assets.js';
import {createWorldScene} from './world-scene.js';
import {createRenderPasses} from './render-passes.js';
import {createRasterState} from './raster-state.js';
import {createPresentationHooks} from './presentation-hooks.js';
import {installContextClearRecovery} from './renderer-clear-lifecycle.js';
import {worldOf} from '../shared/webgpu-snapshot.js';
import {heightfieldEntries} from '../shared/heightfields.js';
import {particleLayers} from '../shared/particle-rows.mjs';
import {createImageStager,probeImageStage} from '../shared/image-staging.mjs';
import {DRAW_COMPLETED,DRAW_SKIPPED} from '../shared/player-completion.mjs';
import {normalizeAntialias,normalizeWebglDesynchronized} from '../shared/renderer-selection.mjs';

const NO_IMAGES={loading:[],failed:[]};
// How small a 3D world of a game that says nothing about it may become while the GPU cannot keep up.
const UNSAID_LEAST=.625;

// What a caller asked for, refused here where it cannot be had: before the canvas is touched.
function readOptions(options){
  parseTextureCache(options.textureCache);
  parseSpriteResourceBudget(options.spriteResourceBudget);
  if(options.getImageAssets!==undefined&&typeof options.getImageAssets!=='function')throw Error('IMAGE_ASSET_PROVIDER_INVALID: getImageAssets must be a function');
  if(options.getAssetCatalog!==undefined&&typeof options.getAssetCatalog!=='function')throw Error('ASSET_CATALOG_PROVIDER_INVALID: getAssetCatalog must be a function');
  const antialias=normalizeAntialias(options.antialias),desynchronized=normalizeWebglDesynchronized(options.webglDesynchronized);
  const raster=parseProjectedRaster(options.projectedRaster),material=parseFrameProfile(options.projectedMaterialProfile);
  const webgpu=choosesWebGpu(options.kind,normalizePostProcessing(options.postprocessing)),backend=webgpu?'webgpu':'webgl';
  assertRasterBackend(raster,backend);
  assertFrameOptions(material,{backend,raster:raster.requested,antialias,bloom:options.bloom??false,ao:options.ao??false});
  return {webgpu,antialias,desynchronized,raster,checked:raster.requested==='upper_left_checked',material};
}

function frameShape(frame){
  let bytes=0;for(const d of frame.draws)bytes+=d.vertex_count*40+d.index_count*4;
  return {frame_revision:String(frame.revision),frame_draws:frame.draws.length,frame_geometry_bytes:bytes};
}

// Opt-in profiling: resource counters copied at each draw scope entry/exit by the player profiler.
function provideCounters(profiler,{renderer,projected,assets,raster}){
  if(projected.drawMetrics)profiler.provide('frame_resources',projected.drawMetrics);
  profiler.provide('frame_decoder',projected.decoderMetrics);
  profiler.provide('texture_cache',()=>{const m=assets.cache.metrics();return {entries:m.entries,loading:m.loading,evicted:m.evicted,reloaded:m.reloaded,decoded_texture_bytes_estimate:m.decoded_texture_bytes_estimate};});
  profiler.provide('gl',()=>({calls:renderer.info.render.calls,triangles:renderer.info.render.triangles,geometries:renderer.info.memory.geometries,textures:renderer.info.memory.textures}),'after');
  profiler.provide('raster',raster.counters,'after');
}

// Bloom and ambient occlusion as the host switches them; checked raster keeps both off.
function createPostSwitches(bloom,options,{checked,fallback}){
  // A canvas the browser only gave as a fallback starts without bloom; explicit render pipelines and checked raster keep what they ask for.
  const post={bloom:fallback&&!checked?false:(options.bloom??false),ao:options.ao??false,postprocessing:options.postprocessing};
  bloom?.setEnabled(post.bloom);bloom?.setAO(post.ao);
  return {post,
    setBloom(enabled){if(checked&&enabled)throw Error('PROJECTED_RASTER_PROFILE_UNSUPPORTED: Bloom must stay off');post.bloom=enabled;bloom?.setEnabled(enabled);},
    setAO(enabled){if(checked&&enabled)throw Error('PROJECTED_RASTER_PROFILE_UNSUPPORTED: AO must stay off');post.ao=enabled;bloom?.setAO(enabled);},
  };
}

// What is drawn into a frame after its world: the render pipeline's ui stage, then particles over the UI, the frame's
// last pass, drawn by the host after its UI (drawOverlay). None of it is drawn until this frame's world is there.
function createOverWorld(THREE,renderer,{available,...lent},{webgl,batched,uiTextAtlasSize,dataTextures}){
  let worldSubmitted=false;
  const shared={...lent,available:()=>worldSubmitted&&available()};
  const batches=createUiImageBatchPrefix(THREE,renderer,{enabled:batched});
  const ui=webgl?createGpuUi(THREE,renderer,{...shared,uiTextAtlasSize,dataTextures}):null;
  const particles=webgl?createParticleOverlay(THREE,renderer,shared):null;
  return {batches,ui,particles,
    begin(){worldSubmitted=false;},
    worldSubmitted(){worldSubmitted=true;},
    drawParticles(snapshot,options){
      const world=snapshot?.world??snapshot;
      if(particles)return particles.draw(world,options);
      if(particleLayers(world).overlay)throw Error('PARTICLE_OVERLAY_BACKEND_UNSUPPORTED: particles over the UI need the official WebGL renderer');
      return {skipped:false,particles:0};
    },
    contextLost(){ui?.contextLost();particles?.contextLost();},
    clear(){batches.clear();ui?.clear();particles?.clear();},
    dispose(){batches.dispose();ui?.dispose();particles?.dispose();},
  };
}

function reportImageFit(imageFit,cache){
  const m=cache.metrics();
  return imageFit.report(cache.owners(),{max_idle_bytes:m.policy.max_idle_bytes,in_use_bytes_estimate:m.pinned_bytes_estimate,idle_bytes_estimate:m.idle_bytes_estimate,entries:m.entries,evicted:m.evicted,reloaded:m.reloaded,reloaded_bytes_estimate:m.reloaded_bytes_estimate});
}

// Opens the graphics device and every part that draws with it, and ends them together: when the browser takes the context
// away, when the scene's pictures go, and for good.
async function openParts(canvas,options,wanted){
  const {THREE,renderer,backend,fallback,desynchronized}=await openThree(canvas,{webgpu:wanted.webgpu,kind:options.kind,antialias:wanted.antialias,
    desynchronized:wanted.desynchronized,threeModuleUrl:options.threeModuleUrl,surface:options.surface});
  const webgl=backend==='webgl';
  renderer.info.autoReset=false;
  const clearRecovery=webgl?installContextClearRecovery(THREE,renderer,canvas):null;
  const bloom=webgl?createBloom(THREE,renderer,options.postprocessing):null,sceneTextures=webgl?createSceneTextures(THREE,renderer):null;
  const {post,setBloom,setAO}=createPostSwitches(bloom,options,{checked:wanted.checked,fallback});
  const passes=createRenderPasses(THREE,renderer,options.renderPasses??{});
  const effects=await createEffects(renderer.getContext?.(),options.getAssetManifest?.()?.assets??[],options.loadAssetUrl);

  // Explicit opt-in player profiling only (options.profiler); null keeps every site a single branch.
  const profile=options.profiler?.renderer??null;
  const view=createView(THREE,renderer,canvas),assets=createWorldAssets(THREE,options);
  const projected=createProjectedOutput(THREE,renderer,{textureFor:assets.texture,raster:wanted.raster.requested,material:wanted.material});
  const raster=createRasterState(THREE,renderer,canvas,{policy:wanted.raster,surface:{antialias:wanted.antialias,fallback,clearRecovery},projected,post,profile,
    onState:options.onRasterState,onLost:contextLost,
    onRestoring(){projected.contextRestored();over.batches.clear();},
    onRestored(){worldScene.sprites.contextRestored();options.onSurfaceChange?.(true);}});
  // Pictures on their way to the GPU, decoded off this thread.
  const stager=webgl&&typeof renderer.initTexture==='function'&&options.getImageAssets?createImageStager({maxSize:renderer.capabilities?.maxTextureSize,probe:()=>probeImageStage(renderer.getContext())}):null;
  const worldScene=createWorldScene(THREE,renderer,{backend,view,assets,linkLoss:raster.linkLoss,stager,sceneTextures,createParticles:createParticleRenderer,
    memory:options.instanceMemory,loadDataAssetUrl:options.loadDataAssetUrl,profile,
    sprites:{getAssetCatalog:options.getAssetCatalog,getImageAssets:options.getImageAssets,budget:options.spriteResourceBudget,
      preparing:compile=>bloom?bloom.withWorldPreparationTargets(compile):compile()}});
  const imageFit=createImageFit(THREE);
  const over=createOverWorld(THREE,renderer,{available:raster.available,textureCache:assets.cache,imageFit,stager,getImageAssets:options.getImageAssets,getAssetCatalog:options.getAssetCatalog},
    {webgl,batched:webgl&&!wanted.checked&&!wanted.material,uiTextAtlasSize:options.uiTextAtlasSize,dataTextures:worldScene.dataTextures});
  const hooks=createPresentationHooks({THREE,scene:view.scene,renderer,backend,root:view.root,camera:view.camera,camera3d:view.camera3d});
  if(typeof options.beforeRender==='function')hooks.attach({beforeRender:options.beforeRender});
  if(options.profiler)provideCounters(options.profiler,{renderer,projected,assets,raster});

  // Three replaces its WebGL managers on restore. Their listeners are detached while the old context is lost, keeping CPU
  // arrays, images and owners. Only explicit engine resources participate; presentation hooks own theirs.
  function contextLost(){
    options.onSurfaceChange?.(false);
    const seen=new Set(),retire=value=>{if(value&&!seen.has(value)){seen.add(value);value.dispose();}};
    worldScene.contextLost(retire);assets.contextLost(retire);bloom?.contextLost(retire);sceneTextures?.contextLost(retire);
    over.contextLost();
    projected.contextLost();over.batches.clear();
  }

  function clearTextures(){
    if(projected.frames)raster.startup?.invalidate();
    projected.clear();over.clear();
    worldScene.clear();assets.clear();
  }

  function dispose(keepSurface){
    raster.dispose();projected.dispose();clearRecovery?.dispose();
    over.dispose();stager?.close();
    hooks.dispose();
    passes.dispose();bloom?.dispose();sceneTextures?.dispose();
    worldScene.dispose();clearTextures();
    if(keepSurface&&webgl)resetForNextRenderer(renderer);
    renderer.dispose?.();
  }

  return {THREE,renderer,backend,webgl,desynchronized,bloom,sceneTextures,setBloom,setAO,passes,effects,profile,view,assets,projected,raster,stager,worldScene,imageFit,over,hooks,
    clearTextures,dispose};
}

// The order of a frame: what one draw does with the parts, and what it answers when a part is not there yet.
function createFrame({renderer,backend,webgl,bloom,sceneTextures,passes,effects,profile,view,assets,projected,raster,worldScene,imageFit,over,hooks},options,wanted){
  const finish=(outcome,result)=>{profile?.outcome(outcome);return result;};
  const unavailable=()=>finish('skipped_raster_unavailable',DRAW_SKIPPED.raster_unavailable);

  // A whole frame of other content takes back the proof that the last one is on the canvas, also when it cannot be drawn now.
  function readFrame(snapshot){
    assertProjectedBackend(snapshot,backend);
    assertRasterSnapshot(wanted.raster,snapshot);
    profile?.mark('snapshot_policy');
    const frame=projected.decode(snapshot);
    profile?.mark('frame_decode_validate');if(profile&&frame)profile.attach(()=>frameShape(frame));
    if(projected.adopt(frame))raster.startup?.invalidate();
    profile?.mark('frame_identity');
  }

  function readWorld(snapshot){
    const entries=projected.entries(snapshot),world=snapshot?.world??snapshot,visible=world?.projected_world_visible!==false;
    const terrain=heightfieldEntries(snapshot);
    if(visible&&terrain.length&&!world?.camera3d)throw new Error('HEIGHTFIELD_CAMERA3D_REQUIRED');
    profile?.mark('legacy_projected_terrain_validate');
    return {entries,visible,terrain};
  }

  // `overlaid`: projected batches composite after the world, so they cannot follow an active post-processing pass.
  function pipelineOf(world,overlaid){
    const pipeline=world.render_pipeline?passes.frame(world.render_pipeline):null;
    if(overlaid&&bloom?.active(pipeline))throw Error('PROJECTED_POSTPROCESSING_UNSUPPORTED: disable Bloom or hide normal world3D');
    if(pipeline&&!bloom)throw Error('RENDER_PIPELINE_BACKEND_UNSUPPORTED: render_pipeline needs the official WebGL renderer');
    return pipeline;
  }

  // How large the world is drawn, of the canvas. Projected batches need its depth at full size, and a rectangle has a share already.
  function shareOf(world,pipeline,overlaid){
    if(!bloom||!world.camera3d||world.camera3d.rect||overlaid)return 1;
    // A game's own scale leaves every point a pixel: a phone's two to a point can do with fewer, a monitor's one cannot.
    const most=Math.max(pipeline?.scale??1,Math.min(1,1/(renderer.getPixelRatio?.()??1)));
    // A checked raster is compared dot by dot.
    return bloom.paced(wanted.checked?most:Math.min(pipeline?.least??UNSAID_LEAST,most),most);
  }

  function submitWorld(world,camera,visible,pipeline,share){
    const rect=world.camera3d?.rect,area=view.area(rect,share),read=Boolean(sceneTextures?.wanted);
    worldScene.aim(world,area);
    if(visible&&area)imageFit.world(view.scene,camera,area.width,area.height);
    const overlay=visible&&effects?()=>{effects.draw(world,camera);renderer.resetState();}:null;
    const plain=()=>{renderer.render(view.scene,camera);overlay?.();};
    worldScene.sprites.packed(camera,!world.camera3d&&!hooks.any&&(!pipeline||pipeline.scene),()=>{
      if(rect){
        if(bloom?.active(pipeline)||pipeline&&!pipeline.scene)throw Error('CAMERA_RECT_UNSUPPORTED: a camera rect cannot combine with bloom, tone mapping or render pipeline passes yet');
        view.drawInRect(rect,plain);
      }
      else if(bloom)bloom.draw(view.scene,camera,overlay,pipeline,world.camera3d?view.lookFrom:null,share,read);
      else plain();
    });
    over.worldSubmitted();
    const output=rect?null:bloom?.worldTarget(pipeline,share,read)??null;
    worldScene.prepareMeshPrograms(world,pipeline&&bloom?[output?null:bloom.postTarget,output]:[output]);
  }

  function draw(snapshot,drawOptions={}){
    over.begin();assets.begin();
    readFrame(snapshot);
    if(!raster.available())return unavailable();
    const {entries,visible,terrain}=readWorld(snapshot);
    hooks.run(snapshot,drawOptions.dt);
    profile?.mark('presentation_hooks');
    // A hook is a host's code: the context may be gone after it, and the world another one.
    if(!raster.available())return unavailable();
    renderer.info.reset();
    const world=worldOf(snapshot);
    view.resize(world);
    assertRasterSnapshot(wanted.raster,snapshot);
    if(wanted.checked&&!raster.validate())return finish('skipped_raster_validation',DRAW_SKIPPED.raster_validation);
    projected.assertNoGpuError('official.post-validation');
    profile?.mark('resize_raster_validate');
    const specs=assets.specs(),camera=view.look(world);
    if(profile)profile.attach(()=>({asset_index:specs instanceof Map?'legacy_rebuild':'catalog',asset_index_size:specs.size,...(options.getAssetCatalog?{asset_catalog_generation:options.getAssetCatalog().generation}:{})}));
    // What the core left out it left out for its own camera and a picture of its shape: a host's hook may look with
    // another, and a page may be wider for a moment.
    const whole=hooks.any||!(view.aspect()<=world.geometry3d_shown_aspect*1.005);
    const complete=worldScene.sync({world,visible,terrain,camera,specs,paced:drawOptions.paced!==false,whole});
    projected.prepare(entries,specs);
    assets.cache.sweep();
    profile?.mark('projected_prepare_texture_sweep');
    const prepared=projected.prepareFrame(specs);
    if(projected.frames)profile?.mark('frame_resource_prepare');
    if(!prepared)return finish('pending_frame_resources',DRAW_SKIPPED.frame_resources_pending);
    projected.assertNoGpuError('official.prepare');
    const overlaid=entries.length>0&&visible,pipeline=pipelineOf(world,overlaid);
    submitWorld(world,camera,visible,pipeline,shareOf(world,pipeline,overlaid));
    projected.assertNoGpuError('official.ordinary-render');
    profile?.mark('ordinary_render_submit');
    if(projected.frames||!pipeline||pipeline.projected){
      const passed=projected.draw(camera,entries,!visible);
      profile?.mark(projected.frames?'frame_pass_submit':'projected_pass_submit');
      if(!passed)return finish('incomplete_frame_pass',DRAW_SKIPPED.frame_pass_incomplete);
    }
    if(!raster.available()){raster.startup?.invalidate();return unavailable();}
    // The last built-in pass writes a solid picture itself; a game's own pass may write anything.
    if(webgl&&(!bloom?.active(pipeline)||pipeline?.extensions?.length))view.solid();
    if(!complete||assets.missing)return finish('pending_world_assets',DRAW_SKIPPED.world_assets_pending);
    worldScene.sprites.submitted(!pipeline||pipeline.scene);
    raster.startup?.drawn();
    return finish('completed',DRAW_COMPLETED);
  }

  // A suspected loss (link-loss.js) unwinds the draw from inside three.js. Reset
  // three's GL state and skip the frame; raster.available() skips the next ones
  // until the loss arrives or the wait ends.
  function drawOrSkip(snapshot,drawOptions){
    try{return draw(snapshot,drawOptions);}
    catch(error){
      if(!isSuspectedContextLoss(error))throw error;
      try{renderer.resetState?.();}catch{/* the skip stands either way */}
      raster.startup?.invalidate();
      return finish('skipped_suspected_context_loss',DRAW_SKIPPED.raster_unavailable);
    }
  }

  return drawOrSkip;
}

/**
 * Three.js presentation adapter: which parts there are, the order of a frame, and what a host may ask for.
 *
 * WorldSnapshot is the only input. Ordinary 2D sprites become textured Three
 * planes; SVG/PNG/JPG/WebP bytes are decoded by the browser and uploaded to
 * the selected Three.js GPU backend. No Three.js object crosses into Rust.
 */
export async function createThreeRenderer(canvas, options = {}) {
  // From a game's own renderer: what this page can draw on is chosen in one place.
  if(options.withoutGpu)return createSurfaceRenderer(canvas,options,{createThreeRenderer});
  const wanted=readOptions(options),parts=await openParts(canvas,options,wanted);
  const {renderer,backend,webgl,desynchronized,bloom,effects,view,assets,projected,raster,stager,worldScene,imageFit,over,hooks}=parts;

  // Nobody has the renderer yet: what fails here also ends it.
  try{
    await hooks.open(options.onReady);
    if(wanted.checked){view.resize({});raster.validate();}
  }catch(error){parts.dispose();throw error;}

  return {
    draw:createFrame(parts,options,wanted),
    // Particles over the UI ("layer": "overlay"), after the host drew its UI into this frame.
    drawOverlay:over.drawParticles,
    // Their images on the GPU before the first frame; without it they arrive one a frame.
    overlayReady:effects=>over.particles?.ready(effects),
    uiImageBatchPrefix:over.batches,
    ui:over.ui,
    isPresentationAvailable:raster.available,
    // Calls listener when availability can change without a context event (a link-loss wait opened or closed).
    subscribePresentation:raster.subscribe,
    startupPresentation:raster.startup,
    spriteResources:worldScene.sprites.managed,
    async ready(){
      await assets.settled();await worldScene.ready();
      // Pictures of materials are still being decoded when their files are here (image-staging.mjs).
      await stager?.settled();assets.check();
    },
    // What drawn frames asked for and do not have, by asset id: draw() says only that something is missing.
    images(){
      const of=[worldScene.images(),over.particles?.images()??NO_IMAGES,assets.images()];
      return {loading:of.flatMap(part=>part.loading),failed:of.flatMap(part=>part.failed)};
    },
    clearTextures:parts.clearTextures,
    attachPresentation:hooks.attach,
    // Whether hooks move the scene between publications, so that drawing the same one again shows something new.
    animates:()=>hooks.any,
    dispose({keepSurface=false}={}){
      try{parts.dispose(keepSurface);}
      // Only the owner ending this canvas' lifetime can return its context, and only
      // after its listeners are gone: an intentional loss must never restart play.
      finally{if(!keepSurface&&options.releaseOnDispose&&webgl)releaseContext(renderer);}
    },
    usesGpuSprites:true,
    setBloom:parts.setBloom,setAO:parts.setAO,
    resetMeasurements:()=>bloom?.resetMeasurements(),
    imageFit:{start:imageFit.start,stop:imageFit.stop,report:()=>reportImageFit(imageFit,assets.cache)},
    implementation:'three.js',
    backend,
    // The drawing buffer's pixel ratio. The player keeps it in step with the browser's (capped
    // at 2) when the device pixel ratio changes; one a presentation hook set is left alone.
    pixelRatio:()=>renderer.getPixelRatio(),
    setPixelRatio:ratio=>renderer.setPixelRatio(ratio),
    metrics:()=>({webgl_desynchronized:webglDesynchronizedMetrics(renderer,desynchronized,backend),...assets.metrics(),raster:raster.metrics(),
      ui_image_batches:over.batches.metrics(),link_loss:raster.linkLoss.metrics(),...worldScene.metrics(),...projected.metrics(),
      draw_calls:renderer.info.render.calls,triangles:renderer.info.render.triangles,textures:renderer.info.memory.textures,geometries:renderer.info.memory.geometries,
      particle_overlay:over.particles?.metrics()??{supported:false},effects:effects?.count??0,...parts.sceneTextures?.metrics(),...bloom?.metrics()}),
  };
}
