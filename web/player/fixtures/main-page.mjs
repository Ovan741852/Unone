// The real main.js with its real modules on a page without a browser: a fake DOM, clock, GPU and simulation runtime.
// What decides a frame is real: clocks, playback lifecycle, render world, surface, UI layout, GPU UI, text and scroll
// hosts, cursor host, image broker, resource host. Only the world renderer, the runtime and three.js's calls are stand-ins.
import {readFileSync} from 'node:fs';
import * as THREE from '../../vendor/three/three.module.js';
import {createGpuUi} from '../../renderer/ui-gpu.js';
import {DRAW_COMPLETED} from '../../shared/player-completion.mjs';

const here=new URL('../',import.meta.url),drain=()=>new Promise(resolve=>setImmediate(resolve));
const settle=async()=>{for(let i=0;i<6;i++)await drain();};

/** One clock for timers, frames and `performance.now()`: nothing passes until the test says so. */
function createTime(){
 let now=0,serial=0;const queue=new Map(),frames=new Map();
 const add=(fn,ms=0,...args)=>{const id=++serial;queue.set(id,{at:now+Math.max(0,ms),fn:()=>fn(...args)});return id;};
 return {
  get now(){return now;},setTimeout:add,clearTimeout:id=>queue.delete(id),
  requestAnimationFrame:fn=>{frames.set(++serial,fn);return serial;},cancelAnimationFrame:id=>frames.delete(id),
  /** `count` displayed frames: the timers that are due, then what asked for the frame. */
  async frames(count=1,period=1000/60){
   for(let i=0;i<count;i++){
    const end=now+period;
    for(;;){
     let next=null;for(const [id,row]of queue)if(row.at<=end&&(!next||row.at<next[1].at))next=[id,row];
     if(!next)break;
     queue.delete(next[0]);now=Math.max(now,next[1].at);next[1].fn();await settle();
    }
    now=end;const due=[...frames.values()];frames.clear();for(const fn of due)fn(now);await settle();
   }
  },
 };
}

class Style{
 getPropertyValue(key){return this[key]??'';}getPropertyPriority(){return '';}
 setProperty(key,value){this[key]=value;}removeProperty(key){delete this[key];}
}
class Element{
 constructor(page,tag='div'){this.page=page;this.tagName=tag;this.style=new Style();this.dataset={};this.children=[];this.listeners=new Map();this.attributes={};
  this.width=300;this.height=150;this.value='';this.selectionStart=this.selectionEnd=0;this.hidden=false;this.tabIndex=-1;this.relList={supports:()=>false};}
 get ownerDocument(){return this.page.document;}
 // The canvases of the stage fill the window.
 get clientWidth(){return this.page.window.innerWidth;}get clientHeight(){return this.page.window.innerHeight;}
 getBoundingClientRect(){return {left:0,top:0,width:this.clientWidth,height:this.clientHeight,right:this.clientWidth,bottom:this.clientHeight};}
 addEventListener(type,fn){const list=this.listeners.get(type)??[];list.push(fn);this.listeners.set(type,list);}
 removeEventListener(type,fn){this.listeners.set(type,(this.listeners.get(type)??[]).filter(f=>f!==fn));}
 dispatchEvent(event){event.target??=this;for(const fn of [...this.listeners.get(event.type)??[]]){fn(event);if(event.stopped)break;}return true;}
 emit(type,props={}){return this.dispatchEvent({type,timeStamp:this.page.time.now,preventDefault(){},stopImmediatePropagation(){this.stopped=true;},...props});}
 append(...list){for(const child of list){child.parent=this;this.children.push(child);}}prepend(...list){for(const child of list){child.parent=this;this.children.unshift(child);}}
 replaceChildren(...list){this.children=[];this.append(...list);}
 remove(){if(this.parent)this.parent.children=this.parent.children.filter(child=>child!==this);this.parent=null;}
 setAttribute(key,value){this.attributes[key]=value;}getAttribute(key){return this.attributes[key]??null;}
 querySelector(){return null;}closest(){return null;}focus(){this.page.document.activeElement=this;}
 blur(){if(this.page.document.activeElement===this)this.page.document.activeElement=null;this.emit('blur');}
 setSelectionRange(start,end){this.selectionStart=start;this.selectionEnd=end;}
 setPointerCapture(){}releasePointerCapture(){}hasPointerCapture(){return false;}
 getContext(){
  const drawn=this.drawn??=[];
  return {canvas:this,setTransform(){},clearRect(){},save(){},restore(){},beginPath(){},rect(){},clip(){},fillText(){},strokeText(){},fillRect(){},drawImage:(...args)=>drawn.push(args),
   measureText:text=>({width:text.length*8,actualBoundingBoxAscent:8,actualBoundingBoxDescent:2}),getImageData:(_x,_y,w,h)=>({data:new Uint8ClampedArray(w*h*4)})};
 }
}

