// Own input independently of the GPU and paint caches. Only a completed
// presentation may swap the camera and hit regions seen by subsequent events.
const actionNode=n=>n.kind==='button'||n.kind==='combobox'||n.kind==='input_region';
const dragNode=n=>n.kind==='slider'&&n.drag;
const inputNode=n=>actionNode(n)||dragNode(n)||n.kind==='text_input';
const inside=(r,x,y)=>x>=r.x&&y>=r.y&&x<r.x+r.width&&y<r.y+r.height;
const hit=(n,x,y)=>inside(dragNode(n)?n.drag.hit_rect:n.rect,x,y)&&(!n.clip||inside(n.clip,x,y));
const dragSignature=n=>JSON.stringify([n.rect,n.drag,n.clip,n.action]);
const sliderRatio=(drag,x,y)=>{
  const r=drag.track_rect,value=drag.axis==='vertical'?(y-r.y)/r.height:(x-r.x)/r.width;
  const ratio=Math.max(0,Math.min(1,value));return drag.reverse?1-ratio:ratio;
};
export function pointerRouter({onAction=()=>{},onSlider=()=>{}}={},flattenUi){
  let nodes=[],disposed=false;const captured=new Map(),holds=new Map(),sliderOwners=new Map(),released=new Set();
  function release(id,phase){const c=captured.get(id);if(!c)return false;captured.delete(id);
    if(c.drag){sliderOwners.delete(c.id);onSlider({id:c.id,phase:phase==='up'?'end':'cancel',ratio:c.ratio});}
    if(c.action){const count=(holds.get(c.action)??1)-1;if(count>0)holds.set(c.action,count);else{holds.delete(c.action);onAction({action:c.action,phase,nodeId:c.id,pointerId:id});}}return true;}
  function setNodes(next){if(disposed)throw Error('UI_DISPOSED');nodes=next;for(const [pointer,c]of captured){const n=nodes.find(n=>n.id===c.id);
    if(c.drag?(!dragNode(n??{})||n.drag.enabled===false||dragSignature(n)!==c.signature):c.action&&(!n||!actionNode(n)||n.action!==c.action)){release(pointer,'cancel');captured.set(pointer,{id:c.id,action:null,shared:c.shared});}}}
  function findNode(x,y,interactive){for(let i=nodes.length-1;i>=0;i--){const n=nodes[i];if((interactive?inputNode(n):!['panel','image_batch'].includes(n.kind))&&hit(n,x,y))return n;}return null;}
  function route({kind,pointerId=0,x,y}){
    if(disposed)return false;
    if(released.has(pointerId)){if(kind==='down')released.delete(pointerId);else{if(kind==='up'||kind==='cancel')released.delete(pointerId);return true;}}
    const c=captured.get(pointerId);
    if(c?.drag&&(kind==='move'||kind==='up')&&Number.isFinite(x)&&Number.isFinite(y)){
      c.ratio=sliderRatio(c.drag,x,y);if(kind==='move')onSlider({id:c.id,phase:'drag',ratio:c.ratio});
    }
    if(kind==='cancel'||kind==='up'){const owned=release(pointerId,kind);if(owned&&kind==='cancel')released.add(pointerId);return owned;}
    if(c)return true;
    if(kind!=='down')return false;
    const node=findNode(x,y,true);
    // Old slider leaves remain passthrough. Official model sliders declare
    // drag geometry, own the complete stream, and never send world pointers.
    // Decorative leaves do not obscure semantic controls underneath them.
    if(!node)return false;
    if(dragNode(node)){
      if(node.drag.enabled===false||sliderOwners.has(node.id)){captured.set(pointerId,{id:node.id,action:null});return true;}
      const ratio=sliderRatio(node.drag,x,y);captured.set(pointerId,{id:node.id,drag:node.drag,ratio,signature:dragSignature(node)});sliderOwners.set(node.id,pointerId);
      onSlider({id:node.id,phase:'start',ratio});return true;
    }
    const action=actionNode(node)?node.action:null;captured.set(pointerId,{id:node.id,action,shared:node.kind==='input_region'&&node.share_pointer===true});
    if(action){const count=holds.get(action)??0;holds.set(action,count+1);if(!count)onAction({action,phase:'down',nodeId:node.id,pointerId});}
    return true;
  }
  const api={
    setTree(tree,imageBatches){setNodes(flattenUi(tree,imageBatches));},
    // share(kind) runs for each event of a press held by an input_region with share_pointer, until the press ends, also
    // when the region leaves the tree meanwhile: the host then moves the game's pointer with it.
    pointer(event){
      const id=event.pointerId??0,before=captured.get(id)?.shared,owned=route(event);
      if(before||captured.get(id)?.shared)event.share?.(event.kind);
      return owned;
    },
    releaseAll(){for(const id of [...captured.keys()]){release(id,'cancel');released.add(id);}},
    hitTest(x,y){const n=findNode(x,y,true)??findNode(x,y,false);return n?{nodeId:n.id,action:actionNode(n)?n.action:null,...(dragNode(n)?{kind:'slider',sliderDrag:true}:n.kind==='text_input'?{kind:'text_input'}:{})}:null;},
    get capturedPointers(){return [...captured.keys()];},
    dispose(){if(disposed)return;api.releaseAll();disposed=true;nodes=[];captured.clear();holds.clear();sliderOwners.clear();released.clear();},
  };
  // Prepared leaves are passed only within this module, never cached by caller
  // tree identity. Public setTree still validates and projects every call.
  return {api,setNodes};
}
export function createPresentedInput(options){
  const {api,setNodes}=pointerRouter(options);
  let pending=null,committed=null,view=null;
  return Object.freeze({
    // Canvas and GPU presenters can reuse their own layout objects. Capture
    // only hit geometry and control metadata, once per composition change.
    layout(nodes){
      pending=nodes.map(({kind,id,action,share_pointer,rect,clip,drag})=>({
        kind,id,action,share_pointer,rect:{...rect},clip:clip&&{...clip},
        drag:drag&&{...drag,hit_rect:{...drag.hit_rect},track_rect:{...drag.track_rect}},
      }));
    },
    commit(snapshot){
      if(pending && pending!==committed){setNodes(pending);committed=pending;}
      view=Object.freeze({world:Object.freeze({camera:snapshot.world.camera})});
    },
    get view(){return view;},
    pointer:api.pointer,hitTest:api.hitTest,releaseAll:api.releaseAll,
    dispose(){pending=committed=view=null;api.dispose();},
  });
}
