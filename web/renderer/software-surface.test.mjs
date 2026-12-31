import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createSoftwareRenderer} from './software-surface.js';
import {createThreeRenderer} from './three.js';
import {DRAW_COMPLETED,DRAW_SKIPPED} from '../shared/player-completion.mjs';
import {assets,at,mesh,page,picture,square} from './fixtures/canvas2d.mjs';

const {scenes,sprites}=JSON.parse(readFileSync(new URL('../../tests/fixtures/picture-list.json',import.meta.url),'utf8'));
const BACK=[17,24,39,255],white=picture('white',['w'],{w:[255,255,255]});
const camera={position:{x:0,y:0},view_height:10,zoom:1},eye={position:{x:0,y:0,z:10},target:{x:0,y:0,z:0},up:{x:0,y:1,z:0},fov_degrees:60};
// The scenes only say where a copy is.
const posed=placements=>Object.fromEntries(Object.entries(placements??{}).map(([id,{transforms,...rest}])=>[id,{...rest,transforms:transforms.map(({position:{x,y,z}})=>at(x,y,z))}]));
async function surface(withoutGpu={},{size=[40,40],pictures={},...options}={}){
 const canvas=page(...size),broker=assets(pictures),renderer=await createSoftwareRenderer(canvas,{withoutGpu,getImageAssets:()=>broker,...options});
 return {canvas,broker,renderer,draw:(world,rest)=>renderer.draw({camera,...world},rest),log:()=>canvas.getContext('2d').log};
}

// A particle comes after the last order below it, or before all.
const placeOf=(items,{position:{z},additive})=>items.map(([name,place])=>[name.split(':'),place]).filter(([[kind,layer,light]])=>kind==='particles'&&light===(additive?'a':'n')&&(layer===''||Number(layer)<=z*1000+1e-6||layer==='-21')).at(-1)?.[1];

test('the software surface draws what is blended in the order of the shared list',async()=>{
 for(const {name,world,items} of scenes){
  // Every mesh is a square of a colour of its own, every layer a picture of its own; particles are told by their light.
  // What is blended with a shader is left out here: only the game can say how it looks.
  const names=items.map(([item])=>item),solid=items.filter(([,place])=>place===undefined).map(([item])=>item),shaded=item=>world.geometry3d?.[item.slice(5)]?.material?.shader!==undefined,drawable=names.filter(item=>/^(mesh|sprites|particles)/.test(item)&&!solid.includes(item)&&!shaded(item)),geometry3d={},colours={};
  Object.entries(world.geometry3d??{}).forEach(([id,entry],i)=>{colours[`rgb(${i*9+99},0,0)`]='mesh:'+id;geometry3d[id]={...square(1,{colour:[((i*9+99)/255*.947867+.0521327)**2.4,0,0,1]}),...entry};});
  const entities=Object.fromEntries(Object.entries(world.entities??{}).map(([id,entity])=>[id,entity.sprite?{transform:{x:0,y:0},scale:{x:1,y:1},...entity,sprite:{...entity.sprite,asset:'layer'+entity.sprite.layer}}:entity]));
  const pictures=Object.fromEntries(Object.values(entities).filter(e=>e.sprite).map(({sprite})=>[sprite.asset,{...white,name:'sprites:'+sprite.layer}]));
  const particles=world.particles?.map(p=>({size:1,color:[1,1,1,1],sprite_shape:'diamond',...p,place:placeOf(items,p)}));
  const picture=Object.fromEntries(items.map(([item,place])=>[item,place===undefined?{place:0,solid:true}:{place}])),{draw,log}=await surface({draw:'paint'},{pictures});
  draw({...world,picture,geometry3d,geometry3d_placements:posed(world.geometry3d_placements),entities,particles});
  const seen=log().flatMap(([kind,what])=>kind==='path'?[colours[what]]:kind==='image'?[what==='canvas'?'particles':what]:[]);
  assert.deepEqual(new Set(seen.slice(0,solid.filter(item=>item.startsWith('mesh')).length)),new Set(solid.filter(item=>item.startsWith('mesh'))),name+': what is solid comes first');
  const blended=seen.filter(item=>!solid.includes(item));
  assert.deepEqual(blended.filter((item,i)=>item!==blended[i-1]),drawable.map(item=>item.replace(/^(particles).*/,'$1')).filter((item,i,all)=>item!==all[i-1]),name);
 }
});

