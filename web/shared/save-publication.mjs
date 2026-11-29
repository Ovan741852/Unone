// Private immutable host publication; caller-authored revisions/identity are never an
// unchanged-content proof. The player itself needs only the text (to persist it), so the
// JSON is parsed and frozen the first time anything reads `value` or `save_payload`.
const entries=new WeakMap(),owned=new WeakSet(),getters=new WeakMap();
function freezeDeep(value){
 const stack=[value];
 while(stack.length){const v=stack.pop();if(!v||typeof v!=='object')continue;for(const child of Object.values(v))if(child&&typeof child==='object')stack.push(child);Object.freeze(v);}
 return value;
}
export function createSavePublication(text){
 if(typeof text!=='string')throw Error('SAVE_TRANSPORT_INVALID');
 let parsed=false,value;
 const read=()=>{if(!parsed){value=freezeDeep(JSON.parse(text));parsed=true;}return value;};
 const entry=Object.freeze({get value(){return read();},text,token:Object.freeze({})});
 owned.add(entry);getters.set(entry,read);return entry;
}
// `save_payload` becomes a lazy getter for this publication. Assigning another payload
// replaces it with a plain value, which ends the publication's ownership of the snapshot.
export function attachSavePublication(snapshot,entry){
 if(!owned.has(entry)||!snapshot||typeof snapshot!=='object')throw Error('SAVE_TRANSPORT_INVALID');
 const field=Object.getOwnPropertyDescriptor(snapshot,'save_payload'),read=getters.get(entry);
 if(field&&field.get!==read&&(!Object.hasOwn(field,'value')||field.value!==entry.value))throw Error('SAVE_TRANSPORT_INVALID');
 Object.defineProperty(snapshot,'save_payload',{get:read,set(value){Object.defineProperty(this,'save_payload',{value,writable:true,enumerable:true,configurable:true});},
  enumerable:true,configurable:true});
 entries.set(snapshot,entry);return snapshot;
}
export function savePublication(snapshot){
 const entry=entries.get(snapshot),field=snapshot&&Object.getOwnPropertyDescriptor(snapshot,'save_payload');
 return entry&&field&&field.get===getters.get(entry)?entry:undefined;
}
export function serializedSavePayload(snapshot){return savePublication(snapshot)?.text??JSON.stringify(snapshot.save_payload);}