/** The parts of three.js's renderer the GPU UI uses, over a canvas whose buffer follows the window. */
function fakeThree(canvas,lost){
 const gl={isContextLost:lost,pixelStorei(){},texSubImage2D(){},getExtension:()=>null};
 return {autoClear:true,capabilities:{maxTextureSize:4096},getDrawingBufferSize:v=>v.set(canvas.width,canvas.height),getPixelRatio:()=>1,getContext:()=>gl,state:{bindTexture(){}},
  properties:{get:texture=>({__webglTexture:texture})},getScissorTest:()=>false,getRenderTarget:()=>null,getViewport:v=>v.set(0,0,canvas.width,canvas.height),setRenderTarget(){},setScissorTest(){},setViewport(){},initTexture(){},render(){}};
}

/**
 * Starts the player. `world()` gives the world the next tick publishes; `picture(url)` loads a picture (a promise);
 * `draw(frame, renderer)` is the world renderer's answer. `modules` replaces what main.js imports, by specifier: an object,
 * or a function of the fixture's own. `files` are the page's files (a value, or a function that answers the request) and
 * `early` those that index.html asked for; `listens`: the game has Game.onHide or Game.onShow; `elements` adds to what its page has, by selector; `answer(command, page)` is the runtime's own answer to a command.
 */
