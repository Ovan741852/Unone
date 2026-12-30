// The drawing surface for a page without WebGL (open-surface.js, mode `software`): the processor draws the same list of
// the same published world, on a 2D canvas (software-paint.js) or, with a 3D camera, triangle by triangle
// (software-raster.js). Only a game that declares `without_gpu` gets here, and only then is this file loaded.
// Presentation only: ticks, input, UI and saves are those of every other surface.
import {particlePlace,itemsOf} from '../shared/picture-list.mjs';
import {particleLayers} from '../shared/particle-rows.mjs';
import {compareSpriteEntities} from '../shared/webgpu-snapshot.js';
import {DRAW_COMPLETED,DRAW_SKIPPED} from '../shared/player-completion.mjs';
import {setKtx2Targets} from '../shared/ktx2-images.mjs';
import {createMeshReader,nearness,viewOf} from './software-view.js';
import {createCanvas,createPictures} from './software-pictures.js';
import {createLooks,createTools,drawMarks,pixelOf,sunOf,toneOf} from './software-looks.js';
import {ADD,OVER,createRaster,outlineOf} from './software-raster.js';
import {createPainter} from './software-paint.js';
import {drawOverlayParticles,drawParticles} from './software-particles.js';

const BACKGROUND=0x111827,LAYER='position:absolute;inset:0;width:100%;height:100%;pointer-events:none';
// Pixels a frame may have, for a machine of its own speed: a picture that takes too long is drawn with fewer.
const RATE={frames:45,slow:37,fast:18,less:.72,more:1.17,longest:130};
const RASTER={start:310000,low:110000,high:460000,sharpest:1.5},PAINT={start:1.6,low:.75,high:2};
// A 2D canvas puts its work off until the frame is shown. Copying one pixel to another canvas makes it do it now, so that
// it is counted. Reading a pixel would as well, but a browser then stops drawing that canvas with the graphics card.
const FLUSH_EVERY=9;

function createRate({start,low,high}){
  let budget=start,sum=0,count=0,frames=0;
  return {get budget(){return Math.min(high,Math.max(low,budget));},
    measured(ms){if(ms!==null){sum+=Math.min(RATE.longest,ms);count++;}
      if(++frames<RATE.frames)return;
      const mean=count?sum/count:RATE.fast;frames=sum=count=0;
      if(mean>RATE.slow)budget=Math.max(low,this.budget*RATE.less);else if(mean<RATE.fast)budget=Math.min(high,this.budget*RATE.more);}};
}
const hex=value=>typeof value==='number'?'#'+value.toString(16).padStart(6,'0'):value?.getHexString?'#'+value.getHexString():String(value);
const fullRatio=()=>Math.min(globalThis.devicePixelRatio||1,2);

/** What a host's hook may still touch where three.js is not there. */
function createHooks(){
  const hooks=new Set(),cleanups=[];let background=hex(BACKGROUND),alpha=1;
  const scene={background:null,traverse(){}},renderer={setClearColor(color,opacity=1){background=hex(color);alpha=opacity;}};
  function attachPresentation(value){
    const hook=typeof value==='function'?{beforeRender:value}:value;
    if(typeof hook?.beforeRender!=='function')throw Error('presentation hook requires beforeRender(context)');
    hooks.add(hook);if(typeof hook.onDispose==='function')cleanups.push(hook.onDispose);
    return ()=>hooks.delete(hook);
  }
  const context=(snapshot,dt)=>({snapshot,dt,THREE:undefined,scene,renderer,backend:'canvas2d',root:null,camera:null,camera3d:null,attachPresentation});
  return {attachPresentation,context,get size(){return hooks.size;},get background(){return background;},get alpha(){return alpha;},
    run(snapshot,dt){for(const hook of hooks)hook.beforeRender(context(snapshot,dt));},
    cleanup(value){if(typeof value==='function')cleanups.push(value);else if(typeof value?.dispose==='function')cleanups.push(()=>value.dispose());},
    dispose(){for(const done of cleanups.splice(0).reverse())try{done();}catch{/* disposal must not break host teardown */}hooks.clear();}};
}

