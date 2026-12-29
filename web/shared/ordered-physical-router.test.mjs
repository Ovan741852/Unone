import {test} from 'node:test';import assert from 'node:assert/strict';
import {createOrderedPhysicalQueue} from './ordered-physical-queue.mjs';
const {createOrderedPhysicalRouter}=await import(process.env.UNONE_ORDERED_ROUTER_SOURCE??new URL('./ordered-physical-router.mjs',import.meta.url));
class Target{
 listeners=new Map();addEventListener(k,fn){const a=this.listeners.get(k)??[];a.push(fn);this.listeners.set(k,a);}
 removeEventListener(k,fn){this.listeners.set(k,(this.listeners.get(k)??[]).filter(x=>x!==fn));}
 emit(type,extra={}){const e={type,target:this,preventDefault(){this.prevented=true;},stopPropagation(){},...extra};for(const fn of [...this.listeners.get(type)??[]])fn(e);return e;}
}
function setup(routes={}){
 const canvas=new Target(),win=new Target(),doc=new Target();let us=0,rect={left:10,top:20,width:100,height:50};
 const styles=new Map();canvas.style={getPropertyValue:k=>styles.get(k)?.value??'',getPropertyPriority:k=>styles.get(k)?.priority??'',setProperty:(k,value,priority='')=>styles.set(k,{value,priority}),removeProperty:k=>styles.delete(k)};
 Object.assign(canvas,{width:400,height:200,getBoundingClientRect:()=>rect});win.devicePixelRatio=2;doc.hidden=false;doc.hasFocus=()=>true;
 const q=createOrderedPhysicalQueue({epoch:3}),calls=[];
 const router=createOrderedPhysicalRouter({canvas,window:win,document:doc,queue:q,managePause:routes.managePause,nowUs:()=>++us,
  routePointer:(e,k,owner)=>{calls.push(k);return routes.pointer?.(e,k,canvas,owner)??owner??'game';},routeKey:e=>routes.key?.(e)??'game',routeWheel:e=>routes.wheel?.(e)??'game'});
 const rows=()=>q.lease().events;return{canvas,win,doc,q,router,calls,rows,setRect:r=>rect=r};
}
const pointer={pointerId:8,pointerType:'mouse',button:0,buttons:1,clientX:35,clientY:30,shiftKey:true};

test('a host resume during a GPU pause admits network rows but no controls',()=>{
 const {router,win,canvas,rows}=setup({managePause:false});
 router.activate();router.setPaused(true);
 win.emit('unone-host-resume');
 canvas.emit('pointerdown',pointer);
 win.emit('keydown',{code:'KeyA',location:0});
 router.network('message',1,'latest');
 assert.equal(router.report().admission,'suspended');
 router.setPaused(false);
 const events=rows();
 assert.equal(events.some(e=>e.kind==='pointer'||e.kind==='key'),false);
 assert.equal(events.at(-1).kind,'network');
 assert.equal(events.at(-1).data,'latest');
 router.dispose();
});

