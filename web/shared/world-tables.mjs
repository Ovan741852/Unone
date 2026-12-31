// Keyed world tables (runtime meshes, their packed copies and placements, which of those are drawn, data textures, the
// places of what is drawn, shader materials and apart from them their values) that travel by difference.
// A kept table is one object that moves on with every publication: an entry that did not change stays the same object,
// so that a host works on what changed and knows the rest by identity. Hosts read it and never write it, and a world
// read earlier shows the table as it is now.
const steps=new WeakMap();let generations=0;
/** The world fields that travel so (crates/unone-web-live-smoke/src/table_transport.rs). */
export const TABLE_FIELDS=['geometry3d','geometry3d_instances','geometry3d_placements','data_textures','geometry3d_shown','picture',
 'shader_materials','shader_uniforms'];
/** A kept table of these entries; the object becomes the table. */
export function keepTable(entries){steps.set(entries,{generation:++generations,base:0,changed:entries,removed:[]});return entries;}
/** Moves a kept table on. Without a change it stays at its generation. */
export function advanceTable(table,changed,removed=[]){
 const ids=Object.keys(changed);if(!ids.length&&!removed.length)return;
 for(const id of removed)delete table[id];
 for(const id of ids){
  if(id==='__proto__')Object.defineProperty(table,id,{value:changed[id],enumerable:true,configurable:true,writable:true});
  else table[id]=changed[id];
 }
 steps.set(table,{generation:++generations,base:steps.get(table).generation,changed,removed});
}
/** The last step of a kept table: the generation it reached, the one it left (0: it was new) and what changed. */
export const lastStep=table=>typeof table==='object'&&table!==null?steps.get(table):undefined;
/** Whether equal entries of this table, now and earlier, are the same object. */
export const keepsEntries=table=>lastStep(table)!==undefined;
/** Whether a value has the shape of a difference: entries by id and the ids that are gone. */
export const isDifference=(changed,removed)=>changed!==null&&typeof changed==='object'&&!Array.isArray(changed)&&Array.isArray(removed)&&removed.every(id=>typeof id==='string');