test('sprites of one layer cover each other in the order of every player',async()=>{
 const entities=Object.fromEntries(sprites.map(([id,layer,order])=>[id,{id,transform:{x:0,y:0},scale:{x:1,y:1},sprite:{asset:id,layer,order}}]).reverse());
 const {draw,log}=await surface({},{pictures:Object.fromEntries(sprites.map(([id])=>[id,{...white,name:id}]))});
 draw({entities});assert.deepEqual(log().filter(([kind])=>kind==='image').map(([,name])=>name),sprites.map(([id])=>id));
});

test('with a 3D camera what is solid comes first, then the blended meshes in their order, and sprites over all of it',async()=>{
 const seen=[],module={materials:{'mesh:*':{vertex(out,mesh){seen.push(mesh.id);}}}};
 const scene=scenes.find(({name})=>name.startsWith('a 3D camera sees')),geometry3d=Object.fromEntries(Object.entries(scene.world.geometry3d).map(([id,entry])=>[id,{...square(),...entry}]));
 const {draw,renderer,canvas}=await surface({code:module},{pictures:{a:white}});
 draw({...scene.world,geometry3d,geometry3d_placements:posed(scene.world.geometry3d_placements),picture:Object.fromEntries(scene.items.map(([item,place])=>[item,place===undefined?{place:0,solid:true}:{place}])),entities:{s:{transform:{x:0,y:0},scale:{x:1,y:1},sprite:{asset:'a'}}}});
 assert.deepEqual(seen,scene.items.map(([item])=>item).filter(item=>item.startsWith('mesh:')).map(item=>item.slice(5)));
 assert.equal(renderer.metrics().draw,'raster');assert.deepEqual(canvas.at(canvas.width/2|0,canvas.height/2|0),[255,255,255,255]);
});

test('a picture that is not there yet leaves a hole, and the frame says that it is not whole',async()=>{
 const {draw,renderer,broker,canvas}=await surface({},{pictures:{there:white,late:null}});
 const world={geometry3d:{m:square(4,{texture:'late'})},entities:{s:{transform:{x:-4,y:0},scale:{x:1,y:1},sprite:{asset:'there'}}}};
 assert.equal(draw(world),DRAW_SKIPPED.world_assets_pending);assert.deepEqual(renderer.images(),{loading:['late'],failed:[]});
 assert.deepEqual([canvas.at(20,20),canvas.at(4,20)],[BACK,[255,255,255,255]]);
 Object.assign(broker.leases.find(({id})=>id==='late'),{state:'ready',image:white});
 assert.equal(draw(world),DRAW_COMPLETED);assert.deepEqual(renderer.images(),{loading:[],failed:[]});assert.deepEqual(canvas.at(20,20),[255,255,255,255]);
 // What nobody shows any more is given back.
 for(let i=0;i<200;i++)draw({});
 assert.ok(broker.leases.every(({released})=>released===1));
});

test('a picture that failed is named, and does not end the game',async()=>{
 const broken={acquire:()=>({state:'error',error:Error('gone'),promise:Promise.reject(Error('gone')),release(){}})},{draw,renderer}=await surface({},{getImageAssets:()=>broken});
 draw({geometry3d:{m:square(4,{texture:'x'})}});await renderer.ready();
 assert.deepEqual(renderer.images(),{loading:[],failed:[{id:'x',error:'gone'}]});
});

