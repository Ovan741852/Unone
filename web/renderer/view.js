// Where the world is seen from and how large it is drawn: the scene's two groups, the cameras, the drawing buffer.
import {createPerspectiveCamera} from './presentation3d.js';
import {visibleHeightOf} from '../shared/webgpu-snapshot.js';

const SOLID=[0,0,0,1];
export function createView(THREE,renderer,canvas){
  const scene = new THREE.Scene();
  // Sprites, seen by the 2D camera.
  const root = new THREE.Group();
  scene.add(root);
  // World objects share one group, so a left-handed camera mirrors the whole
  // world (three flips face culling for its negative scale).
  const world3d = new THREE.Group();
  scene.add(world3d);
  const camera3d = createPerspectiveCamera(THREE),camera = new THREE.OrthographicCamera(-8, 8, 4.5, -4.5, -1000, 1000);
  camera.position.z = 10;
  const bufferSize = new THREE.Vector2(),rectSize = new THREE.Vector2();
  let sideCamera = null;
  // The drawing buffer last sized. setSize rewrites canvas.width/height, a backing-store
  // write even at the same value, so it runs only when the CSS size, the pixel ratio (whoever
  // set it) or the canvas's own buffer changed (Ovan741852/Unone#2). The viewport reset setSize
  // also made stays every frame, for passes that move the viewport and rely on it.
  let resizedTo = null;

  const aspect = () => (canvas.clientWidth || canvas.width || 16) / (canvas.clientHeight || canvas.height || 9);

  return {
    scene,root,world3d,camera,camera3d,aspect,
    /** Fits the drawing buffer to the canvas, and the 2D camera to both and to the world. */
    resize(world) {
      // A canvas with no layout size (hidden, or not attached yet) keeps the CSS size it was last given. Its backing size
      // is not a CSS size: taking canvas.width here and multiplying it by the pixel ratio again every frame grew a hidden
      // canvas without limit (an iPhone at ratio 2 doubled it each frame until iOS closed the tab).
      const laidOut = canvas.clientWidth > 0 && canvas.clientHeight > 0;
      const width = laidOut ? canvas.clientWidth : (resizedTo?.width ?? 16);
      const height = laidOut ? canvas.clientHeight : (resizedTo?.height ?? 9);
      const ratio = renderer.getPixelRatio();
      if (resizedTo?.width !== width || resizedTo.height !== height || resizedTo.ratio !== ratio
        || canvas.width !== Math.floor(width * ratio) || canvas.height !== Math.floor(height * ratio)) {
        renderer.setSize(width, height, false);
        resizedTo = { width, height, ratio };
      } else {
        renderer.setViewport(0, 0, width, height);
      }
      camera.top = visibleHeightOf(world.camera) / 2;
      camera.bottom = -camera.top;
      camera.right = camera.top * width / height;
      camera.left = -camera.right;
      camera.position.x = world.camera?.position?.x ?? 0;
      camera.position.y = world.camera?.position?.y ?? 0;
      camera.updateProjectionMatrix();
    },
    /** Takes the world's own camera; gives the one this frame is seen through. */
    look(world) {
      const c = world.camera3d,z = c?.handedness==='left'?-1:1;
      world3d.scale.z = z;
      if (!c) return camera;
      camera3d.position.set(c.position.x,c.position.y,c.position.z*z);
      camera3d.up.set(c.up?.x??0,c.up?.y??1,(c.up?.z??0)*z); camera3d.lookAt(c.target.x,c.target.y,c.target.z*z); camera3d.fov=c.fov_degrees;
      camera3d.aspect=aspect()*(c.rect?c.rect.width/c.rect.height:1); camera3d.updateProjectionMatrix();
      return camera3d;
    },
    // Another look at the same world, for an extension pass (`view` in docs/render-pipeline.md): a place, a target and an up of the game's own
    // coordinates, a vertical angle in degrees and the picture's width over its height.
    lookFrom({position,target,up=[0,1,0],fov=50,aspect:shape=1}){
      const z=world3d.scale.z;sideCamera??=createPerspectiveCamera(THREE);
      sideCamera.position.set(position[0],position[1],position[2]*z);sideCamera.up.set(up[0],up[1],up[2]*z);sideCamera.lookAt(target[0],target[1],target[2]*z);
      sideCamera.fov=fov;sideCamera.aspect=shape;sideCamera.updateProjectionMatrix();return sideCamera;
    },
    /** The part of the buffer the world is drawn in, in pixels: a camera's rect of it, `scale` of its size. */
    area(rect,scale=1){
      if(!renderer.getDrawingBufferSize)return null;
      renderer.getDrawingBufferSize(bufferSize);
      if(scale<1)bufferSize.multiplyScalar(scale).round();
      const {x,y}=bufferSize;
      return rect?{x:x*rect.x,y:y*rect.y,width:x*rect.width,height:y*rect.height}:{x:0,y:0,width:x,height:y};
    },
    // What lies over the world takes its share of the picture's alpha (blendOver in shader-materials.js). On the page nobody sees it, but who
    // copies or films the canvas does: Safari turns those places black. So a canvas the world was drawn into gets its alpha back.
    solid(){
      const gl=renderer.getContext();
      renderer.setRenderTarget(null);renderer.setScissorTest(false);
      // clearBufferfv: Three's own clear colour stays as it is. The mask ends where Three believes it to be.
      renderer.state.buffers.color.setMask(true);
      gl.colorMask(false,false,false,true);gl.clearBufferfv(gl.COLOR,0,SOLID);gl.colorMask(true,true,true,true);
    },
    // A camera rect (normalized, lower-left origin) renders the world into part of
    // the surface; the rest of the surface is still cleared.
    drawInRect(rect,render){
      const size=renderer.getSize(rectSize),autoClear=renderer.autoClear;
      renderer.setScissorTest(false);if(autoClear)renderer.clear();
      const x=rect.x*size.x,y=rect.y*size.y,w=rect.width*size.x,h=rect.height*size.y;
      renderer.setViewport(x,y,w,h);renderer.setScissor(x,y,w,h);renderer.setScissorTest(true);renderer.autoClear=false;
      try{render();}finally{renderer.autoClear=autoClear;renderer.setScissorTest(false);renderer.setViewport(0,0,size.x,size.y);}
    },
  };
}
