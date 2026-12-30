import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';
import * as ThreeCore from '../vendor/three/three.core.js';
import {inspectImageDimensions} from './image-dimensions.mjs';
import {createAssetCatalog} from './asset-encoding.js';
import {createImageAssetBroker,installKtx2Images} from './image-broker.js';
import {createKtx2Transcoder,KTX2_IMAGE_SUPPORT} from './ktx2-transcoder.mjs';
import {createKtx2Image,flipRgbaRows,inspectKtx2Dimensions,ktx2KeyValues,ktx2TargetFor,ktx2UploadBytes,
  loadKtx2Image,refuseKtx2Image,requireKtx2Orientation,resetKtx2TargetsForTests,setKtx2Targets,webglKtx2Targets,webgpuKtx2Targets} from './ktx2-images.mjs';
import {imageTexture} from '../renderer/image-textures.js';
import {createGpuUi} from '../renderer/ui-gpu.js';
import {textureBytes} from '../renderer/texture-cache-policy.js';

// Made by `game asset ktx2 --quality 90` from PNGs whose top half is red and bottom half blue.
const fixture = name => new Uint8Array(fs.readFileSync(new URL(`./fixtures/ktx2/${name}`, import.meta.url)));
const square = fixture('top-red-8x8.ktx2'), odd = fixture('top-red-6x6.ktx2');
const withOrientation = (bytes, value) => {
  const copy = bytes.slice(), at = Buffer.from(copy).indexOf('KTXorientation\0ru');
  assert(at > 0); copy[at + 16] = value.charCodeAt(0); return copy;
};

// Runs the real Worker script and the vendored transcoder in a VM, as a browser Worker would.
class VmWorker {
  constructor(url) {
    const sandbox = { console, setTimeout, clearTimeout, queueMicrotask };
    sandbox.self = sandbox; sandbox.location = { href: String(url) };
    sandbox.importScripts = scriptUrl => vm.runInContext(fs.readFileSync(new URL(scriptUrl), 'utf8'), sandbox, { filename: String(scriptUrl) });
    sandbox.fetch = async target => { const bytes = fs.readFileSync(new URL(target)); return { ok: true, arrayBuffer: async () => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) }; };
    sandbox.postMessage = data => queueMicrotask(() => this.onmessage?.({ data }));
    vm.createContext(sandbox);
    vm.runInContext(fs.readFileSync(new URL(url), 'utf8'), sandbox, { filename: String(url) });
    this.sandbox = sandbox; this.terminated = false;
  }
  postMessage(data) { queueMicrotask(() => this.sandbox.onmessage({ data })); }
  terminate() { this.terminated = true; }
}
const transcoder = createKtx2Transcoder({ WorkerClass: VmWorker });
test.after(() => transcoder.dispose());
const fetchFixture = name => async () => ({ ok: true, arrayBuffer: async () => fixture(name).buffer });

test('headers give the size, and both inspectors agree', () => {
  assert.deepEqual(inspectKtx2Dimensions(square), { format: 'ktx2', width: 8, height: 8 });
  assert.deepEqual(inspectImageDimensions(square.subarray(0, 28)), { format: 'ktx2', width: 8, height: 8 });
  assert.equal(inspectImageDimensions(square.subarray(0, 20)), null);
  assert.equal(inspectKtx2Dimensions(new Uint8Array(32)), null);
});

test('a file must store its bottom row first, as game asset ktx2 writes it', () => {
  assert.equal(new TextDecoder().decode(ktx2KeyValues(square).get('KTXorientation')), 'ru\0');
  requireKtx2Orientation(square);
  assert.throws(() => requireKtx2Orientation(withOrientation(square, 'd')), /IMAGE_ASSET_KTX2_ORIENTATION: .*"rd".*game asset ktx2/);
  assert.throws(() => ktx2KeyValues(new Uint8Array(80)), /IMAGE_ASSET_KTX2_INVALID/);
});

