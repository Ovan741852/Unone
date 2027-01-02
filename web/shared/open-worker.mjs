/**
 * The text of a script for the Worker of a page in a sandboxed frame, else null. Such a page has no browser cache: the
 * Worker would download again what the page has, and one script after another.
 */
export async function scriptToHandOver(url,{origin=globalThis.origin,fetchImpl=globalThis.fetch,signal}={}){
 if(origin!=='null'||typeof fetchImpl!=='function')return null;
 try{const answer=await fetchImpl(String(url),{credentials:'same-origin',signal});return answer.ok?await answer.text():null;}catch{return null;}
}
/**
 * A classic Worker of one of the player's own scripts. A page in a sandboxed frame has an origin of its own that matches
 * no address, and may not open one by its address: it opens a script of its own, which is `text` where the page has it
 * and otherwise reads the script. `unoneScript` tells the script where it lies then, since its own `location` does not.
 */
export function openWorker(url,WorkerClass=globalThis.Worker,origin=globalThis.origin,text=null){
 if(origin!=='null')return new WorkerClass(url);
 const script=URL.createObjectURL(new Blob([`self.unoneScript=${JSON.stringify(String(url))};`,text??'importScripts(self.unoneScript);'],{type:'text/javascript'}));
 const worker=new WorkerClass(script);
 // Not at once: a browser may read it only after this returns.
 setTimeout(()=>URL.revokeObjectURL(script),60000);
 return worker;
}
