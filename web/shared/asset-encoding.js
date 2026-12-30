import {IMAGE_DIMENSIONS_MAX_PREFIX_BYTES,inspectImageDimensions} from './image-dimensions.mjs';
export const imageDimensionsPrefixLimit=IMAGE_DIMENSIONS_MAX_PREFIX_BYTES;
export function inspectAuthoredImageDimensions(bytes){return inspectImageDimensions(bytes);}
// Accepted decoder routes, not a guarantee that bytes decode on this device.
export const DECODER_ROUTES = Object.freeze({
  mesh: { "unone-mesh-json": "application/json" },
  image: { svg: "image/svg+xml", png: "image/png", jpeg: "image/jpeg", webp: "image/webp", ktx2: "image/ktx2" },
  audio: { wav: "audio/wav", mp3: "audio/mpeg", ogg: "audio/ogg", flac: "audio/flac" },
  spine: { "spine-json": "application/json" },
  effekseer: { efkefc: "application/octet-stream", efk: "application/octet-stream" },
});

export function requireAssetEncoding(asset, decoder) {
  const encoding = asset.encoding;
  if (encoding == null) return; // Legacy manifests explicitly have unspecified encoding.
  const mime = DECODER_ROUTES[decoder]?.[encoding.format];
  if (encoding.decoder !== decoder || !mime || encoding.mime !== mime || encoding.format_version != null) {
    const error = new Error(`HOST_ASSET_ENCODING_UNSUPPORTED: ${asset.id} requests ${JSON.stringify(encoding)}`);
    error.code = "HOST_ASSET_ENCODING_UNSUPPORTED";
    throw error;
  }
}
// Presentation-owned asset catalog: an immutable, derived id index over ONE manifest generation.
// It is never a game/World authority. The index is built once (String(id) keys, last duplicate wins,
// exactly like the legacy per-draw Map); replacing the manifest requires a new catalog/generation.
// adopt:true freezes the caller's manifest in place (the official player owns its fetched JSON), so
// in-place edits throw instead of silently desynchronizing; the default copies before freezing.
const assetCatalogs = new WeakSet();
let assetCatalogGeneration = 0;
function invalidCatalog(message) {
  const error = new Error(`ASSET_CATALOG_INVALID: ${message}`);
  error.code = "ASSET_CATALOG_INVALID";
  return error;
}
// Iterative walks; arrays use index loops (no per-element key strings) and primitives are not stacked.
// Only JSON-like data is accepted: null, boolean, number, string, arrays and plain objects.
function childrenOf(value, visit) {
  if (Array.isArray(value)) { for (let i = 0; i < value.length; i++) visit(value[i]); }
  else { const keys = Object.keys(value); for (let i = 0; i < keys.length; i++) visit(value[keys[i]]); }
}
function assertPlainData(root) {
  const stack = [root];
  const visit = (child) => {
    if (child === null) return;
    const type = typeof child;
    if (type === "object") { stack.push(child); return; }
    if (type !== "boolean" && type !== "number" && type !== "string") throw invalidCatalog("manifest must be plain JSON data");
  };
  while (stack.length) {
    const value = stack.pop();
    if (!Array.isArray(value)) {
      const proto = Object.getPrototypeOf(value);
      if (proto !== Object.prototype && proto !== null) throw invalidCatalog("manifest must be plain JSON data");
    }
    childrenOf(value, visit);
  }
}
function deepFreeze(root) {
  const stack = [root];
  const visit = (child) => { if (child !== null && typeof child === "object" && !Object.isFrozen(child)) stack.push(child); };
  while (stack.length) { const value = stack.pop(); Object.freeze(value); childrenOf(value, visit); }
  return root;
}
function readOnlyIndex(index) {
  const view = Object.freeze({
    get: (id) => index.get(id), has: (id) => index.has(id), get size() { return index.size; },
    keys: () => index.keys(), values: () => index.values(), entries: () => index.entries(),
    forEach: (fn, self) => index.forEach((value, key) => fn.call(self, value, key, view)),
    [Symbol.iterator]: () => index.entries(),
  });
  return view;
}
export function createAssetCatalog(manifest, { adopt = false } = {}) {
  if (manifest != null && (typeof manifest !== "object" || Array.isArray(manifest))) throw invalidCatalog("manifest must be an object");
  const assets = manifest?.assets ?? [];
  if (!Array.isArray(assets)) throw invalidCatalog("assets must be an array");
  assets.forEach((asset, i) => {
    if (asset === null || typeof asset !== "object" || Array.isArray(asset)) throw invalidCatalog(`assets[${i}] must be an object`);
  });
  if (manifest != null) assertPlainData(manifest);
  // Everything is validated before freezing, so a rejected manifest is left untouched.
  const owned = deepFreeze(manifest == null ? { assets: [] } : adopt ? manifest : structuredClone(manifest));
  const index = new Map();
  for (const asset of owned.assets ?? []) index.set(String(asset.id), asset);
  const catalog = Object.freeze({ kind: "unone.asset-catalog", generation: ++assetCatalogGeneration, manifest: owned, size: index.size, specs: readOnlyIndex(index) });
  assetCatalogs.add(catalog);
  return catalog;
}
export function isAssetCatalog(value) { return assetCatalogs.has(value); }
export function assetCatalogSpecs(catalog) {
  if (!assetCatalogs.has(catalog)) throw new Error("ASSET_CATALOG_REQUIRED: getAssetCatalog must return a catalog from createAssetCatalog");
  return catalog.specs;
}

