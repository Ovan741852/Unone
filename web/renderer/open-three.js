// The three.js renderer of a canvas: the GPU API, the library for it, and how the canvas is given back.
import {openSurface,THREE_LIBRARY_URL} from './open-surface.js';
import {setKtx2Targets,webglKtx2Targets,webgpuKtx2Targets} from '../shared/ktx2-images.mjs';
import {PRESENTATION_POLICY} from '../shared/presentation-policy.mjs';

const LOCAL_THREE_WEBGPU_URL = new URL("../vendor/three/three.webgpu.js", import.meta.url).href;

/** WebGPU where the page asks for it or the browser has it, and nothing the game wants needs WebGL. */
export function choosesWebGpu(kind,postprocessing){
  if(kind==="three-webgpu"&&postprocessing)throw Error('POSTPROCESSING_BACKEND_UNSUPPORTED: select the official WebGL player');
  return kind!=="three-webgl"&&!postprocessing&&(kind==="three-webgpu"||Boolean(navigator.gpu));
}

/**
 * `surface` is a WebGL surface the host opened already. Gives what was made: `fallback` tells that the browser gave no
 * context until less was asked for (open-surface.js), `desynchronized` how the request for a low-latency canvas went.
 */
export async function openThree(canvas,{webgpu,kind,antialias,desynchronized,threeModuleUrl,surface:opened},load=url=>import(url)){
  let THREE = await load(threeModuleUrl ?? (webgpu ? LOCAL_THREE_WEBGPU_URL : THREE_LIBRARY_URL));
  let backend = webgpu ? "webgpu" : "webgl",renderer=null,fallback=false;
  let preparation={requested:desynchronized,attempted:false,precreated:false};
  if (webgpu && THREE.WebGPURenderer) {
    try {
      renderer = new THREE.WebGPURenderer({ canvas, antialias, alpha: false, powerPreference: PRESENTATION_POLICY.powerPreference });
      await renderer.init();
    } catch (error) {
      if (kind === "three-webgpu") throw error;
      try { renderer?.dispose?.(); } catch { /* initialization may be incomplete */ }
      renderer = null;
      // A browser can expose navigator.gpu but still reject adapter/device
      // creation. Three.js WebGL is the safe host fallback.
      THREE = await load(threeModuleUrl ?? THREE_LIBRARY_URL);
      backend = "webgl";
    }
  }
  if (!renderer) {
    const surface=opened??await openSurface(canvas,{antialias,desynchronized});
    preparation=surface.hint;fallback=surface.fallback;
    renderer = new THREE.WebGLRenderer({ canvas, alpha: false, ...surface.options });
  }
  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
  // KTX2 images transcode to a block format this renderer samples (see ../shared/ktx2-images.mjs).
  setKtx2Targets(backend==='webgpu'?webgpuKtx2Targets(feature=>renderer.hasFeature?.(feature)===true):webglKtx2Targets(renderer.getContext()));
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  renderer.setClearColor(0x111827, 1);
  return {THREE,renderer,backend,fallback,desynchronized:preparation};
}

/** Leaves a live WebGL context as another three.js renderer expects to find it. */
export function resetForNextRenderer(renderer){
  // A fresh Three instance allocates its 3D fallback textures immediately.
  // A previous DOM upload can leave WebGL unpack flags illegal for 3D data.
  const gl=renderer.getContext();
  if(gl.isContextLost())return;
  renderer.resetState?.();
  gl.bindBuffer(gl.PIXEL_UNPACK_BUFFER,null);
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL,false);
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL,false);
  gl.pixelStorei(gl.UNPACK_ALIGNMENT,4);
  for(const key of [gl.UNPACK_ROW_LENGTH,gl.UNPACK_IMAGE_HEIGHT,gl.UNPACK_SKIP_ROWS,gl.UNPACK_SKIP_PIXELS,gl.UNPACK_SKIP_IMAGES])gl.pixelStorei(key,0);
}

/** Gives the browser its context back; the canvas draws no more. */
export function releaseContext(renderer){
  const gl=renderer.getContext();
  if(!gl.isContextLost())gl.getExtension('WEBGL_lose_context')?.loseContext();
}