test('without a word from the game shaders are guessed: solid ones by their light, blended ones left out and named',async t=>{
 const warned=t.mock.method(console,'warn',()=>{});
 const shader_materials={toy:{attributes:[{name:'normal3',size:3}],uniforms:{sunDir:[0,0,1]}},bare:{},glow:{}},{draw,renderer,canvas}=await surface();
 const corners=[[-1,-1],[1,-1],[1,1],[-1,1]],lit=(x,normal)=>mesh(corners.map(([a,b])=>[a+x,b,0,0,0,.2,0,0,1,...normal]),[0,1,2,0,2,3],{material:{shader:'toy'}});
 const world={shader_materials,geometry3d:{front:lit(-3,[0,0,1]),back:lit(0,[0,0,-1]),bare:square(1,{material:{shader:'bare'}}),glow:square(9,{material:{shader:'glow',blend:'additive',order:1}})},geometry3d_placements:{bare:{transforms:[at(3,0)]}}};
 draw(world);
 const [bright]=canvas.at(8,20),[dark]=canvas.at(20,20);assert.ok(bright>dark&&dark>70,`${bright} ${dark}`);assert.deepEqual(canvas.at(32,20),[255,255,255,255]);
 draw(world);assert.deepEqual(renderer.metrics().undeclared,['bare','glow','toy']);assert.deepEqual(canvas.at(1,1),BACK);
 assert.deepEqual(warned.mock.calls.map(({arguments:[text]})=>text.split(';')[0]).sort(),['WITHOUT_GPU_UNDECLARED: bare looks plain','WITHOUT_GPU_UNDECLARED: glow looks hidden','WITHOUT_GPU_UNDECLARED: toy looks lit']);
});

test('looks go by mesh before material, and by a whole name before the beginning of one',async()=>{
 const look=color=>({look:'disc',color}),geometry3d=Object.fromEntries(['a','b','c','d'].map((id,i)=>[id,square(2,{material:{shader:id==='d'?'glint':'glow',blend:'additive'},texture:undefined})]));
 const {draw,canvas,renderer}=await surface({looks:{'mesh:a':look('#f00'),'mesh:*':'hidden'}});
 draw({geometry3d});assert.deepEqual(canvas.at(20,20),[255,24,39,255]);assert.deepEqual(renderer.metrics().undeclared,[]);
 const other=await surface({looks:{'gl*':look('#f00'),glint:look('#0f0'),'g*':look('#00f')}});
 other.draw({geometry3d:{c:geometry3d.c,d:geometry3d.d},geometry3d_placements:{c:{transforms:[at(-3,0)]},d:{transforms:[at(3,0)]}}});
 assert.deepEqual([other.canvas.at(8,20),other.canvas.at(32,20)],[[255,24,39,255],[17,255,39,255]]);
 await assert.rejects(surface({looks:{a:'shiny'}}),/WITHOUT_GPU_INVALID: look of a/);
 await assert.rejects(surface({code:{materials:{a:{paint(){}}}}}),/WITHOUT_GPU_INVALID: module material a/);
});

test('a disc is as large as its mesh and lies in its plane, with its edge; a ring is open in the middle',async()=>{
 const {draw,canvas}=await surface({looks:{'mesh:d':{look:'disc',color:'#fff',edge:'#f00'},'mesh:r':{look:'ring',color:'#0f0'}}});
 draw({geometry3d:{d:square(4),r:square(4)},geometry3d_placements:{d:{transforms:[at(-2.5,0)]},r:{transforms:[at(2.5,0)]}}});
 assert.deepEqual([canvas.at(10,20),canvas.at(1,1),canvas.at(30,20)],[[255,255,255,255],BACK,BACK]);
 assert.deepEqual(canvas.at(2,10),BACK);
});

