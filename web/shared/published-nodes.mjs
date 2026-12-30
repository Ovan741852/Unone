// Interface nodes the page can trust never to change: leaves of a decoded, deeply frozen publication
// (ui-tree-publication.mjs) as the scroll projection hands them on (ui-scroll.mjs). A node that is the same from one
// frame to the next is the same object, so what was worked out for it once still holds. A tree somebody else built,
// frozen or not, is never listed: its nodes are read anew every time.
const published=new WeakSet();
export function markPublished(node){published.add(node);return node;}
export const isPublished=node=>published.has(node);
// work(node), kept for as long as the node lives.
export function perNode(work){
 const known=new WeakMap();
 return node=>{
  if(!published.has(node))return work(node);
  let value=known.get(node);
  if(value===undefined&&!known.has(node)){value=work(node);known.set(node,value);}
  return value;
 };
}
// A node as text, to see whether two of them say the same.
export const nodeText=perNode(node=>JSON.stringify(node));