export async function openPlayer({world,picture=async()=>({naturalWidth:8,naturalHeight:8,width:8,height:8}),draw=()=>DRAW_COMPLETED,assets=[],presentation={},project={},source=null,uiUploadBudgetMs=1000,listens=false,renderer:extend=()=>({}),plan=null,onError=()=>{},
 modules:replaced={},files:given={},early=null,search='',metas=[],storage={getItem:()=>null,setItem(){}},answer=()=>undefined,elements={}}){
 const time=createTime(),page={time,renderers:[],requests:[],commands:[],steps:[],ended:[],actions:[],inputs:[],ticks:0,errors:[],info:[]};
 const window=new Element(page,'window'),document=new Element(page,'document');page.window=window;page.document=document;
 Object.assign(window,{innerWidth:1000,innerHeight:500,devicePixelRatio:1,playerBoot:0});
 // Element's clientWidth reads the window; the window's own must not.
 Object.defineProperty(window,'clientWidth',{value:0});Object.defineProperty(window,'clientHeight',{value:0});
 const element=(tag,id)=>{const e=new Element(page,tag);e.id=id;return e;};
 const canvas=element('canvas','game'),layer=element('div','ui-layer'),body=element('body','body'),head=element('head','head'),root=element('html','html'),screen=element('div','unone-startup');
 const runtime=element('meta','runtime');runtime.content='runtime.js';
 const known={...elements,'#game':canvas,'#ui-layer':layer,'#unone-startup':screen,'meta[name="unone-runtime"]':runtime};
 Object.assign(document,{defaultView:window,documentElement:root,body,head,hidden:false,baseURI:'https://player.test/',activeElement:null,fonts:{check:()=>true,add(){},delete(){},load:async()=>[]},
  querySelector:selector=>known[selector]??null,querySelectorAll:selector=>selector.includes('unone-image-assets')?metas:[],createElement:tag=>new Element(page,tag),hasFocus:()=>true});
 window.getComputedStyle=()=>({paddingLeft:'0',paddingTop:'0',paddingRight:'0',paddingBottom:'0'});window.document=document;
 Object.assign(page,{canvas,layer,body,click(x,y,id=1){const at={pointerId:id,pointerType:'mouse',button:0,buttons:1,clientX:x*window.innerWidth/100,clientY:(100-y)*window.innerHeight/100};canvas.emit('pointerdown',at);canvas.emit('pointerup',{...at,buttons:0});}});

 const files={'content/project.json':{config:{name:'page',systems:{audio:false}},scene:{entities:[]},...project},'content/assets.json':{version:1,assets},'content/presentation.json':presentation,...given};
 if(early)window.unoneContent=early;
 const globals={window,document,navigator:{},location:{search,pathname:'/'},innerWidth:1000,innerHeight:500,localStorage:storage,unoneContent:early??undefined,IntersectionObserver:undefined,ResizeObserver:undefined,
  requestAnimationFrame:time.requestAnimationFrame,cancelAnimationFrame:time.cancelAnimationFrame,setTimeout:time.setTimeout,clearTimeout:time.clearTimeout,
  CustomEvent:class{constructor(type,options){this.type=type;this.detail=options?.detail;}},
  fetch:async(url,options)=>{const path=new URL(url).pathname.slice(1),value=files[path];if(typeof value==='function')return value(options);return {ok:value!==undefined,status:value===undefined?404:200,json:async()=>structuredClone(value)};},
  performance:{now:()=>time.now,timeOrigin:0,getEntriesByType:()=>[],getEntriesByName:()=>[],mark(){},measure(){}}};
 for(const [key,value]of Object.entries(globals))Object.defineProperty(globalThis,key,{value,configurable:true,writable:true});
 for(const type of ['resize'])window.addEventListener(type,()=>{globalThis.innerWidth=window.innerWidth;globalThis.innerHeight=window.innerHeight;});

 // The runtime: each tick publishes the world the test wants now.
 let frame=0;const publish=()=>({world:{entities:{},...structuredClone(world(page)),frame:++frame},...(plan&&frame===1?{sprite_resource_plan:structuredClone(plan)}:{})});
 const backend={kind:'main',report:()=>({execute_ms:0,pack_ms:0,visibility_hooks:listens}),memory:batch=>page.bytes?.(batch),close(){page.closed=true;page.ended.push('runtime');},
  async request(command){page.requests.push(command.kind);page.commands.push(command);
   const own=answer(command,page);if(own!==undefined)return own;
   if(command.kind==='tick'){page.ticks++;page.actions.push(...Object.keys(command.input.actions??{}));page.inputs.push(command.input);}
   const value=publish(),rows=command.input?.physical;if(rows)value.world.physical_input_receipt={profile:rows.profile,epoch:rows.epoch,through_sequence:rows.through_sequence};
   return value;}};
 const stubs={
  '../shared/runtime-backend.mjs':{createRuntimeBackend:async options=>{page.steps.push('core');page.runtimeOptions=options;return backend;},picksWorker:()=>true,warmWorker(){page.steps.push('worker');}},
  '../shared/asset-encoding.js':real=>({...real,
   createAssetCatalog:(...args)=>{page.steps.push('catalog');return real.createAssetCatalog(...args);}}),
  '../shared/image-broker.js':real=>({...real,
   createImageAssetBroker(catalog,options){
    page.steps.push('broker');
    const broker=real.createImageAssetBroker(catalog,{...options,createAhead:null,loadImage:url=>picture(String(url),page),inspectImage:async()=>({format:'png',width:8,height:8})});
    return page.images={...broker,groups:broker.groups,prepareScene:(...args)=>{page.steps.push('prepare');return broker.prepareScene(...args);},dispose(){page.ended.push('images');broker.dispose();}};
   }}),
  '../shared/runtime-core.mjs':{prefetchRuntime(){page.steps.push('warm');}},
  '../renderer/open-surface.js':{THREE_LIBRARY_URL:'three.js',async createSurfaceRenderer(target,options){
   const state={canvas:target,options,lost:false,frames:[],disposed:false,listeners:new Set()};
   const three=fakeThree(target,()=>state.lost),fit=()=>{target.width=window.innerWidth;target.height=window.innerHeight;};fit();
   const ui=createGpuUi(THREE,three,{createSurface:()=>new Element(page,'canvas'),available:()=>!state.lost,uploadBudgetMs:uiUploadBudgetMs});
   const renderer={usesGpuSprites:true,ui,metrics:()=>({raster:{},draws:state.frames.length}),setBloom(){},setAO(){},resetMeasurements(){},ready:async()=>{},images:()=>({loading:[],failed:[]}),pixelRatio:()=>1,setPixelRatio(){},
    isPresentationAvailable:()=>!state.lost&&!state.disposed,animates:()=>state.animated===true,subscribePresentation:fn=>{state.listeners.add(fn);return()=>state.listeners.delete(fn);},
    draw(value,drawing){fit();state.frames.push({at:time.now,world:value.world,drawing});return draw(value,state,page);},drawOverlay:()=>({skipped:false,particles:0}),
    dispose(){state.disposed=true;page.ended.push('renderer');ui.dispose();},...extend(state,page)};
   state.renderer=renderer;state.lose=value=>{state.lost=value;options.onSurfaceChange?.(!value);};page.renderers.push(state);return renderer;
  }},
 };
 const text=(source??readFileSync(new URL('main.js',here),'utf8')).replace(/\r\n/g,'\n'),modules={},names=[];
 const code=text.replace(/^import (.+?) from '([^']+)';$/gm,(_all,what,from)=>{names.push(from);return what.startsWith('* as ')?`const ${what.slice(5)}=__modules['${from}'];`:`const ${what}=__modules['${from}'];`;});
 for(const from of new Set(names)){
  let module=await import(new URL(from,here).href);
  for(const own of [stubs[from],replaced[from]])if(own)module=typeof own==='function'?own(module,page):own;
  modules[from]=module;
 }
 const logs=console.error;console.error=(...args)=>page.errors.push(args.map(value=>String(value?.message??value)).join(' '));
 const info=console.info;console.info=text=>page.info.push(String(text));
 page.leave=()=>window.emit('pagehide',{persisted:false});
 page.dispose=()=>{page.leave();console.error=logs;console.info=info;};
 onError(page);
 // What the assertions look at, out of the module's own scope.
 page.host=new Function('__modules',`"use strict";${code}\nreturn {playback,ui,completion,get scheduler(){return scheduler;}};`)(modules);
 await settle();
 page.opened=async(limit=2000)=>{for(let i=0;i<limit&&!page.host.scheduler&&!body.dataset.playerError;i++)await time.frames(1);if(body.dataset.playerError)throw Error(body.dataset.playerError);return page;};
 page.show=visible=>{document.hidden=!visible;document.emit('visibilitychange');};
 page.settle=settle;
 return page;
}