test('a module makes pixels, corners, a floor and marks; a mark behind something solid is not seen',async()=>{
 const seen=[],module={background(pixels){pixels.fill(0xff000001);},materials:{
  dots:{pixel:(world,tools)=>(u,v,r)=>u<.5?tools.rgba(255*r,255,0):0},
  wide:{vertex(out,mesh,copy){for(let i=0;i<out.length;i+=9)out[i]*=2;copy[12]=0;}},
  ground:{plane:-2,pixel:(world,tools,picture)=>(u,v,r)=>r===undefined?u<-1?0:tools.rgba(9,99,9):tools.rgba(picture.width,0,99)},
  sign:{mark(ctx,place,copy,world,tools){seen.push([place.x,place.y,place.corner(1,0,0)[0]>place.x,tools.numbers('n')[1]]);}},
 }};
 // A floor and a wall in one mesh: the floor has no end, the wall is where it is.
 const quad=(...at)=>at.map(([x,y,z])=>[x,y,z,0,0,1,1,1,1]),room=mesh([...quad([-9,-2,-9],[9,-2,-9],[9,-2,3],[-9,-2,3]),...quad([2,-1,0],[4,-1,0],[4,1,0],[2,1,0])],[0,1,2,0,2,3,4,5,6,4,6,7],{texture:'dot',material:{shader:'ground',double_sided:true}});
 const world={camera3d:eye,data_textures:{n:{format:'r32f',data:Buffer.from(new Float32Array([1,2]).buffer).toString('base64')}},geometry3d:{
  dots:square(2,{material:{shader:'dots'}}),wide:square(1,{material:{shader:'wide'}}),ground:room,sign:square(1,{material:{shader:'sign',blend:'transparent'}})},
  geometry3d_placements:{wide:{transforms:[at(0,3)]},sign:{transforms:[at(0,3.9,-3),at(3,3.9,-3)]}}};
 const {draw,canvas,renderer}=await surface({module:'m.js',code:module},{size:[200,200],pictures:{dot:white}});draw(world);
 const pixel=(x,y)=>canvas.at(Math.round(canvas.width*(.5+x*.0866)),Math.round(canvas.width*(.5-y*.0866))).slice(0,3);
 assert.deepEqual(pixel(-.5,0),[255,255,0]);assert.deepEqual(pixel(.5,.5),[1,0,0],'a pixel without cover is not drawn');
 assert.deepEqual([pixel(-.8,3),pixel(.8,3)],[[0,255,255],[0,255,255]],'twice as wide, without red');
 assert.deepEqual([pixel(3,-4),pixel(-4,-4),pixel(3,0)],[[9,99,9],[1,0,0],[1,0,99]],'the floor has a hole on the left');
 assert.equal(seen.length,1,'the first sign is behind the wide one');assert.equal(renderer.metrics().marks,1);assert.deepEqual(seen[0].slice(2),[true,2]);
});

test('a module moves, colours and leaves out copies without a look at their corners, as triangles and on paper',async()=>{
 const module={materials:{crowd:{copy(copy,mesh){copy[9]+=2*mesh.number;copy[12]=1;copy[13]=0;copy[15]=mesh.number===1?0:1;}}}};
 const world={camera3d:eye,geometry3d:{crowd:square(1,{material:{shader:'crowd'}})},geometry3d_placements:{crowd:{transforms:[at(-2,0),at(-2,0),at(-2,0)]}}};
 for(const draw of ['auto','paint']){
  const {draw:show,canvas}=await surface({module:'m.js',code:module,draw,looks:{crowd:'plain'}},{size:[200,200]});show(world);
  const red=x=>{const [r,g]=canvas.at(Math.round(canvas.width*(.5+x*.0866)),canvas.height/2|0);return r>200&&g<60;};
  assert.deepEqual([-2,0,2].map(red),[true,false,true],draw);
 }
});

