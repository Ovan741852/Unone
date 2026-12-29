import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {itemsOf,particlePlace,placesOf} from './picture-list.mjs';
import {compareSpriteEntities,visibleHeightOf} from './webgpu-snapshot.js';

// The Rust side reads the same file: crates/unone-engine/src/picture.rs, crates/unone-native-player/src/sprites.rs.
const {scenes,sprites,cameras}=JSON.parse(readFileSync(new URL('../../tests/fixtures/picture-list.json',import.meta.url),'utf8'));
// Without the core a page does not know which order below its height a particle reaches, only that it is above it.
const kind=name=>name.replace(/^particles:.*:/,'particles:');
const seen=items=>items.filter(({name},i)=>name!==items[i-1]?.name).map(({name})=>name);

test('a page draws the core\'s list in the core\'s order',()=>{
 for(const {name,world,items} of scenes){
  const picture=Object.fromEntries(items.map(([item,place])=>[item,place===undefined?{place:0,solid:true}:{place}]).reverse());
  assert.equal(placesOf({...world,picture}),picture);
  const blended=items.filter(([,place])=>place!==undefined),drawn=itemsOf({picture});
  assert.deepEqual(drawn.filter(item=>!item.solid).map(({name,place})=>[name,place]),blended,name);
  assert.ok(drawn.slice(0,items.length-blended.length).every(item=>item.solid),name);
 }
});

test('without a list a page finds the same items and, but for what it cannot know, the same order',()=>{
 for(const {name,world,items,needs_list} of scenes){
  const told=itemsOf(world),core=items.map(([name])=>({name:kind(name)})),mine=seen(told.map(item=>({name:kind(item.name)})));
  if(needs_list){
   const effects=item=>!item.startsWith('fx:');
   assert.deepEqual(mine.filter(effects).sort(),seen(core).filter(effects).sort(),name);
  }else assert.deepEqual(mine,seen(core),name);
  for(const {name:item,place} of told)if(item.startsWith('sprites:'))assert.equal(place,Number(item.slice(8)),'games look for it');
  for(const particle of world.particles??[])if(world.projected_world_visible!==false)
   assert.ok(told.some(item=>item.name.startsWith('particles:')&&item.place===particlePlace(world,particle)),name);
 }
 assert.equal(particlePlace({},{place:7.25,position:{z:3}}),7.25,'the core knows better');
});

test('sprites of a layer are in the order every player draws them, and a camera shows the height every player gives it',()=>{
 const entities=sprites.map(([id,layer,order])=>({id,sprite:{layer,order}}));
 assert.deepEqual(entities.toReversed().sort(compareSpriteEntities),entities);
 for(const [camera,height] of cameras)assert.equal(visibleHeightOf(camera),height);
});
