// KTX2 textures (Basis Universal ETC1S or UASTC LDR 4x4), made by `game asset ktx2`. A Worker transcodes each file to
// the block format the GPU samples directly (BC7, ASTC 4x4, ETC2 or BC3), so the main thread never decodes pixels and
// the texture holds one byte per pixel instead of four. A GPU with none of those formats, or an image whose sides are
// not multiples of 4, gets straight RGBA8 instead. See docs/ktx2-textures.md.
//
// The decoded "image" a broker lease carries is not an HTMLImageElement: it is {width, height, ktx2:{format, data}}.
// Block-compressed uploads cannot be flipped by WebGL, so a file stores its bottom row first (KTXorientation "ru")
// and samples like an image uploaded with flipY. RGBA data is turned back to top row first so flipY still applies.

export const KTX2_SIGNATURE = Object.freeze([0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A]);
/** Formats a lease's `ktx2.format` can hold, from most to least preferred. */
export const KTX2_TARGETS = Object.freeze(['bc7', 'astc', 'etc2', 'bc3', 'rgba']);
// basisu transcoder_texture_format values.
export const KTX2_TRANSCODER_FORMATS = Object.freeze({ etc2: 1, bc3: 3, bc7: 6, astc: 10, rgba: 13 });
const EXTENSIONS = Object.freeze({ bc7: 'EXT_texture_compression_bptc', astc: 'WEBGL_compressed_texture_astc', etc2: 'WEBGL_compressed_texture_etc', bc3: 'WEBGL_compressed_texture_s3tc' });
const WEBGPU_FEATURES = Object.freeze({ bc7: 'texture-compression-bc', astc: 'texture-compression-astc', etc2: 'texture-compression-etc2', bc3: 'texture-compression-bc' });

export const ktx2Error = (code, detail) => { const error = new Error(`${code}: ${detail}`); error.code = code; return error; };

export function isKtx2Bytes(bytes) { return bytes?.length >= 12 && KTX2_SIGNATURE.every((value, i) => bytes[i] === value); }

/** Width and height from the first 28 bytes of a KTX2 file, or null when the bytes are not KTX2. */
export function inspectKtx2Dimensions(bytes) {
  if (!isKtx2Bytes(bytes) || bytes.length < 28) return null;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const width = view.getUint32(20, true), height = view.getUint32(24, true);
  return width > 0 && height > 0 ? { format: 'ktx2', width, height } : null;
}

/** The KTX2 file's key/value entries, as a Map from key to the value's bytes. */
export function ktx2KeyValues(bytes) {
  if (!isKtx2Bytes(bytes) || bytes.length < 80) throw ktx2Error('IMAGE_ASSET_KTX2_INVALID', 'not a KTX2 file');
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const offset = view.getUint32(56, true), length = view.getUint32(60, true), values = new Map();
  if (offset + length > bytes.length) throw ktx2Error('IMAGE_ASSET_KTX2_INVALID', 'key/value data outside the file');
  for (let at = offset; at + 4 <= offset + length;) {
    const size = view.getUint32(at, true), start = at + 4, end = start + size;
    if (end > offset + length) throw ktx2Error('IMAGE_ASSET_KTX2_INVALID', 'key/value entry truncated');
    const split = bytes.subarray(start, end).indexOf(0);
    if (split < 0) throw ktx2Error('IMAGE_ASSET_KTX2_INVALID', 'key without its terminating NUL');
    values.set(new TextDecoder().decode(bytes.subarray(start, start + split)), bytes.subarray(start + split + 1, end));
    at += Math.ceil((4 + size) / 4) * 4;
  }
  return values;
}

/** Rejects a file whose rows are not stored bottom first, the order `game asset ktx2` writes. */
export function requireKtx2Orientation(bytes) {
  const value = ktx2KeyValues(bytes).get('KTXorientation');
  const text = value ? new TextDecoder().decode(value).replace(/\0+$/, '') : null;
  if (text !== 'ru') throw ktx2Error('IMAGE_ASSET_KTX2_ORIENTATION', `the file stores ${text === null ? 'no KTXorientation' : `KTXorientation "${text}"`}; make it with game asset ktx2, which stores the bottom row first ("ru")`);
}

/** Uploaded size: 16 bytes per 4x4 block, or 4 per pixel for RGBA. */
export function ktx2UploadBytes(width, height, format) {
  return format === 'rgba' ? width * height * 4 : Math.ceil(width / 4) * Math.ceil(height / 4) * 16;
}
/** The target a texture of this size gets: block formats need whole blocks, so other sizes go RGBA. */
export function ktx2TargetFor(width, height, supported) {
  if (width % 4 !== 0 || height % 4 !== 0) return 'rgba';
  return KTX2_TARGETS.find(target => target === 'rgba' || supported.includes(target));
}

/** Turns RGBA rows stored bottom first back to top first, in place. */
export function flipRgbaRows(data, width, height) {
  const row = width * 4, swap = new Uint8Array(row);
  for (let top = 0, bottom = height - 1; top < bottom; top++, bottom--) {
    const a = top * row, b = bottom * row;
    swap.set(data.subarray(a, a + row)); data.copyWithin(a, b, b + row); data.set(swap, b);
  }
  return data;
}