test('the module in docs/player-export.md does what it says',async()=>{
 const text=readFileSync(new URL('../../docs/player-export.md',import.meta.url),'utf8').replaceAll('\r\n','\n'),source=/```js\n(export default \{\n  \/\/ Before everything else[\s\S]*?)```/.exec(text)[1];
 const code=(await import('data:text/javascript,'+encodeURIComponent(source))).default,colour=[.2,.4,.6,1],parts=['crowd','doll','skin','ground','bar'];
 const {draw,canvas,renderer}=await surface({module:'m.js',code,looks:{skin:{look:'plain',colors:'srgb'}}});
 draw({time_seconds:0,camera3d:{...eye,position:{x:0,y:3,z:10}},geometry3d:Object.fromEntries(parts.map(shader=>[shader,square(1,{material:{shader},colour})])),
  geometry3d_placements:Object.fromEntries(parts.map((shader,n)=>[shader,{transforms:[at(n*2-3,1.5,0)]}]))});
 const {width:W,height:H}=canvas,floor=canvas.at(W/2|0,H-2).slice(0,3);
 assert.ok([[90,160,70],[80,150,60]].some(c=>c.every((v,n)=>v===floor[n])),'a floor: '+floor);
 const seen=new Set();for(let y=0;y<H;y++)for(let x=0;x<W;x++)seen.add(canvas.at(x,y).slice(0,3).join());
 assert.ok(seen.has('51,102,153'),'the skin has the colour of its corners');assert.equal(renderer.metrics().marks,1);assert.deepEqual(renderer.metrics().undeclared,[]);
});

test('a hidden mesh is hidden, whatever the module does with its material',async()=>{
 const code={materials:{ground:{plane:-2,pixel:(world,tools)=>()=>tools.rgba(9,99,9)}}};
 for(const [looks,shown] of [[{},[9,99,9]],[{'mesh:shade_*':'hidden'},BACK.slice(0,3)]]){
  const {draw,canvas}=await surface({module:'m.js',code,looks});draw({camera3d:eye,geometry3d:{shade_1:square(1,{material:{shader:'ground'}})}});
  assert.deepEqual(canvas.at(20,canvas.height-2).slice(0,3),shown);
 }
});

test('the UI and what is over it have canvases of their own, in full size, that go with the surface',async()=>{
 const {canvas,draw,renderer}=await surface({},{size:[100,50]});draw({});
 assert.equal(renderer.ui,null);assert.deepEqual(canvas.next,[renderer.uiCanvas]);assert.ok(/pointer-events:none/.test(renderer.uiCanvas.style.cssText));
 assert.equal(renderer.drawOverlay({}).particles,0);assert.equal(renderer.uiCanvas.next,undefined,'no canvas without particles over the UI');
 const world={particles:[{layer:'overlay',position:{x:50,y:50,z:0},size:20,color:[1,0,0,1],sprite_shape:'soft_circle',texture:null,additive:false}]};
 assert.equal(renderer.drawOverlay(world).particles,1);
 const [above]=renderer.uiCanvas.next;assert.deepEqual([above.width,above.height],[100,50]);assert.deepEqual(above.at(25,25),[255,0,0,255]);
 renderer.drawOverlay({});assert.deepEqual(above.at(25,25),[0,0,0,0]);
 renderer.dispose();assert.ok(above.removed&&renderer.uiCanvas.removed);
});

test('a slow picture gets fewer pixels, a quick one more, the UI stays as it is',async()=>{
 const {performance}=globalThis;let now=0,cost=60;
 const {draw,canvas,renderer}=await surface({},{size:[1000,1000]});
 canvas.getContext('2d').putImageData=()=>{};
 Object.defineProperty(globalThis,'performance',{configurable:true,value:{now:()=>now+=cost}});
 try{
  const frames=n=>{for(let i=0;i<n;i++)draw({camera3d:eye});return canvas.width;};
  const first=frames(1),slow=frames(46);assert.equal(first,557);assert.equal(slow,Math.round(1000*Math.sqrt(310000*.72/1e6)));
  assert.equal(frames(180),Math.round(1000*Math.sqrt(.11)),'not below what can be made out');
  cost=1;assert.equal(frames(460),Math.round(1000*Math.sqrt(.46)));assert.equal(renderer.pixelRatio(),1);
 }finally{Object.defineProperty(globalThis,'performance',{configurable:true,value:performance});}
});

