// The renderer of the real player gets one catalog of the manifest the player fetched.
import test from 'node:test';
import assert from 'node:assert/strict';
import * as encoding from './asset-encoding.js';
import {openPlayer} from '../player/fixtures/main-page.mjs';
const start=manifest=>openPlayer({world:()=>({}),files:{'content/assets.json':{version:1,...manifest}}});
test('official player grants one immutable catalog of the fetched manifest to the renderer',async t=>{
 const assets={assets:[{id:'white',kind:'texture2d',source:'white.png'},{id:'b',kind:'audio',source:'b.wav'}]};
 const page=await start(assets);t.after(page.dispose);
 const {options}=page.renderers[0];
 assert.equal(typeof options.getAssetCatalog,'function','renderer receives an explicit catalog grant');
 const catalog=options.getAssetCatalog();assert(encoding.isAssetCatalog(catalog));
 assert.equal(options.getAssetCatalog(),catalog,'same generation across draws');
 assert.deepEqual(catalog.manifest.assets,assets.assets);
 assert.equal(options.getAssetManifest(),catalog.manifest,'catalog adopts the player-owned fetched manifest (no second copy), which legacy callers read too');
 assert(Object.isFrozen(catalog.manifest.assets[0]),'adopted manifest is frozen, so it cannot drift from the index');
 assert.equal(catalog.specs.get('white').source,'white.png');
});
test('a malformed fetched manifest fails start() with ASSET_CATALOG_INVALID before the renderer exists',async t=>{
 const page=await start({assets:[null]});t.after(page.dispose);
 assert.match(page.body.dataset.playerError,/ASSET_CATALOG_INVALID/);assert.equal(page.renderers.length,0);
});
