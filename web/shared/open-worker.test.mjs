// How the player opens its Workers, and what `runtime_backend: "auto"` does with one that does not come up.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openWorker,scriptToHandOver} from './open-worker.mjs';
import {createRuntimeBackend,picksWorker,warmWorker} from './runtime-backend.mjs';

const SCRIPT='https://player.invalid/web/shared/runtime-worker.js';
class Recorded{constructor(url){this.url=url;this.sent=[];Recorded.all.push(this);}postMessage(message){this.sent.push(message);}terminate(){this.ended=true;}}
Recorded.all=[];

test('a page with an address of its own opens the script itself; a sandboxed one opens a script that reads it',async context=>{
 context.mock.timers.enable({apis:['setTimeout']});
 assert.equal(openWorker(new URL(SCRIPT),Recorded,'https://player.invalid').url.href,SCRIPT);
 const {url}=openWorker(new URL(SCRIPT),Recorded,'null');
 assert.match(url,/^blob:/);
 const seen=[],text=await (await fetch(url)).text();
 new Function('self','importScripts',text)({},address=>seen.push(address));
 assert.deepEqual(seen,[SCRIPT]);assert.match(text,/^self\.unoneScript="https:/,'the script finds what lies beside it');
 context.mock.timers.tick(60000);
 await assert.rejects(fetch(url),'the script is given back once it was read');
 const whole=openWorker(new URL(SCRIPT),Recorded,'null','self.whole=true;');
 assert.equal(await (await fetch(whole.url)).text(),`self.unoneScript="${SCRIPT}";self.whole=true;`,'a script the page has is not read again');
});

test('a sandboxed page reads the scripts of its Worker itself, any other leaves them to the browser',async()=>{
 const asked=[],fetchImpl=async url=>{asked.push(url);if(url.endsWith('gone.js'))throw Error('offline');return {ok:!url.endsWith('missing.js'),text:async()=>'the script'};};
 assert.equal(await scriptToHandOver(SCRIPT,{origin:'https://player.invalid',fetchImpl}),null);assert.deepEqual(asked,[]);
 assert.equal(await scriptToHandOver(new URL(SCRIPT),{origin:'null',fetchImpl}),'the script');assert.deepEqual(asked,[SCRIPT]);
 for(const name of ['missing.js','gone.js'])assert.equal(await scriptToHandOver('https://player.invalid/'+name,{origin:'null',fetchImpl}),null,'the Worker reads it by its address');
});

test('auto is a Worker with processors to spare only',()=>{
 for(const [cores,expected] of [[8,true],[3,true],[2,false],[undefined,false]])assert.equal(picksWorker({cores},Recorded),expected,String(cores));
 assert.equal(picksWorker({cores:8},null),false);
});

test('a Worker opened ahead is the one the runtime uses, and it gets the module the page compiled',async()=>{
 class Answering extends Recorded{postMessage(message){super.postMessage(message);setTimeout(()=>this.onmessage({data:{id:message.id,ok:true,packet:{value:null,updates:[],removed:[]}}}));}}
 const {prefetchRuntime}=await import('./runtime-core.mjs'),url='https://player.invalid/runtime/unone-player.js',wasm=new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0]));
 prefetchRuntime(url,{fetchImpl:async()=>'bytes',compileStreaming:async()=>wasm,doc:null});
 const before=Recorded.all.length;
 warmWorker(Answering);warmWorker(Answering);
 const backend=await createRuntimeBackend({kind:'auto',url,device:{cores:8},WorkerClass:Answering});
 assert.equal(Recorded.all.length,before+1);assert.equal(backend.kind,'worker');
 assert(Recorded.all.at(-1).sent[0].command.wasm===wasm);backend.close();
});

// Last: from here on the realm has its one runtime.
test('auto falls back to the page when the Worker fails, however early',async context=>{
 const ran=[];context.mock.method(console,'warn',()=>{});
 // The page's own runtime: enough of it to be created.
 globalThis.document={head:{append(){ran.push('page');globalThis.Module.HEAPU8=new Uint8Array(8);globalThis.Module.onRuntimeInitialized();}},createElement:()=>({})};
 try{
  class Refused{constructor(){throw Error('SecurityError');}}
  const options={kind:'auto',url:'https://player.invalid/runtime/unone-player.js',device:{cores:8}};
  const refused=await createRuntimeBackend({...options,WorkerClass:Refused});
  assert.equal(refused.kind,'main');refused.close();
  warmWorker(Recorded);await new Promise(setImmediate);const ahead=Recorded.all.at(-1);ahead.onerror({message:'blocked by the page'});
  const late=await createRuntimeBackend({...options,WorkerClass:Recorded});
  assert.equal(late.kind,'main');assert.equal(ahead.ended,true);assert.equal(ahead.sent.length,0);late.close();
  assert.deepEqual(ran,['page']);assert.equal(console.warn.mock.callCount(),2);
  await assert.rejects(createRuntimeBackend({...options,kind:'worker',WorkerClass:Refused}),/SecurityError/,'asked for in earnest it says so');
 }finally{delete globalThis.document;delete globalThis.Module;}
});
