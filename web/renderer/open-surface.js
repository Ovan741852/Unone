// Acquire before Three constructs its renderer, then let Three reacquire the
// same context. Passing the context to Three changes Three's internal alpha
// handling even when its renderer option is alpha:false.
import {PRESENTATION_POLICY} from '../shared/presentation-policy.mjs';
import {normalizeAntialias,normalizeWebglDesynchronized} from '../shared/renderer-selection.mjs';
import {checkedRenderer} from '../shared/renderer-contract.mjs';

/** The library the WebGL renderer imports on creation (the player fetches it early, without evaluating it). */
export const THREE_LIBRARY_URL=new URL('../vendor/three/three.module.js',import.meta.url).href;

// Match Three's internal alpha:true request even when its renderer uses alpha:false.
const attributes=options=>({
  alpha:true,depth:true,stencil:false,premultipliedAlpha:true,preserveDrawingBuffer:false,
  failIfMajorPerformanceCaveat:false,...options,
});
const standard=antialias=>({antialias,powerPreference:PRESENTATION_POLICY.powerPreference});

export function prepareDesynchronizedWebGL(canvas, antialias, requested) {
  if (!requested) return {requested:false, attempted:false, precreated:false};
  try {
    const gl=canvas.getContext('webgl2',{...attributes(standard(antialias)),desynchronized:true});
    if (!gl || typeof gl.getContextAttributes!=='function' || !gl.getContextAttributes())
      return {requested:true, attempted:true, precreated:false};
    return {requested:true, attempted:true, precreated:true};
  } catch {
    // The standard Three path still attempts normal context creation. A
    // browser may also silently ignore the hint; report the actual attribute.
    return {requested:true, attempted:true, precreated:false};
  }
}

// What a graphics process that just went away is given to come back, once per start.
const SECOND_TRY_MS=650;
const later=ms=>new Promise(resolve=>setTimeout(resolve,ms));

/**
 * The one place that opens something to draw on, from the best to the least:
 *   normal    the fast graphics chip, antialiasing as the game asked for it
 *   default   the browser's own choice of chip, for one that denies the fast one
 *   light     no antialiasing, then whatever the browser gives; asked for again after a moment (Bloom stays off)
 *   software  no WebGL at all: the processor draws, for a game that declares how it looks then (withoutGpu)
 * The answer also stands in canvas.dataset.renderMode, for the page around the game. Without withoutGpu a browser that
 * gives nothing ends the start with WEBGL_CONTEXT_UNAVAILABLE.
 *
 * The context is asked for before Three constructs its renderer, which then reacquires it: a failed Three constructor
 * would leave its listeners on the canvas. Only a refused context leads on. An exception or a later shader error surfaces.
 */
export async function openSurface(canvas,{antialias,desynchronized=false,withoutGpu=null},wait=later) {
  const hint=prepareDesynchronizedWebGL(canvas,antialias,desynchronized);
  const give=(mode,options)=>{if(canvas.dataset)canvas.dataset.renderMode=mode;return {mode,hint,options,fallback:mode==='light'};};
  const full=standard(antialias);
  if (hint.precreated || canvas.getContext('webgl2',attributes(full))) return give('normal',full);
  const view=canvas.ownerDocument?.defaultView;
  if (!view || view.WebGL2RenderingContext) {
    const normal={...full,powerPreference:'default'},light={antialias:false,powerPreference:'default'};
    if (canvas.getContext('webgl2',attributes(normal))) return give('default',normal);
    if (antialias && canvas.getContext('webgl2',attributes(light)) || canvas.getContext('webgl2')) return give('light',light);
    // Only a refusal of *all* configurations needs time. Never reload the document or start a second VM.
    await wait(SECOND_TRY_MS);
    if (canvas.getContext('webgl2',attributes(light)) || canvas.getContext('webgl2')) return give('light',light);
  }
  if (withoutGpu) return give('software',{antialias:false});
  throw Object.assign(Error('Error creating WebGL context.'),{code:'WEBGL_CONTEXT_UNAVAILABLE'});
}

/**
 * The official renderer of this page: WebGL draws (three.js), or the processor does (software-surface.js) for a game that
 * says how it looks then. Both give what contract.js lists. The surface is opened before either is loaded, so a page
 * without WebGL never runs the WebGL library.
 */
export async function createSurfaceRenderer(canvas,options={},three=null) {
  // Pixels compared one by one, and a frame profile, are promises only WebGL keeps.
  const exact=options.projectedRaster==='upper_left_checked'||!!options.projectedMaterialProfile;
  const surface=options.kind!=='three-webgl'?undefined:await openSurface(canvas,{antialias:normalizeAntialias(options.antialias),
    desynchronized:normalizeWebglDesynchronized(options.webglDesynchronized),withoutGpu:exact?null:options.withoutGpu});
  if(surface?.mode==='software'){
    try{return checkedRenderer(await (await import('./software-surface.js')).createSoftwareRenderer(canvas,options));}
    // For the player it is what it was: a browser that gives nothing to draw on. The cause is for the game's author.
    catch(cause){console.error(cause);throw Object.assign(Error('Error creating WebGL context, and none without it: '+cause?.message,{cause}),{code:'WEBGL_CONTEXT_UNAVAILABLE'});}
  }
  return checkedRenderer(await (three??await import('./three.js')).createThreeRenderer(canvas,{...options,surface,withoutGpu:undefined}));
}

export function webglDesynchronizedMetrics(renderer, prepared, backend) {
  const gl=backend==='webgl'?renderer.getContext?.():null;
  let attributes=null;
  try { attributes=gl?.getContextAttributes?.()??null; } catch { /* lost or unavailable */ }
  return {...prepared,backend,actual:typeof attributes?.desynchronized==='boolean'?attributes.desynchronized:null};
}
