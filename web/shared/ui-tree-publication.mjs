// Private immutable presentation ownership, shared by the ABI and worker.
// A token proves decoded ownership, not geometry or layout validity: the first
// renderer consumer must still validate the complete tree before using it.
const publications=new WeakMap();
const utf8=new TextDecoder('utf-8',{fatal:true});
export const UI_TREE_MAX_ENCODED_BYTES=64*1024*1024;
function encodedLength(text){
 let bytes=text.length;
 if(bytes>UI_TREE_MAX_ENCODED_BYTES)throw Error('UI_TREE_PUBLICATION_LIMIT');
 for(let i=0;i<text.length;i++){
  const code=text.charCodeAt(i);
  if(code<=0x7f)continue;
  if(code<=0x7ff)bytes++;
  else if(code>=0xd800&&code<=0xdbff&&i+1<text.length&&text.charCodeAt(i+1)>=0xdc00&&text.charCodeAt(i+1)<=0xdfff){bytes+=2;i++;}
  else bytes+=2;
  if(bytes>UI_TREE_MAX_ENCODED_BYTES)throw Error('UI_TREE_PUBLICATION_LIMIT');
 }
 return bytes;
}
function freezeJson(value){
 // The encoded-byte bound limits this fresh JSON tree. Do not introduce a
 // second object-count limit which could reject a Core-valid publication.
 const stack=[value];
 while(stack.length){
  const current=stack.pop();
  Object.freeze(current);
  // JSON.parse produced these own data properties. Do not allocate an
  // Object.values array for every rectangle, color, style or node.
  for(const key in current)if(Object.hasOwn(current,key)){
   const child=current[key];if(child&&typeof child==='object')stack.push(child);
  }
 }
 return value;
}
function publish(value,text,bytes){
 const entry=Object.freeze({value,text,bytes,token:Object.freeze({})});
 publications.set(value,entry);return entry;
}
function parseRoot(text,bytes){
 const value=JSON.parse(text);
 if(!value||typeof value!=='object'||Array.isArray(value))throw Error('UI_TREE_PUBLICATION_INVALID');
 return publish(freezeJson(value),text,bytes);
}
export function createUiTreePublication(text){
 if(typeof text!=='string')throw Error('UI_TREE_PUBLICATION_INVALID');
 return parseRoot(text,encodedLength(text));
}

/**
 * The children of a new generation: `kept` are runs [place, place before, length] of those that did not change, which
 * stay the same frozen nodes, and gap(n) gives the n children of the next gap between those runs.
 */
function joinChildren(old,{count,kept},gap){
 const invalid=()=>{throw Error('UI_TREE_PUBLICATION_INVALID');},whole=value=>Number.isSafeInteger(value)&&value>=0,children=[];
 if(!Array.isArray(old)||!whole(count)||!Array.isArray(kept))invalid();
 const fill=until=>{
  if(until===children.length)return;
  const nodes=gap(until-children.length);
  if(!Array.isArray(nodes)||nodes.length!==until-children.length)invalid();
  for(const node of nodes){if(!node||typeof node!=='object'||Array.isArray(node))invalid();children.push(freezeJson(node));}
 };
 for(const run of kept){
  if(!Array.isArray(run)||run.length!==3||!run.every(whole))invalid();
  const [at,from,length]=run;
  if(at<children.length||length<1||at+length>count||from+length>old.length)invalid();
  fill(at);for(let i=0;i<length;i++)children.push(old[from+i]);
 }
 fill(count);return children;
}
// `text()` gives the tree's JSON, asked for only where a reader takes the whole tree.
function publishChildren(root,children,text,bytes){
 const value=Object.freeze({...root,children:Object.freeze(children)});let held=null;
 const entry=Object.freeze({value,get text(){return held??=text(value);},get bytes(){return bytes??encodedLength(this.text);},token:Object.freeze({})});
 publications.set(value,entry);return entry;
}
// Core names the direct children of a new generation of the same screen that it had before, and the bytes of the others
// (delta {base,count,kept,changed:[[start,end]]}, heap offsets, one for each gap). Only those bytes are decoded.
export function applyUiTreeDelta(heap,memory,previous,delta){
 const root=previous?.value,invalid=()=>{throw Error('UI_TREE_PUBLICATION_INVALID');};
 if(!root||publications.get(root)!==previous||root.kind!=='screen')invalid();
 if(!delta||typeof delta!=='object'||typeof delta.base!=='string'||!(delta.count<=4096)||!Array.isArray(delta.changed)
  ||Object.keys(delta).some(k=>!['base','count','kept','changed'].includes(k)))invalid();
 const start=memory.offset,end=memory.offset+memory.byte_length;let gaps=0,last=start;
 if(memory.byte_length>UI_TREE_MAX_ENCODED_BYTES)throw Error('UI_TREE_PUBLICATION_LIMIT');
 const children=joinChildren(root.children,delta,()=>{
  const [from,to]=delta.changed[gaps++]??[];
  if(!Number.isSafeInteger(from)||!Number.isSafeInteger(to)||from<last||to>end||to<=from||heap[from]!==0x7b||heap[to-1]!==0x7d)invalid();
  last=to;return JSON.parse('['+utf8.decode(heap.subarray(from,to))+']');
 });
 if(gaps!==delta.changed.length)invalid();
 // The text is decoded from a private copy: the heap's bytes go with the next generation.
 const copy=heap.slice(start,end);
 return publishChildren(root,children,()=>utf8.decode(copy),memory.byte_length);
}
const envelopeOf=({children,...rest})=>JSON.stringify(rest);
/**
 * What turns the tree of publication `held` into that of `next` for a reader that has the first: the runs `kept` of the
 * children that are the same nodes, and the others in order as JSON. Null where they share nothing: then the text crosses.
 */
export function uiTreeDifference(held,next){
 const old=held.value.children,children=next.value.children;
 if(!Array.isArray(old)||!Array.isArray(children)||envelopeOf(held.value)!==envelopeOf(next.value))return null;
 const places=new Map(old.map((node,index)=>[node,index])),kept=[],changed=[];
 children.forEach((node,index)=>{
  const from=places.get(node),run=kept.at(-1);
  if(from===undefined)changed.push(node);
  else if(run&&run[0]+run[2]===index&&run[1]+run[2]===from)run[2]++;
  else kept.push([index,from,1]);
 });
 return kept.length?{count:children.length,kept,changed:JSON.stringify(changed)}:null;
}
/** The reader's side of `uiTreeDifference`. */
export function applyUiTreeDifference(held,difference){
 const fresh=JSON.parse(difference.changed);let taken=0;
 const children=joinChildren(held.value.children,difference,length=>fresh.slice(taken,taken+=length));
 if(taken!==fresh.length)throw Error('UI_TREE_PUBLICATION_INVALID');
 return publishChildren(held.value,children,value=>JSON.stringify(value));
}
export function decodeUiTreePublication(view){
 if(view.byteLength>UI_TREE_MAX_ENCODED_BYTES)throw Error('UI_TREE_PUBLICATION_LIMIT');
 return parseRoot(utf8.decode(view),view.byteLength-(view[0]===0xef&&view[1]===0xbb&&view[2]===0xbf?3:0));
}
export const uiTreePublication=tree=>tree&&typeof tree==='object'?publications.get(tree):undefined;
export const uiTreeGeneration=tree=>uiTreePublication(tree)?.token;