/** Block formats a WebGL context can sample, from its extensions. */
export function webglKtx2Targets(gl) {
  const available = new Set(gl?.getSupportedExtensions?.() ?? []);
  return KTX2_TARGETS.filter(target => target === 'rgba' || available.has(EXTENSIONS[target]));
}
/** Block formats a WebGPU device can sample, from its features. */
export function webgpuKtx2Targets(hasFeature) {
  return KTX2_TARGETS.filter(target => target === 'rgba' || hasFeature(WEBGPU_FEATURES[target]));
}

// Images load before the renderer exists, so the first KTX2 load asks a throwaway WebGL2 context. The renderer then
// states what it really samples (setKtx2Targets); a texture of a format it lacks is refused rather than drawn black.
let supportedTargets = null;
function probeTargets() {
  try {
    const canvas = typeof OffscreenCanvas === 'function' ? new OffscreenCanvas(1, 1) : globalThis.document?.createElement?.('canvas');
    const gl = canvas?.getContext?.('webgl2') ?? canvas?.getContext?.('webgl');
    if (!gl) return ['rgba'];
    const targets = webglKtx2Targets(gl);
    gl.getExtension('WEBGL_lose_context')?.loseContext();
    return targets;
  } catch { return ['rgba']; }
}
export function ktx2SupportedTargets() { return supportedTargets ??= probeTargets(); }
export function setKtx2Targets(targets) {
  if (!Array.isArray(targets) || !targets.includes('rgba') || targets.some(target => !KTX2_TARGETS.includes(target))) throw Error('KTX2_TARGETS_INVALID');
  supportedTargets = Object.freeze([...targets]);
}
export function resetKtx2TargetsForTests() { supportedTargets = null; }

/** Loads one KTX2 image for the image broker: fetch, check, transcode in the Worker. */
export async function loadKtx2Image(url, { signal, onTiming, fetchImpl = globalThis.fetch, transcoder, targets = ktx2SupportedTargets() } = {}) {
  if (typeof transcoder?.transcode !== 'function') throw ktx2Error('IMAGE_ASSET_KTX2_TRANSCODER', 'no transcoder (ktx2-transcoder.mjs)');
  const started = globalThis.performance?.now?.() ?? Date.now();
  const response = await fetchImpl(url, { signal });
  if (!response.ok) throw ktx2Error('IMAGE_ASSET_LOAD_FAILED', `${url} (${response.status})`);
  const bytes = new Uint8Array(await response.arrayBuffer()), loaded = globalThis.performance?.now?.() ?? Date.now();
  const header = inspectKtx2Dimensions(bytes);
  if (!header) throw ktx2Error('IMAGE_ASSET_KTX2_INVALID', `${url} is not a KTX2 file`);
  requireKtx2Orientation(bytes);
  const target = ktx2TargetFor(header.width, header.height, targets);
  const result = await transcoder.transcode(bytes, target, { signal });
  if (result.width !== header.width || result.height !== header.height || result.format !== target) throw ktx2Error('IMAGE_ASSET_KTX2_INVALID', `${url} transcoded to ${result.width}x${result.height} ${result.format}`);
  const data = new Uint8Array(result.data);
  if (data.byteLength !== ktx2UploadBytes(header.width, header.height, target)) throw ktx2Error('IMAGE_ASSET_KTX2_INVALID', `${url} transcoded to ${data.byteLength} bytes`);
  try { onTiming?.({ load_event_ms: Math.max(0, loaded - started), decode_ms: Math.max(0, (globalThis.performance?.now?.() ?? Date.now()) - loaded) }); } catch {}
  return createKtx2Image(header.width, header.height, target, data, result.hasAlpha === true);
}

/** The decoded image object a lease carries; `close` drops its pixels once the broker releases it. */
export function createKtx2Image(width, height, format, data, hasAlpha = true) {
  const ktx2 = { format, data, hasAlpha };
  return Object.freeze({ width, height, naturalWidth: width, naturalHeight: height, ktx2: Object.freeze(ktx2), bytes: data.byteLength, close() {} });
}
export function isKtx2Image(image) { return image?.ktx2 != null && typeof image.ktx2.format === 'string'; }
/** For a caller that draws on a 2D canvas, as the cursor and the Canvas2D UI do: blocks cannot be drawn there. */
export function refuseKtx2Image(image, id, where) {
  if (isKtx2Image(image)) throw ktx2Error('IMAGE_ASSET_KTX2_UNSUPPORTED', `${id} is a KTX2 texture, which ${where} cannot draw; ship this image as PNG or WebP`);
  return image;
}

const canvases = new WeakMap();
/** An image a 2D canvas can draw: itself, or the pixels of a KTX2 one. Without WebGL those are never in blocks. */
export function canvasImage(image, id) {
  if (!isKtx2Image(image)) return image;
  const { format, data } = image.ktx2;
  if (format !== 'rgba') return refuseKtx2Image(image, id, 'a 2D canvas');
  let canvas = canvases.get(image);
  if (!canvas) {
    canvas = Object.assign(globalThis.document.createElement('canvas'), { width: image.width, height: image.height });
    const context = canvas.getContext('2d'), pixels = context.createImageData(image.width, image.height);
    pixels.data.set(data);
    context.putImageData(pixels, 0, 0);
    canvases.set(image, canvas);
  }
  return canvas;
}