test('targets follow the GPU, and sizes that are not whole blocks go RGBA', () => {
  assert.deepEqual(webglKtx2Targets({ getSupportedExtensions: () => ['WEBGL_compressed_texture_etc', 'WEBGL_compressed_texture_s3tc'] }), ['etc2', 'bc3', 'rgba']);
  assert.deepEqual(webgpuKtx2Targets(feature => feature === 'texture-compression-bc'), ['bc7', 'bc3', 'rgba']);
  assert.equal(ktx2TargetFor(8, 8, ['astc', 'rgba']), 'astc');
  assert.equal(ktx2TargetFor(6, 8, ['bc7', 'rgba']), 'rgba');
  assert.equal(ktx2UploadBytes(8, 8, 'bc7'), 64);
  assert.equal(ktx2UploadBytes(8, 8, 'rgba'), 256);
  assert.deepEqual([...flipRgbaRows(new Uint8Array([1, 1, 1, 1, 2, 2, 2, 2]), 1, 2)], [2, 2, 2, 2, 1, 1, 1, 1]);
  assert.throws(() => setKtx2Targets(['bc7']), /KTX2_TARGETS_INVALID/);
});

test('the Worker transcodes to the block format, or to RGBA with the top row first', async () => {
  const bc7 = await loadKtx2Image('square.ktx2', { fetchImpl: fetchFixture('top-red-8x8.ktx2'), transcoder, targets: ['bc7', 'rgba'] });
  assert.deepEqual([bc7.width, bc7.height, bc7.ktx2.format, bc7.bytes, bc7.ktx2.data.byteLength], [8, 8, 'bc7', 64, 64]);
  for (const name of ['top-red-8x8.ktx2', 'top-red-6x6.ktx2']) {
    const rgba = await loadKtx2Image(name, { fetchImpl: fetchFixture(name), transcoder, targets: ['bc7', 'rgba'].slice(name.includes('6x6') ? 0 : 1) });
    assert.equal(rgba.ktx2.format, 'rgba');
    const data = rgba.ktx2.data, last = data.length - 4;
    assert.deepEqual([...data.subarray(0, 4)], [255, 0, 0, 255], `${name} top row red`);
    assert.deepEqual([...data.subarray(last, last + 4)], [0, 0, 255, 255], `${name} bottom row blue`);
  }
  await assert.rejects(loadKtx2Image('flipped.ktx2', { fetchImpl: async () => ({ ok: true, arrayBuffer: async () => withOrientation(square, 'd').buffer }), transcoder, targets: ['rgba'] }), /IMAGE_ASSET_KTX2_ORIENTATION/);
  await assert.rejects(loadKtx2Image('missing.ktx2', { fetchImpl: async () => ({ ok: false, status: 404 }), transcoder }), /IMAGE_ASSET_LOAD_FAILED/);
  const controller = new AbortController(); controller.abort();
  await assert.rejects(transcoder.transcode(square, 'rgba', { signal: controller.signal }), { name: 'AbortError' });
});

test('the broker loads a KTX2 asset through the installed support and counts its upload', async t => {
  const asset = { id: 'tex', kind: 'texture2d', source: 'tex.ktx2', encoding: { format: 'ktx2', mime: 'image/ktx2', decoder: 'image' } };
  const broker = () => createImageAssetBroker(createAssetCatalog({ assets: [asset] }), { resolveAssetUrl: a => a.source });
  t.after(() => installKtx2Images(null));
  assert.deepEqual(Object.keys(KTX2_IMAGE_SUPPORT), ['load', 'uploadBytes']);
  const missing = broker(), unavailable = missing.acquire('tex');
  await assert.rejects(unavailable.promise, /IMAGE_ASSET_KTX2_UNAVAILABLE: .*export again/);
  unavailable.release(); missing.dispose();
  installKtx2Images({ load: (url, options) => loadKtx2Image(url, { ...options, fetchImpl: fetchFixture('top-red-8x8.ktx2'), transcoder, targets: ['astc', 'rgba'] }), uploadBytes: (w, h) => ktx2UploadBytes(w, h, 'astc') });
  const ready = broker(), lease = ready.acquire('tex');
  const image = await lease.promise;
  assert.equal(image.ktx2.format, 'astc');
  assert.equal(ready.report().resident_bytes_estimate, 64);
  lease.release(); ready.dispose();
});