// Formats whose size a header gives before any pixels load. A KTX2 texture counts the bytes it uploads.
export const RASTER_FORMATS = Object.freeze(['png', 'jpeg', 'webp', 'ktx2']);
export const IMAGE_PRELOAD_PLAN_VERSION = 1;
export const IMAGE_PRELOAD_PLAN_MAX_BYTES = 1048576;
function preloadInvalid(detail) { throw new Error(`IMAGE_PRELOAD_PLAN_INVALID: ${detail}`); }
function utf8Length(text) {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) { const code = text.charCodeAt(i); if (code < 128) bytes++; else if (code < 2048) bytes += 2;
    else if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length && text.charCodeAt(i + 1) >= 0xdc00 && text.charCodeAt(i + 1) <= 0xdfff) { bytes += 4; i++; } else bytes += 3;
  }
  return bytes;
}
function preloadRecord(value, label, allowed = null) {
  if (!value || typeof value !== 'object' || Array.isArray(value) || ![Object.prototype, null].includes(Object.getPrototypeOf(value))) preloadInvalid(`${label} must be a plain JSON object`);
  for (const key of Reflect.ownKeys(value)) { const descriptor = Object.getOwnPropertyDescriptor(value, key);
    if (typeof key !== 'string' || !descriptor.enumerable || !Object.hasOwn(descriptor, 'value') || allowed && !allowed.includes(key)) preloadInvalid(`${label} has an unknown or non-JSON field`);
  }
}
function preloadArray(value, label, maximum) {
  if (!Array.isArray(value) || Object.getPrototypeOf(value) !== Array.prototype || value.length > maximum) preloadInvalid(`${label} must be a bounded JSON array`);
  for (const key of Reflect.ownKeys(value)) { if (key === 'length') continue; const descriptor = Object.getOwnPropertyDescriptor(value, key);
    if (typeof key !== 'string' || !/^(0|[1-9][0-9]*)$/.test(key) || Number(key) >= value.length || !descriptor.enumerable || !Object.hasOwn(descriptor, 'value')) preloadInvalid(`${label} has a non-JSON field`);
  }
  for (let i = 0; i < value.length; i++) if (!Object.hasOwn(value, i)) preloadInvalid(`${label} contains a hole`);
}
function preloadString(value, label, maximum) {
  if (typeof value !== 'string' || !value.length || value.length > maximum || utf8Length(value) > maximum) preloadInvalid(`${label} exceeds its UTF-8 string bound`);
}
function quotedUtf8Length(text) {
  let bytes = 2;
  for (let i = 0; i < text.length; i++) { const code = text.charCodeAt(i);
    if (code === 34 || code === 92) bytes += 2;
    else if (code < 32) bytes += code === 8 || code === 9 || code === 10 || code === 12 || code === 13 ? 2 : 6;
    else if (code < 128) bytes++;
    else if (code < 2048) bytes += 2;
    else if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length && text.charCodeAt(i + 1) >= 0xdc00 && text.charCodeAt(i + 1) <= 0xdfff) { bytes += 4; i++; }
    else bytes += code >= 0xd800 && code <= 0xdfff ? 6 : 3;
  }
  return bytes;
}
export function validateImagePreloadPlan(value, catalog) {
  const specs = assetCatalogSpecs(catalog); preloadRecord(value, 'plan', ['version','groups','startup','budget','dimensions','streamable','sounds']);
  function imageSpec(id) {
    preloadString(id, 'asset ID', 2048);
    const asset = specs.get(id);
    if (!asset || asset.kind !== 'texture2d') preloadInvalid(`image must be a declared texture2d: ${id}`);
    requireAssetEncoding(asset, 'image');
    return asset;
  }
  if (!Object.hasOwn(value, 'version') || !Object.hasOwn(value, 'groups') || !Object.hasOwn(value, 'startup') || value.version !== IMAGE_PRELOAD_PLAN_VERSION) preloadInvalid('version1, groups and startup are required');
  const budget = Object.hasOwn(value, 'budget') ? value.budget : null;
  if (Object.hasOwn(value, 'budget')) preloadRecord(budget, 'budget', ['max_bytes','max_entries']);
  const maxBytes = budget && Object.hasOwn(budget, 'max_bytes') ? budget.max_bytes : 64 * 1024 * 1024, maxEntries = budget && Object.hasOwn(budget, 'max_entries') ? budget.max_entries : 128;
  if (!Number.isSafeInteger(maxBytes) || maxBytes < 1 || maxBytes > 1073741824 || !Number.isSafeInteger(maxEntries) || maxEntries < 1 || maxEntries > 65536) preloadInvalid('budget must contain positive bounded integers');
  const canonicalBudget = Object.freeze({ max_bytes: maxBytes, max_entries: maxEntries });
  let encodedBytes = utf8Length(JSON.stringify({ version: IMAGE_PRELOAD_PLAN_VERSION, groups: {}, startup: [], budget: canonicalBudget }));
  const reserve = bytes => { encodedBytes += bytes; if (encodedBytes > IMAGE_PRELOAD_PLAN_MAX_BYTES) preloadInvalid('canonical encoded plan exceeds1MiB'); };
  preloadRecord(value.groups, 'groups'); const names = Object.keys(value.groups); if (names.length > 128) preloadInvalid('groups exceeds128');
  const groups = {}; let references = 0, groupIndex = 0;
  // A group may mix pictures and sounds. The canonical plan lists the sounds apart: `groups` stays what the image broker decodes.
  const sounds = new Map();
  function addSound(name, id) {
    preloadString(id, 'asset ID', 2048);
    const asset = specs.get(id); if (asset?.kind !== 'audio') preloadInvalid('sound must be a declared audio asset: ' + id);
    requireAssetEncoding(asset, 'audio');
    if (!sounds.has(name)) { sounds.set(name, new Set()); reserve(quotedUtf8Length(name) + 16); }
    if (!sounds.get(name).has(id)) reserve(quotedUtf8Length(id) + 1);
    sounds.get(name).add(id);
  }
  for (const name of names) { preloadString(name, 'group name', 128); const authored = value.groups[name]; preloadArray(authored, 'group references', 4096); references += authored.length; if (references > 16384) preloadInvalid('total references exceeds16384');
    reserve(quotedUtf8Length(name) + 3 + (groupIndex++ ? 1 : 0)); const ids = [];
    for (const id of authored) { if (specs.get(id)?.kind === 'audio') { addSound(name, id); continue; } imageSpec(id); reserve(quotedUtf8Length(id) + (ids.length ? 1 : 0)); ids.push(id); }
    Object.defineProperty(groups, name, { value: Object.freeze(ids), enumerable: true });
  }
  if (Object.hasOwn(value, 'sounds')) {
    preloadRecord(value.sounds, 'sounds');
    for (const [name, ids] of Object.entries(value.sounds)) {
      if (!Object.hasOwn(groups, name)) preloadInvalid('sounds must name a declared group: ' + name);
      preloadArray(ids, 'sound references', 4096); references += ids.length; if (references > 16384) preloadInvalid('total references exceeds16384');
      for (const id of ids) addSound(name, id);
    }
  }
  preloadArray(value.startup, 'startup', 128); const startup = [], seen = new Set();
  for (const name of value.startup) { preloadString(name, 'startup group', 128); if (!Object.hasOwn(groups, name) || seen.has(name)) preloadInvalid('startup groups must exist and be unique'); reserve(quotedUtf8Length(name) + (startup.length ? 1 : 0)); seen.add(name); startup.push(name); }
  const canonical = { version: IMAGE_PRELOAD_PLAN_VERSION, groups: Object.freeze(groups), startup: Object.freeze(startup), budget: canonicalBudget };
  if (sounds.size) canonical.sounds = Object.freeze(Object.fromEntries([...sounds].map(([name, ids]) => [name, Object.freeze([...ids])])));
  if (Object.hasOwn(value, 'streamable')) {
    preloadArray(value.streamable, 'streamable', 16384);
    const ids = new Set();
    for (const id of value.streamable) {
      imageSpec(id);
      if (ids.has(id) || Object.hasOwn(groups, id)) preloadInvalid('duplicate image preload selector: '+id);
      reserve(quotedUtf8Length(id) + (ids.size ? 1 : 0));
      ids.add(id);
    }
    canonical.streamable = Object.freeze([...ids]);
  }
  if(Object.hasOwn(value,'dimensions')){
    preloadRecord(value.dimensions,'dimensions');const dimensions={};
    if(Object.keys(value.dimensions).length>16384)preloadInvalid('dimensions exceeds16384');
    for(const [id,d]of Object.entries(value.dimensions)){imageSpec(id);preloadRecord(d,'dimensions entry',['format','width','height']);
      if(!RASTER_FORMATS.includes(d.format)||!Number.isSafeInteger(d.width)||!Number.isSafeInteger(d.height)||d.width<=0||d.height<=0||d.width>65536||d.height>65536||!Number.isSafeInteger(d.width*d.height*4))preloadInvalid('dimensions must be bounded raster sizes');
      if(specs.get(id).encoding&&specs.get(id).encoding.format!==d.format)preloadInvalid('dimensions format disagrees with manifest: '+id);
      Object.defineProperty(dimensions,id,{value:Object.freeze({format:d.format,width:d.width,height:d.height}),enumerable:true});
    }canonical.dimensions=Object.freeze(dimensions);
  }
  if (utf8Length(JSON.stringify(canonical)) > IMAGE_PRELOAD_PLAN_MAX_BYTES) preloadInvalid('canonical encoded plan exceeds1MiB');
  return Object.freeze(canonical);
}