test('ordered canvas owns browser touch actions and restores only its own inline value',()=>{
 const s=setup();assert.equal(s.canvas.style.getPropertyValue('touch-action'),'none');
 s.router.dispose();assert.equal(s.canvas.style.getPropertyValue('touch-action'),'');
 const changed=setup();changed.canvas.style.setProperty('touch-action','pan-y','important');
 changed.router.dispose();assert.equal(changed.canvas.style.getPropertyValue('touch-action'),'pan-y');
 assert.equal(changed.canvas.style.getPropertyPriority('touch-action'),'important');
 const canvas=new Target(),win=new Target(),doc=new Target();let value='manipulation',priority='important';
 canvas.style={getPropertyValue:()=>value,getPropertyPriority:()=>priority,setProperty:(_k,v,p='')=>{value=v;priority=p;}};
 const router=createOrderedPhysicalRouter({canvas,window:win,document:doc,queue:createOrderedPhysicalQueue({epoch:1})});
 assert.equal(value,'none');assert.equal(priority,'');router.dispose();assert.equal(value,'manipulation');assert.equal(priority,'important');
});
test('actual router preserves reservation before nested capture, edge modifiers and continuous physical geometry',()=>{
 const s=setup({pointer:(e,k,c)=>{if(k==='down')c.emit('gotpointercapture',{pointerId:8});return 'engine_ui';}});
 s.canvas.emit('pointerdown',pointer);assert.equal(s.q.report().pending,0,'not admitted before READY');s.router.activate();
 s.canvas.emit('pointerdown',pointer);s.canvas.emit('pointermove',{...pointer,button:2,buttons:3,clientX:35.125,ctrlKey:true});
 const events=s.rows();assert.deepEqual(events.map(e=>e.kind),['reset','viewport','focus','pointer','capture','pointer']);
 assert.deepEqual(events.slice(3).map(e=>e.sequence),[4,5,6]);assert.equal(events[3].route,'engine_ui');
 assert.equal(events[3].point.x,100);assert.equal(events[3].point.y,40);assert.equal(events[5].point.x,100.5);
 assert.equal(events[3].modifiers.shift,true);assert.equal(events[5].modifiers.control,true);assert.equal(events[5].button,2);assert.equal(events[5].buttons,3);assert.deepEqual(s.calls,['down','move']);
});
test('a canvas with no size yet starts without a viewport row, and the first sized input or resize reports it',()=>{
 // A pane still opening: no drawing buffer and an empty box when the player activates.
 const s=setup();s.canvas.width=0;s.canvas.height=0;s.setRect({left:0,top:0,width:0,height:0});
 s.router.activate();
 s.canvas.emit('pointerdown',pointer);s.canvas.emit('wheel',{deltaX:0,deltaY:3,deltaZ:0,deltaMode:0,clientX:35,clientY:30});
 let events=s.rows();assert.deepEqual(events.map(e=>e.kind),['reset','focus'],'no viewport, and no pointer or wheel without a point');
 s.q.commit({profile:'ordered_physical_v1',epoch:3,through_sequence:events.at(-1).sequence});
 // Laid out: the resize reports the viewport, and input maps through it.
 s.canvas.width=400;s.canvas.height=200;s.setRect({left:10,top:20,width:100,height:50});s.win.emit('resize');
 s.canvas.emit('pointerdown',{...pointer,pointerId:9});
 events=s.rows();assert.deepEqual(events.map(e=>e.kind),['viewport','pointer']);assert.equal(events[0].viewport.revision,1);assert.equal(events[1].point.x,100);
 // Hidden again (a box of no size): the last mapping stands, nothing is reported.
 s.q.commit({profile:'ordered_physical_v1',epoch:3,through_sequence:events.at(-1).sequence});
 s.setRect({left:10,top:20,width:0,height:0});s.win.emit('resize');assert.equal(s.q.report().pending,0);
 // A box out of the viewport row's range (|x| over 1e9) is not described either, and does not end admission.
 s.setRect({left:2e9,top:20,width:100,height:50});s.win.emit('resize');assert.equal(s.q.report().pending,0);
 // A kept mapping of a tiny box maps a far release outside the row's range: it is held to the range, still outside.
 const t=setup();t.canvas.width=2048;t.canvas.height=200;t.setRect({left:0,top:0,width:0.001,height:50});t.router.activate();
 t.canvas.emit('pointerdown',{...pointer,clientX:0.0005,clientY:10});t.setRect({left:0,top:0,width:0,height:0});
 t.canvas.emit('pointerup',{...pointer,buttons:0,clientX:500,clientY:10});
 const up=t.rows().at(-1);assert.deepEqual([up.kind,up.phase,up.point.x,up.point.inside],['pointer','up',1e9,false]);
});
test('a canvas that gets its size with no resize or input is reported after the next drawn frame',()=>{
 const s=setup();s.canvas.width=0;s.canvas.height=0;s.setRect({left:0,top:0,width:0,height:0});
 s.router.syncViewport();assert.equal(s.q.report().pending,0,'nothing before READY');
 s.router.activate();s.router.syncViewport();
 // The renderer sizes its buffer and the pane lays out, with no window resize and only the keyboard in use.
 s.canvas.width=400;s.canvas.height=200;s.setRect({left:10,top:20,width:100,height:50});s.router.syncViewport();
 const events=s.rows();assert.deepEqual(events.map(e=>e.kind),['reset','focus','viewport']);assert.equal(s.router.report().viewport_revision,1);
 // Once a mapping exists the frame sync does nothing (resize and input keep it current).
 s.setRect({left:12,top:20,width:100,height:50});s.router.syncViewport();assert.equal(s.router.report().viewport_revision,1);
});
test('rect position alone changes mapping identity, raw wheel units and key rows retain source order',()=>{
 const s=setup({key:()=> 'engine_ui',wheel:()=> 'engine_ui'});s.router.activate();s.setRect({left:11,top:20,width:100,height:50});
 s.canvas.emit('wheel',{deltaX:2,deltaY:-3,deltaZ:4,deltaMode:1,clientX:35,clientY:30,altKey:true});
 s.win.emit('keydown',{code:'ShiftRight',location:2,repeat:false,isComposing:false,shiftKey:true,getModifierState:k=>k==='AltGraph'});
 const rows=s.rows();assert.deepEqual(rows.slice(3).map(e=>e.kind),['viewport','wheel','key']);assert.equal(rows[3].viewport.revision,2);
 assert.deepEqual([rows[4].delta_y,rows[4].unit,rows[4].point.x],[-3,'line',96]);assert.equal(rows[5].modifiers.alt_graph,true);assert.equal(rows[5].location,2);assert.equal(rows[5].route,'engine_ui');
});
test('network rows go in order, whatever the focus',()=>{
 const s=setup();s.router.activate();s.win.emit('blur');
 s.router.network('message',4,'hi');s.router.network('peer_leave',4);
 const rows=s.rows().filter(r=>r.kind==='network');assert.deepEqual(rows.map(r=>[r.kind,r.state,r.peer,r.data,r.route]),[['network','message',4,'hi','control'],['network','peer_leave',4,undefined,'control']]);
});
test('a function key is kept from the browser but its reload, full screen and tools keys are not',()=>{
 const s=setup();s.router.activate();let prevented=[];
 for(const code of ['F1','F4','F5','F11','F12','KeyA'])s.win.emit('keydown',{code,location:0,repeat:false,isComposing:false,preventDefault(){prevented.push(code);}});
 assert.deepEqual(prevented,['F1','F4']);
});
test('blur preserves queued edges and inserts one barrier; cancellation and lost capture do not duplicate release',()=>{
 const s=setup();s.router.activate();s.canvas.emit('pointerdown',pointer);s.canvas.emit('pointercancel',{...pointer,buttons:0});
 s.canvas.emit('lostpointercapture',{pointerId:8});s.win.emit('blur');s.win.emit('keydown',{code:'KeyA',location:0,repeat:false,isComposing:false});
 const rows=s.rows();assert.equal(rows.filter(e=>e.kind==='reset'&&e.scope==='pointer').length,1);
 assert.equal(rows.filter(e=>e.kind==='key').length,0);assert.equal(rows.filter(e=>e.kind==='pointer').length,2);
 assert.deepEqual(rows.slice(-2).map(e=>[e.kind,e.reason??e.focused]),[['focus',false],['reset','blur']]);
 s.router.dispose();const before=s.q.report().pending;s.win.emit('focus');s.canvas.emit('pointerdown',pointer);assert.equal(s.q.report().pending,before);
});
test('ordinary pointerup then capture loss has no synthetic cancel, active capture loss resets once',()=>{
 const s=setup();s.router.activate();s.canvas.emit('pointerdown',pointer);s.canvas.emit('pointerup',{...pointer,buttons:0});s.canvas.emit('lostpointercapture',{pointerId:8});
 s.canvas.emit('pointerdown',pointer);s.canvas.emit('lostpointercapture',{pointerId:8});s.canvas.emit('lostpointercapture',{pointerId:8});
 const rows=s.rows();assert.equal(rows.filter(e=>e.kind==='reset'&&e.reason==='lost_capture').length,1);assert.equal(rows.filter(e=>e.kind==='pointer'&&e.phase==='up').length,1);
});
test('first canvas down after editable focus restores game focus before admitting the down',()=>{
 const s=setup();s.router.activate();s.doc.emit('focusin',{target:{closest:()=>true}});s.canvas.emit('pointerdown',pointer);s.canvas.emit('pointerup',{...pointer,buttons:0});
 const rows=s.rows();assert.equal(rows.filter(e=>e.kind==='pointer'&&e.phase==='down').length,1);
 const down=rows.findIndex(e=>e.kind==='pointer');assert.equal(rows[down-1].kind,'focus');assert.equal(rows[down-1].focused,true);
});
test('signed browser IDs map to positive epoch IDs and reuse starts a fresh gesture after its capture tail',()=>{
 const s=setup();s.router.activate();s.canvas.emit('pointerdown',{...pointer,pointerId:-9});s.canvas.emit('gotpointercapture',{pointerId:-9});
 s.canvas.emit('pointerup',{...pointer,pointerId:-9,buttons:0});s.canvas.emit('lostpointercapture',{pointerId:-9});
 s.canvas.emit('pointerdown',{...pointer,pointerId:-9});const rows=s.rows().filter(e=>e.pointer_id!==undefined);
 assert.deepEqual(rows.map(e=>e.pointer_id),[1,1,1,1,2]);
});
test('UI gesture ownership remains through chord, outside movement and final up even after the hit disappears',()=>{
 let hit=true;const owners=[],s=setup({pointer:(e,k,c,owner)=>{owners.push(owner);return hit?'engine_ui':'game';}});s.router.activate();
 s.canvas.emit('pointerdown',pointer);hit=false;s.canvas.emit('pointermove',{...pointer,button:2,buttons:3,clientX:999});
 s.canvas.emit('pointerup',{...pointer,buttons:0,clientX:999});
 assert.deepEqual(s.rows().filter(e=>e.kind==='pointer').map(e=>e.route),['engine_ui','engine_ui','engine_ui']);assert.deepEqual(owners,[undefined,'engine_ui','engine_ui']);
});
test('capture/routing exception publishes a cancellation barrier then terminal fault without fake capture',()=>{
 const s=setup({pointer:()=>{throw Error('setPointerCapture failed');}});s.router.activate();assert.throws(()=>s.canvas.emit('pointerdown',pointer));
 assert.equal(s.q.report().pending,5);assert.match(s.q.report().fault,/ROUTE_FAILED/);assert.throws(()=>s.q.lease());
});
test('startup or resumed held pointer/repeated key never synthesizes a new game press',()=>{
 const s=setup();s.router.activate();s.canvas.emit('pointermove',{...pointer,button:-1});
 s.win.emit('keydown',{code:'KeyA',location:0,repeat:true,isComposing:false});
 const rows=s.rows();assert.deepEqual(rows.slice(3).map(e=>e.route),['host_ui','host_ui']);
});
test('source failure before row admission is still a visible terminal host fault',()=>{
 const s=setup();s.router.activate();s.canvas.focus=()=>{throw Error('focus failed');};
 assert.throws(()=>s.canvas.emit('pointerdown',pointer),/focus failed/);assert.match(s.q.report().fault,/TERMINAL/);
});
test('source key bookkeeping is bounded even for repeats without admitted starts',()=>{
 const s=setup();s.router.activate();for(let i=0;i<256;i++)s.win.emit('keydown',{code:'Fixture'+i,location:0,repeat:true,isComposing:false});
 assert.throws(()=>s.win.emit('keydown',{code:'Fixture256',location:0,repeat:true,isComposing:false}),/KEY_CAPACITY/);
});
test('a press before the previous capture tail ends that gesture with a reset and keeps input alive',()=>{
 const s=setup({pointer:(e,k,c)=>{if(k==='down')c.emit('gotpointercapture',{pointerId:8});return 'game';}});s.router.activate();
 s.canvas.emit('pointerdown',pointer);s.canvas.emit('pointerup',{...pointer,buttons:0});
 // The next press arrives before the browser reports the first capture loss.
 s.canvas.emit('pointerdown',pointer);s.canvas.emit('lostpointercapture',{pointerId:8});
 s.canvas.emit('pointerup',{...pointer,buttons:0});s.canvas.emit('lostpointercapture',{pointerId:8});
 assert.equal(s.q.report().fault,null,'input is never terminated');
 const rows=s.rows().filter(e=>['pointer','capture','reset'].includes(e.kind)&&!(e.kind==='reset'&&e.scope==='all'));
 assert.deepEqual(rows.map(e=>[e.kind,e.phase??e.reason??e.source,e.pointer_id]),[
  ['pointer','down',1],['capture','got',1],['pointer','up',1],
  ['reset','lost_capture',1],['pointer','down',2],['capture','got',2],['capture','lost',1],
  ['pointer','up',2],['capture','lost',2]]);
});