test('the GPU UI samples a block texture upright and premultiplies it in the shader', t => {
  t.after(resetKtx2TargetsForTests);
  setKtx2Targets(['bc7', 'rgba']);
  const blocks = createKtx2Image(8, 8, 'bc7', new Uint8Array(64)), pixels = createKtx2Image(6, 6, 'rgba', new Uint8Array(144));
  let scene = null;
  const renderer = { autoClear: true, capabilities: { maxTextureSize: 4096 }, getDrawingBufferSize: v => v.set(100, 100), getPixelRatio: () => 1,
    getContext: () => ({ isContextLost: () => false }), getScissorTest: () => false, getRenderTarget: () => null, getViewport: v => v.set(0, 0, 100, 100),
    setRenderTarget() {}, setScissorTest() {}, setViewport() {}, initTexture() {}, render(s) { scene = s; } };
  const gpu = createGpuUi(ThreeCore, renderer), node = (id, x) => ({ kind: 'image', id, asset: id, fit: 'stretch', rect: { x, y: 0, width: 20, height: 20 } });
  t.after(() => gpu.dispose());
  assert.equal(gpu.showsKtx2, true);
  gpu.draw({ nodes: [node('blocks', 0), node('pixels', 30)], images: new Map([['blocks', { image: blocks }], ['pixels', { image: pixels }]]), batches: new Map(),
    scale: 1, changed: true, identity: 'fixture', hasText: () => false, imageError: (_, __, error) => { throw error; } });
  const mesh = scene.children.find(m => m.visible), read = name => { const a = mesh.geometry.attributes[name], s = a.data.stride; return [0, 1].map(i => [...a.data.array.slice(i * s + a.offset, i * s + a.offset + 4)]); };
  assert.deepEqual(read('uiUv'), [[0, 1, 1, 0], [0, 0, 1, 1]], 'the file stores the bottom row first; decoded pixels do not');
  assert.deepEqual(read('uiAxis').map(axis => axis[3]), [1, 0]);
  const [first, second] = mesh.material.uniforms.uiTextures.value;
  assert.deepEqual([first.isCompressedTexture, first.colorSpace, second.isDataTexture, second.premultiplyAlpha], [true, '', true, true]);
});

test('textures: block data uploads compressed, RGBA as data, an unsampled format is refused', t => {
  t.after(resetKtx2TargetsForTests);
  setKtx2Targets(['bc7', 'rgba']);
  const block = imageTexture(ThreeCore, createKtx2Image(8, 8, 'bc7', new Uint8Array(64)));
  assert.equal(block.isCompressedTexture, true);
  assert.equal(block.format, ThreeCore.RGBA_BPTC_Format);
  assert.deepEqual([block.image.width, block.image.height, block.mipmaps[0].data.byteLength], [8, 8, 64]);
  assert.equal(textureBytes(block), 64);
  const rgba = imageTexture(ThreeCore, createKtx2Image(2, 2, 'rgba', new Uint8Array(16)));
  assert.equal(rgba.isDataTexture, true);
  assert.equal(textureBytes(rgba), 16);
  assert.throws(() => imageTexture(ThreeCore, createKtx2Image(8, 8, 'astc', new Uint8Array(64))), /IMAGE_ASSET_KTX2_TARGET_UNSUPPORTED: .*three-webgl/);
  assert.equal(imageTexture(ThreeCore, { width: 1, height: 1 }).isTexture, true);
});

test('the UI and cursor refuse KTX2 by name', () => {
  assert.throws(() => refuseKtx2Image(createKtx2Image(4, 4, 'rgba', new Uint8Array(64)), 'texture://ui/panel', 'the UI'), /IMAGE_ASSET_KTX2_UNSUPPORTED: texture:\/\/ui\/panel .*the UI.*PNG or WebP/);
  const png = { width: 4, height: 4 };
  assert.equal(refuseKtx2Image(png, 'x', 'the UI'), png);
});
