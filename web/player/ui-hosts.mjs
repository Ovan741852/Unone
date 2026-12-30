// The game's UI on this page: what draws it, scrolls it and types into it, the cursor over it, and what a press hits.
// The renderer's ui pass draws it inside the WebGL frame; #ui-layer only holds the cursor and the DOM of the hosts.
import {requireAssetEncoding} from '../shared/asset-encoding.js';
import {createPresentedInput} from '../shared/ui-input.mjs';
import {contentUrl} from './content.mjs';

// A disabled "ui" pass draws no UI; input routing is unchanged.
const passHidden=({world})=>Boolean(world?.render_pipeline?.passes?.some(pass=>pass.kind==='ui'&&!pass.enabled));

/**
 * `parts` are the makers an export without UI replaces. `assets` gives the project's asset manifest and `images` the
 * broker of its pictures, once they are there; `openWindow` asks the runtime for the rows a scroll view shows next.
 */
export function createUiHosts({canvas,layer,screen,input,assets,images,redraw,openWindow,onError,parts}){
 function pictureUrl(assetId,missing){
  const asset=assets()?.assets?.find(candidate=>candidate.id===assetId);
  if(!asset)throw Error(missing);
  requireAssetEncoding(asset,'image');
  return contentUrl(asset.source);
 }
 const hits=createPresentedInput({
  onAction:({action,phase})=>input.queueActionTransition(action,phase==='down'),
  onSlider:event=>input.queueSliderInteraction(event)});
 const tree=parts.createCanvasUi(null,{
  getPresenter:()=>screen.drawing?.ui??null,
  getCanvas:()=>{const own=screen.drawing;return own?own.uiCanvas??null:undefined;},
  requestRender:redraw,onLayout:hits.layout,acquireAsset:assetId=>images().acquire(assetId),
  resolveAsset:assetId=>pictureUrl(assetId,`UI asset ${assetId} is not declared in the active asset manifest`)});
 const scroll=parts.createUiScrollHost({canvas,stage:layer,onAction:action=>input.queueAction(action),requestWindow:openWindow,requestRender:redraw,onDiagnostic:onError});
 const text=parts.createUiTextInputHost({canvas,onInteraction:event=>input.queueTextInputInteraction(event),
  releaseKeyboard:()=>input.releaseKeyboard(),requestRender:redraw,onDiagnostic:onError});
 // Components that follow an entity are moved to where it projects before anything draws or hit-tests them.
 const follow=parts.createUiFollow();
 const cursorLayer=document.createElement('canvas');layer.append(cursorLayer);
 const cursor=parts.createUiCursorHost({target:canvas,surface:()=>screen.size(),layer:cursorLayer,onError,getImageAssets:images,
  loadImage:assetId=>parts.loadCursorImage(pictureUrl(assetId,`UI_CURSOR_ASSET_MISSING: ${assetId}`))});
 return {
  tree,scroll,text,cursor,hits,
  /** Draws the UI of a frame over it, on the canvas of the game or on the one that is tried in its place. */
  draw(frame,options,target=screen.canvas){
   const shown=passHidden(frame)?{...frame,world:{...frame.world,ui:null}}:follow.resolve(frame,screen.size(target));
   return tree.draw(text.draw(scroll.draw(shown)),options);
  },
  dispose(){cursor.dispose();text.dispose();scroll.dispose();tree.dispose?.();},
 };
}