test('a host\'s hook sets the background and may end with the surface; what needs three.js is refused',async()=>{
 let ended=0,frames=0;const {draw,canvas,renderer}=await surface({},{onReady:({renderer,scene,THREE,backend})=>{assert.deepEqual([THREE,backend],[undefined,'canvas2d']);scene.traverse();renderer.setClearColor(0x102030,1);return ()=>ended++;},beforeRender:()=>frames++});
 draw({});assert.deepEqual(canvas.at(3,3),[16,32,48,255]);assert.equal(frames,1);assert.equal(renderer.animates(),true);
 assert.throws(()=>draw({projected_frame:{}}),/PROJECTED_BACKEND_UNSUPPORTED/);
 renderer.dispose();assert.equal(ended,1);
});

test('the official renderer draws without WebGL for a game that says how, and never loads Three.js then',async()=>{
 const navigator=globalThis.navigator,canvas=page(20,20);globalThis.window={};
 const threeModuleUrl='data:text/javascript,throw Error("three.js was loaded")',options={kind:'three-webgl',getImageAssets:()=>assets({}),threeModuleUrl};
 const renderer=await createThreeRenderer(canvas,{...options,withoutGpu:{}});
 assert.equal(canvas.dataset.renderMode,'software');assert.equal(renderer.metrics().raster.backend,'canvas2d');assert.equal(renderer.metrics().raster.webgl_fallback,false);
 await assert.rejects(createThreeRenderer(page(20,20),{...options,withoutGpu:{},projectedRaster:'upper_left_checked'}),{code:'WEBGL_CONTEXT_UNAVAILABLE'});
 const said=console.error;let told=0;console.error=()=>told++;
 try{await assert.rejects(createThreeRenderer(page(20,20),{...options,withoutGpu:{looks:{a:'shiny'}}}),error=>error.code==='WEBGL_CONTEXT_UNAVAILABLE'&&/look of a/.test(error.message));}finally{console.error=said;}
 assert.equal(told,1);assert.equal(globalThis.navigator,navigator);
});

test('a game that does not ask for it starts as it always did: Three.js first, then the context',async()=>{
 let asked=0;const canvas=page(40,40),get=canvas.getContext;canvas.getContext=function(...args){asked++;return get.apply(this,args);};
 await assert.rejects(createThreeRenderer(canvas,{threeModuleUrl:'data:text/javascript,throw Error("three comes first")'}),/three comes first/);assert.equal(asked,0);
});

test('with a 3D camera a tint is the outline of its picture in one colour too',async()=>{
 const half=picture('half',['w.'],{w:[255,255,255]}),{draw,canvas}=await surface({looks:{'mesh:t':{look:'tint',color:'#f00'},'mesh:b':'tint'}},{pictures:{half}});
 draw({camera3d:eye,shader_materials:{ghost:{uniforms:{tone:[0,1,0]}}},geometry3d:{t:square(4,{texture:'half',colour:[.2,.3,.4,1]}),b:square(2,{material:{shader:'ghost'}})},geometry3d_placements:{b:{transforms:[at(0,4)]}}});
 const {width:W}=canvas,pixel=(x,y)=>canvas.at(Math.round(W*(.5+x*.0866)),Math.round(W*(.5-y*.0866)));
 assert.deepEqual([pixel(-1,0),pixel(1,0),pixel(0,4)],[[255,0,0,255],BACK,[0,255,0,255]]);
});

