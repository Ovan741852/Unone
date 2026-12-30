// The player's real controls (controls.mjs) over a page of the test's own: a canvas, a window, a document.
import {createControls} from '../controls.mjs';
import {createHostInput} from '../../shared/host-input.js';

/** The listeners of a canvas, a window or a document. */
export class Target{
 events=new Map();
 addEventListener(type,fn){this.events.set(type,[...this.events.get(type)??[],fn]);}
 removeEventListener(type,fn){this.events.set(type,(this.events.get(type)??[]).filter(own=>own!==fn));}
 emit(type,patch={}){
  this.onEmit?.(type);
  const event={type,target:this,preventDefault(){},stopPropagation(){},...patch};
  for(const fn of [...this.events.get(type)??[]])fn(event);
 }
 dispatchEvent(event){this.emit(event.type,event);}
}

const none=()=>false,stage=()=>Object.assign(new Target(),{width:200,height:100,getBoundingClientRect:()=>({left:0,top:0,width:200,height:100})});
/**
 * `hits` is what a press hits ({view, hitTest, pointer, releaseAll}); `text` and `scroll` add to hosts that take nothing.
 * With a `profile` input goes through the ordered queue.
 */
export function openControls({canvas=stage(),window=new Target(),document=new Target(),navigator={},hits={},text={},scroll={},profile,playing=()=>true}={}){
 for(const [key,value] of Object.entries({window,document,navigator}))Object.defineProperty(globalThis,key,{value,configurable:true,writable:true});
 const errors=[],reports=[],host=createHostInput();
 let idle=false;
 const input=Object.create(host,{consumeFrame:{value:()=>idle?{actions:{},pointer:host.pointer}:host.consumeFrame()}});
 const ui={
  hits:Object.assign(hits,{view:hits.view??{world:{camera:{position:{x:0,y:0},view_height:100,zoom:1}}},hitTest:hits.hitTest??(()=>null),pointer:hits.pointer??none,releaseAll:hits.releaseAll??(()=>{})}),
  text:{pointer:none,routeKey:none,setExternalInput(){},suspend(){},...text},
  scroll:{pointer:none,routeKey:none,routeWheel:none,setExternalInput(){},cancel(){},...scroll},
 };
 const controls=createControls({canvas,screen:{size:()=>canvas},ui,input,completion:{},playing,unlock(){},onReport:report=>reports.push(report),onError:error=>errors.push(error)});
 controls.use(profile);
 return {controls,canvas,window,document,ui,input,errors,
  /** The state of the ordered queue now. */
  report(){controls.publish();return reports.at(-1);},
  /** The ordered rows a tick would take now; the browser's input waits. */
  rows(){idle=true;try{return controls.take().frame.physical.events;}finally{idle=false;}}};
}