/** The surface over the game's own canvas, for the UI and what is over it. Under the host's cursor, which is there first. */
function overlayCanvas(canvas,after){
  const own=createCanvas(1,1),layer=canvas.ownerDocument?.getElementById?.('ui-layer');
  own.style.cssText=LAYER;own.setAttribute?.('aria-hidden','true');
  if(after)after.after(own);else if(layer)layer.prepend(own);else canvas.after(own);
  return own;
}
async function loadModule(path){
  if(!path)return null;
  const module=(await import(new URL('content/'+path,document.baseURI).href)).default;
  if(!module||typeof module!=='object')throw Error('WITHOUT_GPU_INVALID: '+path+' must export an object as default');
  return module;
}

export async function createSoftwareRenderer(canvas,options={}){
  const declared=options.withoutGpu??{},context=canvas.getContext('2d');
  if(!context)throw Object.assign(Error('No drawing surface'),{code:'WEBGL_CONTEXT_UNAVAILABLE'});
  setKtx2Targets(['rgba']);
  const module=declared.code??await loadModule(declared.module),looks=createLooks(declared,module);
  const pictures=createPictures(options.getImageAssets),meshes=createMeshReader(options.instanceMemory),hooks=createHooks();
  const raster=createRaster(),painter=createPainter(pictures),{tools,begin:beginTools}=createTools({pictures,reader:meshes});
  const rates={raster:createRate(RASTER),paint:createRate({start:PAINT.start**2,low:PAINT.low**2,high:PAINT.high**2})};
  const uiCanvas=overlayCanvas(canvas),probe=createCanvas(1,1).getContext('2d');let above=null,aboveDrawn=0,size=null,last=null;
  const count={frames:0,ms:0,draw:null,sprites:0,particles:0,marks:0},left=new Set();

  /** Sizes the canvas and gives the picture's part of it: all, or the rectangle of a 3D camera (from the lower left). */
  function fit(mode,world){
    if(canvas.clientWidth>0&&canvas.clientHeight>0)size={w:canvas.clientWidth,h:canvas.clientHeight};
    const {w,h}=size??{w:16,h:9},sharpest=fullRatio();
    const ratio=mode==='raster'?Math.min(RASTER.sharpest,Math.sqrt(rates.raster.budget/(w*h))):Math.min(sharpest,Math.sqrt(rates.paint.budget));
    const width=Math.max(1,Math.round(w*ratio)),height=Math.max(1,Math.round(h*ratio));
    if(canvas.width!==width||canvas.height!==height){canvas.width=width;canvas.height=height;}
    const r=world.camera3d?.rect;
    if(!r)return {x:0,y:0,W:width,H:height};
    return {x:Math.round(r.x*width),y:Math.round((1-r.y-r.height)*height),W:Math.max(1,Math.round(r.width*width)),H:Math.max(1,Math.round(r.height*height))};
  }

  function lookOf(name,world){
    const {shader,blend}=world.geometry3d[name.slice(5)].material??{};
    return looks.of(shader,name,blend==='transparent'||blend==='additive',world.shader_materials?.[shader]?.attributes?.some(({name})=>name==='normal3'));
  }
  const planeOf=(name,world)=>lookOf(name,world).part?.plane;

  /** A mesh, how it looks and what the loops need to know, or null: hidden, or one of its pictures is not there yet. */
  function prepare(id,world,frame){
    const entry=world.geometry3d[id],material=entry.material??{},blend=material.blend??'opaque',blended=blend==='transparent'||blend==='additive';
    const definition=world.shader_materials?.[material.shader],look=lookOf('mesh:'+id,world);
    if(look.look==='hidden')return null;
    const mesh=meshes.read(id,world);mesh.name=material.shader??null;mesh.number=0;
    const {part}=look,mark=Boolean(part?.mark)||look.look==='disc'||look.look==='ring';
    if(mark)return {mesh,entry,look,additive:blend==='additive',mark};
    const texture=entry.texture?pictures.get(entry.texture):null;
    if(entry.texture&&!texture)return null;
    const lit=look.look==='lit'&&mesh.normal>=0,uniforms=definition?.uniforms;
    return {mesh,entry,look,mark:false,texture,data:null,cut:blend==='cutout'?255*(material.alpha_cutoff??.5):blended?0:30,wrap:material.address==='repeat',
      blend:blend==='additive'?ADD:blended?OVER:0,additive:blend==='additive',side:material.double_sided||mesh.billboard?0:frame.view.facing??1,linear:(material.filter??'linear')==='linear',
      colors:look.colors??'linear',fades:look.colors!=='none',sun:lit?sunOf(look,uniforms):null,tone:look.look==='tint'?toneOf(look,uniforms):null,
      pixel:part?.pixel?.(world,tools,texture&&tools.picture(entry.texture))??null,level:part?.plane,vertex:part?.vertex?cornersOf(mesh,part,world):null,copy:part?.copy&&!part.vertex?copyOf(mesh,part,world):null,
      bend:frame.view.flat?.5:Infinity};
  }
  // What a module's `copy` made of one, its corners as they are.
  function copyOf(mesh,part,world){
    return b=>{for(let m=0;m<16;m++)corner[m]=mesh.poses[b+m];mesh.number=b/16;part.copy(corner,mesh,world,tools);return corner;};
  }
  // What a module's `vertex` made of a copy: its corners as x, y, z, u, v, r, g, b, a, first the mesh's own, and the copy,
  // which it may change as well.
  const corner=new Float32Array(16);let made=new Float32Array(0);
  function cornersOf(mesh,part,world){
    const {vertices,stride,uv,count:n,poses}=mesh;
    if(made.length!==n*9)made=new Float32Array(n*9);
    const out=made,given={corners:out,copy:corner};
    return b=>{
      for(let i=0,j=0,k=0;i<n;i++,j+=stride,k+=9){
        out[k]=vertices[j];out[k+1]=vertices[j+1];out[k+2]=vertices[j+2];
        for(let m=0;m<6;m++)out[k+3+m]=vertices[j+uv+m];
      }
      for(let m=0;m<16;m++)corner[m]=poses[b+m];
      mesh.number=b/16;part.copy?.(corner,mesh,world,tools);part.vertex(out,mesh,corner,world,tools);
      return given;
    };
  }

  function drawSprites(layer,world,frame){
    frame.layers??=layersOf(world);
    painter.begin(context,frame.flat);
    for(const entity of frame.layers.get(layer)??[]){
      const name=entity.shader_material;
      painter.sprite(entity,looks.of(name,null,true),name?entity.sprite_uniforms??world.shader_materials?.[name]?.uniforms:null);
    }
    count.sprites+=painter.drawn;
  }
  function particlesAt(place,world,frame){
    if(!frame.particles){
      frame.particles=new Map();
      for(const particle of particleLayers(world).particles){const at=Math.fround(particlePlace(world,particle)),list=frame.particles.get(at);if(list)list.push(particle);else frame.particles.set(at,[particle]);}
    }
    return frame.particles.get(Math.fround(place))??[];
  }
  // What the list has and this surface does not draw: timed effects, and the engine's own 3D bodies.
  function skip(name,world){
    if(name.startsWith('fx:'))left.add('fx');
    else if(Object.keys(world.instances3d??{}).length||Object.keys(world.heightfields??{}).length||Object.values(world.entities??{}).some(({mesh3d})=>mesh3d))left.add(name);
  }

  // The scene pass of a declared pipeline may be off (docs/render-pipeline.md): the world is not drawn then.
  const listOf=world=>!world.render_pipeline||world.render_pipeline.passes.some(({kind,enabled})=>kind==='scene'&&enabled)?itemsOf(world):[];
  // On paper nothing has a depth: what is solid is painted from the farthest to the nearest, then the rest in its order.
  function paintedOrder(world,view){
    const items=listOf(world),solid=items.filter(item=>item.solid);
    const near=new Map(solid.map(({name})=>[name,name.startsWith('mesh:')?nearness(world.geometry3d[name.slice(5)],meshes.read(name.slice(5),world),view):-Infinity]));
    return [...solid.sort((a,b)=>near.get(a.name)-near.get(b.name)),...items.filter(item=>!item.solid)];
  }
  /** Draws with nothing outside of the picture's part of the canvas. */
  function inside({x,y,view:{W,H}},draws){
    const part=x||y||W!==canvas.width||H!==canvas.height;
    if(part){context.save();context.setTransform(1,0,0,1,0,0);context.beginPath();context.rect(x,y,W,H);context.clip();}
    try{draws();}finally{if(part)context.restore();}
  }

  function paintWorld(world,frame){
    const {page:view,x,y}=frame;
    context.setTransform(1,0,0,1,0,0);context.globalAlpha=1;context.globalCompositeOperation='source-over';
    if(hooks.alpha<1)context.clearRect(0,0,canvas.width,canvas.height);
    if(hooks.alpha>0){context.globalAlpha=hooks.alpha;context.fillStyle=hooks.background;context.fillRect(0,0,canvas.width,canvas.height);}
    if(module?.background){raster.resize(context,view.W,view.H);module.background(raster.pixels,view.W,view.H,world);raster.put(context,x,y);}
    painter.begin(context,view);
    inside(frame,()=>{for(const {name,place} of paintedOrder(world,view)){
      if(name.startsWith('mesh:')){
        const job=prepare(name.slice(5),world,frame);
        if(!job)continue;
        if(job.mark)count.marks+=drawMarks(context,job,view,{world,tools});
        else{painter.begin(context,view);painter.mesh(job);}
      }else if(name.startsWith('sprites:'))drawSprites(Number(name.slice(8)),world,frame);
      else if(name.startsWith('particles:')){painter.begin(context,view);count.particles+=drawParticles(particlesAt(place,world,frame),{view,pictures,painter,context});}
      else skip(name,world);
    }});
  }
  function rasterWorld(world,frame){
    const {view}=frame,marks=[],layers=[];
    raster.resize(context,view.W,view.H);raster.begin(frame.color);
    module?.background?.(raster.pixels,view.W,view.H,world);
    const items=listOf(world),floors=items.filter(({name})=>name.startsWith('mesh:')&&planeOf(name,world)!==undefined);
    // They are everywhere, so they come before what stands on them, the lowest first. What of the mesh is not in the floor
    // is drawn with the rest.
    for(const {name} of floors.sort((a,b)=>planeOf(a.name,world)-planeOf(b.name,world))){
      const {part}=lookOf(name,world);raster.plane(part.plane,part.pixel(world,tools,tools.picture(world.geometry3d[name.slice(5)].texture)),view);
    }
    for(const item of items){
      const {name,place}=item;
      if(name.startsWith('mesh:')){
        const job=prepare(name.slice(5),world,frame);
        if(!job)continue;
        if(job.mark){marks.push(job);continue;}
        if(job.texture)job.data=pictures.pixels(job.texture);
        if(job.tone&&job.data)job.data=outlineOf(job.data);
        raster.draw(job.mesh,job,view);
      }else if(name.startsWith('sprites:'))layers.push(Number(name.slice(8)));
      else if(name.startsWith('particles:'))count.particles+=drawParticles(particlesAt(place,world,frame),{view,pictures,raster});
      else skip(name,world);
    }
    if(frame.x||frame.y||view.W!==canvas.width||view.H!==canvas.height){context.setTransform(1,0,0,1,0,0);context.globalAlpha=1;context.globalCompositeOperation='source-over';context.fillStyle=hooks.background;context.fillRect(0,0,canvas.width,canvas.height);}
    raster.put(context,frame.x,frame.y);
    const seen=({x,y,scale})=>raster.clear(x-frame.x,y-frame.y,scale/view.focal);
    if(marks.length)inside(frame,()=>{for(const job of marks)count.marks+=drawMarks(context,job,frame.page,{world,tools},seen);});
    for(const layer of layers)drawSprites(layer,world,frame);
  }

  function draw(snapshot,drawOptions={}){
    const start=performance.now(),world=snapshot?.world??snapshot,dt=Number.isFinite(Number(drawOptions.dt))?Math.max(0,Number(drawOptions.dt)):last===null?0:Math.max(0,(start-last)/1000);
    last=start;
    if(world.projected_frame!==undefined||Object.keys(world.projected_geometry??{}).length)throw Error('PROJECTED_BACKEND_UNSUPPORTED: canvas2d requires the official Three WebGL or native projected adapter');
    hooks.run(snapshot,dt);pictures.begin();beginTools(world);left.clear();
    const mode=world.camera3d&&declared.draw!=='paint'?'raster':'paint',{x,y,W,H}=fit(mode,world);
    const frame={x,y,view:viewOf(world,W,H),page:viewOf(world,W,H,x,y),color:pixelOf(hooks.background,hooks.alpha),layers:null,particles:null,flat:null};
    frame.flat=frame.view.flat?frame.view:viewOf({camera:world.camera},canvas.width,canvas.height);
    count.frames++;count.draw=mode;count.sprites=count.particles=count.marks=0;
    if(mode==='raster')rasterWorld(world,frame);else paintWorld(world,frame);
    const counted=mode==='raster'||count.frames%FLUSH_EVERY===0;
    if(counted&&mode==='paint')probe.drawImage(canvas,0,0,1,1,0,0,1,1);
    count.ms=performance.now()-start;rates[mode].measured(counted?count.ms:null);
    return pictures.missing?DRAW_SKIPPED.world_assets_pending:DRAW_COMPLETED;
  }
  function drawOverlay(snapshot){
    const {overlay}=particleLayers(snapshot?.world??snapshot);
    if(!overlay&&!aboveDrawn)return {skipped:false,particles:0};
    above??=overlayCanvas(canvas,uiCanvas);
    const c=above.getContext('2d'),width=Math.max(1,Math.round((size?.w??16)*fullRatio())),height=Math.max(1,Math.round((size?.h??9)*fullRatio()));
    if(above.width!==width||above.height!==height){above.width=width;above.height=height;}else{c.setTransform(1,0,0,1,0,0);c.clearRect(0,0,width,height);}
    painter.begin(c,null);aboveDrawn=overlay?drawOverlayParticles(c,overlay,{pictures,painter}):0;
    return {skipped:false,particles:aboveDrawn};
  }
  if(typeof options.beforeRender==='function')hooks.attachPresentation({beforeRender:options.beforeRender});
  if(typeof options.onReady==='function')hooks.cleanup(await options.onReady(hooks.context(null,0)));
  return {
    implementation:'canvas2d',backend:'canvas2d',ui:null,uiCanvas,draw,drawOverlay,
    // The pictures of what may play over the UI, before the first burst.
    async overlayReady(effects){for(const effect of Object.values(effects??{}))if(effect?.layer==='overlay')for(const {texture} of effect.emitters??[])pictures.get(texture);await pictures.settled();},
    async ready(){await pictures.settled();},
    images:pictures.images,clearTextures:pictures.clear,attachPresentation:hooks.attachPresentation,animates:()=>hooks.size>0,
    isPresentationAvailable:()=>!context.isContextLost?.(),subscribePresentation:()=>()=>{},
    // The UI and what the game is told of its screen keep the full size, however few pixels the world has.
    pixelRatio:fullRatio,setPixelRatio(){},setBloom(){},setAO(){},resetMeasurements(){},usesGpuSprites:false,
    spriteResources:Object.freeze({prepare(){throw Error('SPRITE_RESOURCE_BACKEND_UNSUPPORTED');},reset(){},takeUpdates(){return {resources:[],appearances:[]};}}),
    metrics:()=>({raster:{backend:'canvas2d',webgl_fallback:false,context_antialias:null},sprite_resources:{supported:false},draw:count.draw,frames:count.frames,software_ms:count.ms,
      picture:[canvas.width,canvas.height],triangles:raster.triangles,sprites:count.sprites,particles:count.particles,marks:count.marks,particle_overlay:{particles:aboveDrawn},
      undeclared:looks.undeclared(),not_drawn:[...left].sort(),...pictures.metrics()}),
    dispose(){hooks.dispose();pictures.clear();uiCanvas.remove();above?.remove();},
  };
}
// The sprites to draw, by layer, in the order every player draws them.
function layersOf(world){
  const layers=new Map();
  for(const entity of Object.values(world.entities??{})){
    if(!entity.sprite||entity.sprite.visible===false)continue;
    const layer=entity.sprite.layer??0,list=layers.get(layer);if(list)list.push(entity);else layers.set(layer,[entity]);
  }
  for(const list of layers.values())list.sort(compareSpriteEntities);
  return layers;
}
