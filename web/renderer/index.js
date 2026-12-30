import { checkedRenderer } from "../shared/renderer-contract.mjs";
import { createThreeRenderer } from "./three.js";
import { createWebGpuRenderer } from "../shared/webgpu-snapshot.js";

/**
 * Select the presentation adapter without changing the engine/runtime.
 * `three` is the default and chooses Three.js WebGPU when available, otherwise
 * Three.js WebGL. `webgpu-raw` remains available as a diagnostic adapter.
 */
export async function createRenderer(canvas, options = {}) {
  const kind = options.kind ?? "three";
  if (kind === "three" || kind === "three-webgpu" || kind === "three-webgl") {
    return checkedRenderer(await createThreeRenderer(canvas, { ...options, kind }));
  }
  if (kind === "webgpu-raw") {
    return checkedRenderer(await createWebGpuRenderer(canvas, options), ["draw", "clearTextures"]);
  }
  throw new Error(`unknown renderer adapter: ${kind}`);
}

