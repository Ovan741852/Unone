// What the renderer lets go of: at its end, when a host's own start fails, and while a context is lost.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createPictures,openRenderer} from './fixtures/webgl.mjs';

const camera3d={position:{x:3,y:2,z:8},target:{x:0,y:0,z:0},fov_degrees:50};
const base64=array=>Buffer.from(array.buffer).toString('base64');
const quiet=t=>t.mock.method(console,'log',()=>{});

test('a context that stays for the next renderer keeps no environment map and no shadow map',async t=>{
 quiet(t);
 const hdr=Buffer.concat([Buffer.from('#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 1\n'),Buffer.from([128,128,128,129])]);
 t.mock.method(globalThis,'fetch',async()=>({ok:true,arrayBuffer:async()=>hdr.buffer.slice(hdr.byteOffset,hdr.byteOffset+hdr.byteLength)}));
 const {renderer,three:{scene}}=await openRenderer({loadDataAssetUrl:asset=>asset.source,assets:[{id:'sky',kind:'data',source:'sky.hdr'}]});
 const world={camera3d,entities:{box:{id:'box',mesh3d:{asset:'mesh://primitive/box',visible:true},transform3d:{position:{x:0,y:0,z:0},rotation:{x:0,y:0,z:0},scale:{x:1,y:1,z:1}}}},
  lighting:{ambient:{color:'#ffffff',intensity:1},sun:{color:'#ffffff',intensity:1,direction:{x:0,y:-1,z:0},shadows:{size:64,distance:5,bias:0}},environment:{map:'sky',intensity:1,rotation:0,background:false}}};
 renderer.draw({world});for(let i=0;i<20&&renderer.draw({world}).status!=='completed';i++)await new Promise(setImmediate);
 let sun=null;scene.traverse(object=>{if(object.isDirectionalLight)sun=object;});
 const ended=[];for(const [name,value]of [['environment',scene.environment],['shadow',sun.shadow.map]]){assert.ok(value,name);value.addEventListener('dispose',()=>ended.push(name));}
 renderer.dispose({keepSurface:true});assert.deepEqual(ended.sort(),['environment','shadow']);
});

test('a host whose own start fails leaves no renderer behind',async()=>{
 const heard=new Map(),counted=(name,by)=>heard.set(name,(heard.get(name)??0)+by);
 const add=EventTarget.prototype.addEventListener,remove=EventTarget.prototype.removeEventListener;
 let ended=0;
 EventTarget.prototype.addEventListener=function(name,...rest){if(/^webglcontext/.test(name))counted(name,1);return add.call(this,name,...rest);};
 EventTarget.prototype.removeEventListener=function(name,...rest){if(/^webglcontext/.test(name))counted(name,-1);return remove.call(this,name,...rest);};
 try{await assert.rejects(openRenderer({onReady:own=>{own.attachPresentation({beforeRender(){},onDispose(){ended++;}});throw Error('HOST_BROKE');}}),/HOST_BROKE/);}
 finally{EventTarget.prototype.addEventListener=add;EventTarget.prototype.removeEventListener=remove;}
 assert.equal(ended,1);assert.ok(heard.size>0);assert.deepEqual([...heard.values()].filter(left=>left>0),[]);
});

test('a host may ask whether the canvas can be drawn on while it hears that it cannot',async t=>{
 quiet(t);
 const answers=[];let own=null;
 const lab=await openRenderer({onSurfaceChange(value){answers.push([value,own.isPresentationAvailable()]);}});own=lab.renderer;
 const world={camera:{view_height:5,zoom:1},entities:{}};
 assert.equal(own.draw({world}).status,'completed');
 lab.lose({told:false});assert.equal(own.draw({world}).reason,'raster_unavailable');lab.tellLost();lab.restore();
 assert.deepEqual(answers,[[false,false],[true,true]]);assert.equal(own.draw({world}).status,'completed');own.dispose();
});

test('a frame whose instances wait for their mesh is not whole',async t=>{
 quiet(t);
 let arrive;t.mock.method(globalThis,'fetch',()=>new Promise(resolve=>{arrive=()=>resolve({ok:true,json:async()=>({version:1,positions:[-.5,-.5,0,.5,-.5,0,0,.5,0],uvs:[0,0,1,0,.5,1],indices:[0,1,2],texture:'checker'})});}));
 const {renderer}=await openRenderer({pictures:createPictures(),loadAssetUrl:async asset=>asset.source,assets:[{id:'checker',kind:'texture2d',source:'checker.png'},{id:'actor',kind:'mesh3d',source:'actor.mesh.json'}]});
 const world={camera3d,entities:{},instances3d:{batch:{asset:'actor',format:'f32le-p3-q4-s3-v1',count:1,data:base64(new Float32Array([0,0,0,0,0,0,1,1,1,1]))}}};
 assert.equal(renderer.draw({world}).reason,'world_assets_pending');assert.deepEqual(renderer.images().loading,['actor']);
 await new Promise(setImmediate);arrive();await renderer.ready();
 assert.equal(renderer.draw({world}).status,'completed');assert.equal(renderer.metrics().instances,1);renderer.dispose();
});