test('a ring wider than it is large is a disc; without the colours of a mesh it is white',async()=>{
 const {draw,canvas}=await surface({looks:{'mesh:r':{look:'ring',color:'#0f0',radius:.1,width:.24},'mesh:w':{look:'disc',colors:'none'}}});
 const arc=Object.getPrototypeOf(canvas.getContext('2d')).arc;let least=1;canvas.getContext('2d').arc=function(x,y,r,...rest){least=Math.min(least,r);return arc.call(this,x,y,r,...rest);};
 draw({geometry3d:{r:square(4),w:square(4,{colour:[.1,0,0,.2]})},geometry3d_placements:{w:{transforms:[at(2.5,0)]},r:{transforms:[at(-2.5,0)]}}});
 assert.ok(least>=0,'a circle of less than nothing ends the frame: '+least);assert.deepEqual(canvas.at(30,20),[255,255,255,255]);
});

test('the rectangle of a 3D camera holds everything that camera sees',async()=>{
 const rect={x:.5,y:0,width:.5,height:.5},seen=[],module={materials:{sign:{mark(c,place){seen.push([place.x,place.y]);c.setTransform(1,0,0,1,0,0);c.fillStyle='#fff';c.fillRect(0,0,999,999);}}}};
 for(const how of ['paint','raster']){
  seen.length=0;const {draw,canvas}=await surface({draw:how,code:module},{size:[80,80]});
  draw({camera3d:{...eye,rect},geometry3d:{m:square(1,{colour:[1,0,0,1]})}});const {width:W}=canvas;
  assert.deepEqual([canvas.at(W*.75|0,W*.75|0).slice(0,3),canvas.at(W/2-3|0,W/2-3|0)],[[255,0,0],BACK],how);
  draw({camera3d:{...eye,rect},geometry3d:{s:square(1,{material:{shader:'sign',blend:'transparent'}})}});
  assert.deepEqual(seen,[[W*.75,W*.75]],how);assert.deepEqual([canvas.at(W*.75|0,W*.75|0).slice(0,3),canvas.at(W*.75|0,3)],[[255,255,255],BACK],how+': nothing outside of it');
 }
});

test('a pipeline without its scene draws none of the world',async()=>{
 const {draw,canvas}=await surface({},{pictures:{a:white}}),world={geometry3d:{m:square(4)},entities:{s:{transform:{x:0,y:0},scale:{x:1,y:1},sprite:{asset:'a'}}}};
 const passes=enabled=>({passes:[{id:'scene',kind:'scene',enabled}]});
 for(const more of [{},{camera3d:eye}]){
  draw({...world,...more,render_pipeline:passes(false)});assert.deepEqual(canvas.at(canvas.width/2|0,canvas.height/2|0),BACK);
  draw({...world,...more,render_pipeline:passes(true)});assert.deepEqual(canvas.at(canvas.width/2|0,canvas.height/2|0),[255,255,255,255]);
 }
});

test('what the surface cannot draw is named: heightfields by their ids',async()=>{
 const {draw,renderer}=await surface();draw({heightfields:{hill:{}}});assert.deepEqual(renderer.metrics().not_drawn,['world']);
});

test('without a depth buffer what is solid is painted from the farthest to the nearest',async()=>{
 const colours={a:[1,0,0,1],b:[0,1,0,1],c:[0,0,1,1]},geometry3d=Object.fromEntries(Object.entries(colours).map(([id,colour])=>[id,square(4,{colour})]));
 const places=(a,b,c)=>({a:{transforms:[at(0,0,a)]},b:{transforms:[at(0,0,b)]},c:{transforms:[at(0,0,c),at(.1,0,c)]}}),{draw,canvas}=await surface({draw:'paint'});
 for(const camera3d of [undefined,eye]){
  const middle=()=>canvas.at(canvas.width/2|0,canvas.height/2|0).slice(0,3),world={...(camera3d?{camera3d}:{}),geometry3d};
  draw({...world,geometry3d_placements:places(2,1,0)});assert.deepEqual(middle(),[255,0,0]);
  draw({...world,geometry3d_placements:places(0,1,2)});assert.deepEqual(middle(),[0,0,255]);
  draw({...world,geometry3d_placements:places(0,3,2)});assert.deepEqual(middle(),[0,255,0]);
 }
});
