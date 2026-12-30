// Whether the canvas can be drawn on, and what is known of its pixels: a lost context, a shader that failed the way one
// does shortly before a loss (link-loss.js), and the checked raster rules, probed on the real target.
import {createLinkLossGuard} from './link-loss.js';
import {createRasterCapability} from './projected-raster-capability.js';
import {assertRasterProfile} from './projected-raster-policy.js';
import {createStartupPresentationState} from './startup-presentation-state.js';

/**
 * `surface` says how the canvas was opened: {antialias, fallback, clearRecovery}. `conformance`, `frameState` and `frameReport`
 * are the projected output's. `post` holds {bloom, ao, postprocessing} as they are set now.
 *
 * The renderer owns what a context takes with it. `onLost` lets go of it while the context is still known as good,
 * `onRestoring` readies the canvas for a new one, `onRestored` may use that.
 */
export function createRasterState(THREE,renderer,canvas,{policy,surface,projected,post,profile,onLost,onRestoring,onRestored,onState}){
  const checked=policy.requested==='upper_left_checked',listeners=new Set();
  let startup=null,losing=false;
  const contextAntialias=()=>renderer.getContext?.()?.getContextAttributes?.()?.antialias;
  const known=value=>typeof value==='boolean'?value:null;
  const report=Object.freeze({webgl_fallback:surface.fallback,antialias_requested:surface.antialias,context_antialias:known(contextAntialias()),
    scope:'default_framebuffer',reconfigure:'relaunch',offscreen_antialias:'not_configured'});

  // Draws skip while a wait for a suspected loss is open.
  const linkLoss=createLinkLossGuard({canvas,onChange:()=>{startup?.changed();for(const notify of [...listeners])notify();}});
  const capability=createRasterCapability({policy,profile:projected.conformance.profile,validate:projected.conformance.validate,
    onState:()=>{startup?.changed();onState?.(metrics());}});
  const status=()=>capability.metrics().status;

  function metrics(){
    return {...report,context_antialias:known(contextAntialias()),
      projected:{...capability.metrics(),...projected.frameReport(),...(startup?{completed_game_draw:startup.metrics()}:{})},
      clear_state_recovery:surface.clearRecovery?.metrics()??null};
  }
  function lost(event){
    event?.preventDefault?.();
    if(['lost','failed','disposed'].includes(status()))return;
    // Who hears of it may ask whether the canvas can be drawn on, and would find the loss once more.
    if(losing)return;
    losing=true;
    try{onLost();}finally{losing=false;}
    capability.lost();
    profile?.record('context','lost',{context_epoch:capability.metrics().context_epoch});
  }
  function restored(){
    if(status()!=='lost')return;
    onRestoring();capability.restored();onRestored();
    profile?.record('context','restored',{context_epoch:capability.metrics().context_epoch});
  }
  function available(){
    // Asked first, so a raw loss below also ends the wait.
    const waiting=linkLoss.pending();
    // The raw flag can change before webglcontextlost is dispatched.
    if(renderer.getContext?.()?.isContextLost?.()){lost();return false;}
    return !waiting&&!['lost','disposed'].includes(status());
  }
  // Any look at the context can be the one that finds it lost, so availability is asked again after each.
  function validate(){
    if(!available())return false;
    const gl=renderer.getContext?.();
    if(checked&&(typeof globalThis.WebGL2RenderingContext!=='function'||!(gl instanceof globalThis.WebGL2RenderingContext)))throw Error('PROJECTED_RASTER_PROFILE_UNSUPPORTED: WebGL2 required');
    const effectiveAA=contextAntialias();
    if(!available())return false;
    assertRasterProfile(policy,{antialias:surface.antialias,effectiveAA,...post,
      outputSupported:renderer.outputColorSpace===THREE.SRGBColorSpace&&renderer.toneMapping===THREE.NoToneMapping&&!renderer.capabilities?.reversedDepthBuffer});
    const valid=capability.ensure(view());
    return available()&&valid;
  }
  function view(){
    const size=renderer.getDrawingBufferSize(new THREE.Vector2());
    return {width:size.x,height:size.y,dpr:renderer.getPixelRatio()};
  }

  canvas.addEventListener('webglcontextlost',lost);canvas.addEventListener('webglcontextrestored',restored);
  if(checked)startup=createStartupPresentationState({available,metrics:capability.metrics,view:()=>({...view(),...projected.frameState()})});
  return {
    /** Whether the canvas can be drawn on now. The question that finds the context lost lets go of all it held (`onLost`). */
    available,
    validate,metrics,linkLoss,
    // The proof that a finished picture of the game is on the canvas; only a checked raster gives one.
    startup,
    /** Calls `listener` when availability can change without a context event (a wait opened or closed). */
    subscribe(listener){listeners.add(listener);return()=>listeners.delete(listener);},
    counters(){const {status,context_epoch,target_generation}=capability.metrics();return {status,context_epoch,target_generation};},
    dispose(){
      linkLoss.dispose();listeners.clear();
      canvas.removeEventListener('webglcontextlost',lost);canvas.removeEventListener('webglcontextrestored',restored);
      capability.dispose();startup?.dispose();
    },
  };
}
