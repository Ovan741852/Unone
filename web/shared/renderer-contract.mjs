/**
 * What a renderer gives the host: one list for the official one (three.js), the one that needs no graphics card
 * (software-surface.js) and a game's own module. The engine never imports it: Core publishes a world, the host draws it.
 *
 * `draw` and `drawOverlay` answer {status, skipped, reasons}. The host keeps drawing and disposing to itself; the page
 * around the picture gets the CONTROLS and VALUES through player/render-surface.mjs. A renderer leaves out what it lacks,
 * except for what is REQUIRED.
 */
export const DRAWING=['draw','drawOverlay','dispose'];
export const CONTROLS=['metrics','ready','images','overlayReady','pixelRatio','setPixelRatio',
  'isPresentationAvailable','subscribePresentation','animates','setBloom','setAO','resetMeasurements'];
// ui: draws the game's UI into the frame. uiCanvas: a sheet over the picture for a UI drawn in 2D instead.
export const VALUES=['ui','uiCanvas','imageFit','spriteResources','startupPresentation','backend'];
export const REQUIRED=['draw','ready','metrics','setBloom','dispose'];

export function checkedRenderer(renderer,methods=REQUIRED) {
  for(const method of methods)if(typeof renderer?.[method]!=='function')throw Error(`RENDERER_CONTRACT_INVALID: missing ${method}()`);
  return renderer;
}
