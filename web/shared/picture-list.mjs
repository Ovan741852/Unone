// What a frame draws and in which order, by name: world, mesh:<id>, fx:<part>, sprites:<layer>, particles:<layer>:<n|a>.
// The core makes the list (crates/unone-engine/src/picture.rs) and publishes it beside a world whose tables travel by
// difference. For a complete world, as with a digest, in an editor or in a test, a page makes one of what it can tell:
// which of two meshes of one order is nearer, or was there first, is not in it.
import {particleLayers} from './particle-rows.mjs';

/** Whether a material reads the picture its meshes are drawn into (samplers with {"scene": ...}). */
export const readsScene=definition=>{for(const name in definition?.samplers)if(definition.samplers[name].source?.scene!==undefined)return true;return false;};
/** Where each item is: `{name: {place, solid?}}`. What has no item is not drawn. */
export const placesOf=world=>world?.picture??told(world??{});
/** The items first to last, each `{name, place, solid?}`. */
export const itemsOf=world=>Object.entries(placesOf(world)).map(([name,item])=>({name,...item}))
 .sort((a,b)=>Number(b.solid??false)-Number(a.solid??false)||a.place-b.place);
/** The place of a particle: the core's, or after everything of its height, which is a layer's number in thousandths. */
export const particlePlace=(world,{place,position,additive})=>place??(world.camera3d?(additive?-.125:-.25):layerAt(position.z)+(additive?.4375:.375));
const layerAt=z=>Math.floor(z*1000+1e-6);

function told(world){
 const places={},layers=new Set(),flat=!world.camera3d;
 for(const {sprite} of Object.values(world.entities??{}))if(sprite&&sprite.visible!==false)layers.add(sprite.layer??0);
 for(const layer of layers)places['sprites:'+layer]={place:layer};
 if(world.projected_world_visible===false)return places;
 places.world={place:0,solid:true};
 const add=(name,{blend='opaque',order=0,shader}={},z)=>{
  const beside=flat&&layers.has(order)?z<order/1000?-.25:.25:0;
  places[name]=blend==='transparent'||blend==='additive'?{place:order+beside}:{place:readsScene(world.shader_materials?.[shader])?1:0,solid:true};
 };
 for(const [id,mesh] of Object.entries(world.geometry3d??{})){
  const at=world.geometry3d_placements?.[id],packed=world.geometry3d_instances?.[id],heights=at?.transforms?.map(copy=>copy.position.z)??[0];
  // Packed copies are not read for their height: they count as above.
  if(at?.visible!==false&&(packed?packed.count:heights.length)>0)add('mesh:'+id,mesh.material,packed?Infinity:(Math.min(...heights)+Math.max(...heights))/2);
 }
 let part=0;
 // An effect's height is that of its corner numbers, always a half.
 for(const kind of Object.values(world.fx_kinds??{}))for(const {material} of Object.values(kind.parts??{}))add('fx:'+part++,{blend:'transparent',...material},.5);
 for(const particle of particleLayers(world).particles)
  places[`particles:${flat?layerAt(particle.position.z):''}:${particle.additive?'a':'n'}`]={place:particlePlace(world,particle)};
 return places;
}
