// The real stage and screen of the player (stage.mjs, screen.mjs) over a window the test resizes.
import {createStage} from '../stage.mjs';
import {createScreen} from '../screen.mjs';

/**
 * `rendererRatio` is the pixel ratio of the renderer there is, null before there is one. `f.window` is the browser's:
 * change its size, its ratio or `insets` (CSS pixels), then tell the stage.
 */
export async function openStage({width=800,height=600,devicePixelRatio=1,rendererRatio=null,display,running=true}={}){
 const window={innerWidth:width,innerHeight:height,devicePixelRatio,insets:[0,0,0,0]},frames=[],requests=[],accepted=[],ratios=[],errors=[],stopped=new AbortController();
 const side=name=>element=>parseFloat(element.style[name])||window[name==='width'?'innerWidth':'innerHeight'];
 const element=()=>({style:{removeProperty(name){delete this[name];}},append(){},setAttribute(){},
  get clientWidth(){return side('width')(this);},get clientHeight(){return side('height')(this);},
  getBoundingClientRect(){const {clientWidth:w,clientHeight:h}=this,left=parseFloat(this.style.left)||0,top=parseFloat(this.style.top)||0;return {left,top,width:w,height:h,right:left+w,bottom:top+h};}});
 const document={createElement:element,documentElement:element(),defaultView:window};
 window.getComputedStyle=()=>{const [paddingLeft,paddingTop,paddingRight,paddingBottom]=window.insets;return {paddingLeft,paddingTop,paddingRight,paddingBottom};};
 const canvas=Object.assign(element(),{ownerDocument:document}),layer=element();
 Object.defineProperties(globalThis,{window:{value:window,configurable:true},innerWidth:{get:()=>window.innerWidth,configurable:true},innerHeight:{get:()=>window.innerHeight,configurable:true},
  requestAnimationFrame:{value:callback=>frames.push(callback),configurable:true}});
 const session={running,async request(command){requests.push(command);return {world:{}};},accept:(...args)=>accepted.push(args)};
 const screen=createScreen({canvas,layer,startingState:()=>({world:{}})});
 const renderer={ratio:rendererRatio,pixelRatio(){return this.ratio;},setPixelRatio(value){ratios.push(value);this.ratio=value;},draw(){}};
 if(rendererRatio!==null)await screen.open({createReader:()=>({submit(){}}),create:async()=>renderer,dispose(){},available(){},switched(){}});
 const stage=createStage({canvas,layer,screen,session,redraw(){},stopped:stopped.signal,onError:error=>errors.push(error)});
 const project={config:{display}};stage.describe(project);
 return {stage,screen,window,canvas,layer,session,renderer,project,frames,requests,accepted,ratios,errors,stopped,flush(){for(const frame of frames.splice(0))frame();}};
}
