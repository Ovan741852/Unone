/**
 * A classic Worker of one of the player's own scripts. A page in a sandboxed frame has an origin of its own that matches
 * no address, and may not open one by its address: it opens a script of its own that reads it. `unoneScript` tells the
 * script where it lies then, since its own `location` does not.
 */
export function openWorker(url,WorkerClass=globalThis.Worker,origin=globalThis.origin){
 if(origin!=='null')return new WorkerClass(url);
 const script=URL.createObjectURL(new Blob([`self.unoneScript=${JSON.stringify(String(url))};importScripts(self.unoneScript);`],{type:'text/javascript'}));
 const worker=new WorkerClass(script);
 // Not at once: a browser may read it only after this returns.
 setTimeout(()=>URL.revokeObjectURL(script),60000);
 return worker;
}
