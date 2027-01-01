let module,binary;
// See runtime-worker.js.
const beside=name=>globalThis.unoneScript?import(new URL(name,unoneScript).href):import(name);
const home=()=>globalThis.unoneScript?new URL(unoneScript).origin:location.origin;
const reader=text=>url=>{const own=text&&URL.createObjectURL(new Blob([text],{type:'text/javascript'}));importScripts(own||url);if(own)URL.revokeObjectURL(own);};
onmessage=async({data})=>{
 try {
  if(data.kind==='init'&&!module){
   const url=new URL(data.url);if(url.origin!==home())throw Error('JOB_RUNTIME_ORIGIN_INVALID');
   const {loadRuntime}=await beside('./runtime-core.mjs');module=await loadRuntime(url.href,reader(data.script),data.wasm);const {createBinaryJobTransport}=await beside('./job-binary.mjs');binary=createBinaryJobTransport(module);postMessage({kind:'ready'});return;
  }
  if(data.kind!=='execute'||!module)throw Error('JOB_WORKER_REQUEST_INVALID');
  const result=binary.execute(data.work);
  postMessage({id:data.id,ok:true,result,transport:binary.report()},result.output?[result.output]:[]);
 }catch(e){postMessage({id:data.id,ok:false,error:String(e.message??e)});}
};
