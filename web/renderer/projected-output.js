// What a game projects by itself and the renderer only rasterizes: batches over the world (docs/projected-geometry.md),
// and whole frames of ordered draws for a declared material profile (projected-frame-*.js).
import {createProjectedRenderer} from './projected.js';
import {createProjectedRasterPass} from './projected-raster.js';
import {assertFrameSnapshot} from './projected-frame-policy.js';
import {createFrameDraws} from './projected-frame-draws.js';
import {createFramePass} from './projected-frame-pass.js';
import {framePresentationIdentity} from './projected-frame-publication.js';
import {assertFrameGpuError} from './projected-frame-target-query.js';
import {frameConformance,validateFrameTarget} from './projected-frame-validator.js';
import {RASTER_PROFILE,validateRasterTarget} from './projected-raster-validator.js';
import {createProjectedFrameDecoder} from '../shared/projected-frame.mjs';

/**
 * A frame goes through `decode`, `adopt`, `entries`, `prepare`, `prepareFrame` and `draw`, in this order (three.js).
 * `raster` is the requested rule for edges ('host' or 'upper_left_checked'), `material` the declared frame profile or null.
 */
export function createProjectedOutput(THREE,renderer,{textureFor,raster,material}){
  const batches=createProjectedRenderer(THREE,textureFor,{raster});
  const rasterPass=raster==='upper_left_checked'?createProjectedRasterPass(THREE,renderer):null;
  // Retained across redraws: unchanged packed geometry is validated once, not on every frame.
  const decoder=createProjectedFrameDecoder({copyGeometry:false});
  const draws=material?createFrameDraws(THREE,textureFor):null,pass=material?createFramePass(THREE,renderer):null;
  const profile=material?frameConformance(material):RASTER_PROFILE;
  let frame=null,identity=null;

  function forget(){batches.clear();draws?.clear();}
  function invalidate(){pass?.invalidate();rasterPass?.invalidate();}

  return {
    /** Whether the game draws whole frames; then a snapshot must hold one, and batches are not drawn. */
    frames:Boolean(material),
    entries:snapshot=>batches.entries(snapshot),
    decode(snapshot){const next=decoder.decode(snapshot);assertFrameSnapshot(material,snapshot,next);return next;},
    /** Makes it the frame that is drawn and reported. Tells whether it is known to show something else than the one before: only whole frames are compared. */
    adopt(next){
      const known=identity;
      if(material)identity=framePresentationIdentity(next,known);
      frame=next;
      return identity!==known;
    },
    /** Throws on an error the GPU has kept. Asked after each stage, so that the message names the stage that made it. */
    assertNoGpuError(stage){if(material)assertFrameGpuError(renderer.getContext(),stage);},
    prepare:(entries,specs)=>batches.prepare(entries,specs),
    /** False while a picture of the frame is on its way. */
    prepareFrame:specs=>!material||draws.prepare(frame,specs),
    /** `alone`: the world is hidden, so nothing was drawn before. False when the frame could not be drawn to its end. */
    draw(camera,entries,alone){
      if(material)return pass.draw(draws,camera,frame);
      if(!rasterPass)batches.draw(renderer,camera,alone);
      else if(entries.length)rasterPass.draw(batches,camera);
      return true;
    },
    /** What the target's own pixels are checked against (projected-raster-capability.js). */
    conformance:{profile,validate(view){
      const edges=validateRasterTarget(THREE,renderer,rasterPass,view);
      if(!material||edges.lost||edges.passed!==edges.samples)return edges;
      const next=validateFrameTarget(THREE,renderer,pass,{...view,material_profile:material});
      if(next.lost)return next;
      return {samples:edges.samples+next.samples,passed:edges.passed+next.passed,failures:[...edges.failures,...next.failures].slice(0,8)};
    }},
    contextLost(){forget();pass?.contextLost?.();rasterPass?.contextLost?.();invalidate();},
    contextRestored(){forget();invalidate();},
    clear(){frame=null;identity=null;decoder.clear();forget();},
    /** The end, together with `clear`. */
    dispose(){rasterPass?.dispose();pass?.dispose();},
    metrics:()=>({...batches.metrics(),...draws?.metrics()}),
    // For the player's profiler, and for what the page reports of the raster.
    drawMetrics:draws?()=>draws.metrics():null,
    decoderMetrics:()=>decoder.metrics(),
    frameState:()=>material?{material_profile:material,frame_revision:frame?.revision??null}:{},
    frameReport:()=>material?{material_profile:material,frame_probe_hash:profile.hash,raster_probe_hash:RASTER_PROFILE.hash,frame_revision:frame?.revision??null,frame_target:pass.metrics()}:{},
  };
}
