// Acquire before Three constructs its renderer, then let Three reacquire the
// same context. Passing the context to Three changes Three's internal alpha
// handling even when its renderer option is alpha:false.
import {PRESENTATION_POLICY} from '../shared/presentation-policy.mjs';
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

// A failed Three constructor would leave listeners on the canvas. Negotiate first
// so even a recovering GPU gets one renderer, one set of listeners and one game start.
export async function prepareWebGL(canvas,antialias,desynchronized,wait=ms=>new Promise(resolve=>setTimeout(resolve,ms))) {
  const hint=prepareDesynchronizedWebGL(canvas,antialias,desynchronized);
  const options=standard(antialias);
  if (hint.precreated || canvas.getContext('webgl2',attributes(options))) {
    return {hint,options,fallback:false};
  }
  // Retry only a refused context. An exception or a later shader error must surface.
  const view=canvas.ownerDocument?.defaultView;
  if (!view || view.WebGL2RenderingContext) {
    // A browser can deny the discrete GPU while the default one is usable.
    // Keep the requested quality on that adapter before dropping MSAA.
    const normal={...options,powerPreference:'default'};
    if(canvas.getContext('webgl2',attributes(normal)))return {hint,options:normal,fallback:false};
    const light={antialias:false,powerPreference:'default'};
    if(antialias && canvas.getContext('webgl2',attributes(light)))return {hint,options:light,fallback:true};
    // Only a transient refusal of *all* configurations needs time for the GPU
    // process to come back. Never reload the document or start a second VM.
    await wait(1500);
    if (canvas.getContext('webgl2',attributes(light))) return {hint,options:light,fallback:true};
  }
  throw Object.assign(Error('Error creating WebGL context.'),{code:'WEBGL_CONTEXT_UNAVAILABLE'});
}

export function webglDesynchronizedMetrics(renderer, prepared, backend) {
  const gl=backend==='webgl'?renderer.getContext?.():null;
  let attributes=null;
  try { attributes=gl?.getContextAttributes?.()??null; } catch { /* lost or unavailable */ }
  return {...prepared,backend,actual:typeof attributes?.desynchronized==='boolean'?attributes.desynchronized:null};
}
