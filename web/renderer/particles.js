// Batched camera-facing particle quads. Geometry, textures and alpha groups are
// pooled by authored shape or image/blend; particles never allocate individual Sprites.
// Image particles (emitter `texture`) borrow the sprite texture cache through
// options.imageTexture(id) and are left out until their image is ready.
// A flipbook particle's `uv` cell is its own source: a Texture clone with offset/repeat
// that shares the image's GPU source, disposed here or with the image (the image itself is not ours).
// Particles that cross-fade flipbook cells (`uv_next`, `frame_blend`) or dissolve (`erosion`) are
// drawn from 'fx:' sources instead: the whole image (or shape) with per-instance cell, next cell and
// effect attributes, so cells of one image share a draw.
import {blendOver} from './shader-materials.js';
import {cloneTexture} from './texture-cache-policy.js';
const SHAPES = ['soft_circle', 'diamond', 'ring', 'streak'];
const ALPHA_BINS = 8;
const COLOR_BINS = 8;
const IDLE_GROUP_FRAMES = 120;
// What an 'fx:' group has per instance: its cell, the next one, and what fxMaterial says of aFx.
const FX_ATTRIBUTES = ['aCell', 'aCellNext', 'aFx'];

function makeTexture(THREE, shape) {
  const size = 32, pixels = new Uint8Array(size * size * 4);
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) {
    const u = (x + .5) / size * 2 - 1, v = (y + .5) / size * 2 - 1;
    const radius = Math.hypot(u, v);
    let alpha = 1 - smoothstep(.72, 1, radius);
    if (shape === 'ring') alpha = (1 - smoothstep(.10, .24, Math.abs(radius - .72))) * (1 - smoothstep(.90, 1, radius));
    else if (shape === 'diamond') alpha = 1 - smoothstep(.82, 1, Math.abs(u) + Math.abs(v));
    else if (shape === 'streak') alpha = 1 - smoothstep(.72, 1, Math.hypot(u * 2.6, v));
    const index = (y * size + x) * 4;
    pixels[index] = pixels[index + 1] = pixels[index + 2] = 255;
    pixels[index + 3] = Math.round(Math.max(0, Math.min(1, alpha)) * 255);
  }
  const texture = new THREE.DataTexture(pixels, size, size, THREE.RGBAFormat);
  texture.flipY = false; texture.minFilter = THREE.LinearFilter; texture.magFilter = THREE.LinearFilter;
  texture.wrapS = texture.wrapT = THREE.ClampToEdgeWrapping;
  texture.colorSpace = THREE.SRGBColorSpace; texture.needsUpdate = true;
  return texture;
}

function smoothstep(edge0, edge1, value) {
  const t = Math.max(0, Math.min(1, (value - edge0) / (edge1 - edge0)));
  return t * t * (3 - 2 * t);
}

// MeshBasicMaterial with per-instance flipbook cells and erosion. aFx: frame blend, erosion threshold,
// erosion softness, erosion on. The alpha below the threshold is eaten away (alpha * smoothstep).
function fxMaterial(material) {
  material.onBeforeCompile = shader => {
    shader.vertexShader = shader.vertexShader
      .replace('#include <common>', '#include <common>\nattribute vec4 aCell;\nattribute vec4 aCellNext;\nattribute vec4 aFx;\nvarying vec2 vCellUv;\nvarying vec2 vCellNextUv;\nvarying vec4 vFx;')
      .replace('#include <uv_vertex>', '#include <uv_vertex>\nvCellUv = aCell.xy + uv * aCell.zw;\nvCellNextUv = aCellNext.xy + uv * aCellNext.zw;\nvFx = aFx;');
    shader.fragmentShader = shader.fragmentShader
      .replace('#include <common>', '#include <common>\nvarying vec2 vCellUv;\nvarying vec2 vCellNextUv;\nvarying vec4 vFx;')
      .replace('#include <map_fragment>', [
        '#ifdef USE_MAP',
        '  vec4 sampledDiffuseColor = mix(texture2D(map, vCellUv), texture2D(map, vCellNextUv), vFx.x);',
        '  if (vFx.w > 0.5) sampledDiffuseColor.a *= smoothstep(vFx.y, vFx.y + vFx.z, sampledDiffuseColor.a);',
        '  diffuseColor *= sampledDiffuseColor;',
        '#endif',
      ].join('\n'));
  };
  material.customProgramCacheKey = () => 'unone-particle-fx-v1';
  return material;
}

function capacityFor(count) { return 2 ** Math.ceil(Math.log2(Math.max(1, count))); }
function colorBin(value) { return Math.max(0, Math.min(COLOR_BINS - 1, Math.round(Math.max(0, Math.min(1, value)) * (COLOR_BINS - 1)))); }

export function createParticleRenderer(THREE, scene, { imageTexture = null } = {}) {
  const geometry = new THREE.PlaneGeometry(1, 1);
  const textures = new Map(SHAPES.map(shape => [shape, makeTexture(THREE, shape)]));
  // Sources are the four shapes, then each image id in the order first drawn; a group's key holds its source index.
  const sources = [...SHAPES], sourceIndex = new Map(SHAPES.map((shape, i) => [shape, i])), frameImages = new Map(), cellTextures = new Map();
  const isFx = source => source.startsWith('fx:');
  const baseOf = source => isFx(source) ? source.slice(3) : source;
  const isImage = source => baseOf(source).startsWith('image:');
  const fxOf = particle => (Array.isArray(particle.uv_next) && particle.uv_next.length === 4) || (Array.isArray(particle.erosion) && particle.erosion.length === 2);
  function indexOf(source) { let index = sourceIndex.get(source); if (index === undefined) { index = sources.length; sources.push(source); sourceIndex.set(source, index); } return index; }
  // -1 while its image is not there.
  function sourceFor(particle) {
    const id = typeof particle.texture === 'string' && particle.texture ? particle.texture : null;
    const fx = fxOf(particle);
    if (id && imageTexture) {
      let ready = frameImages.get(id);
      if (ready === undefined) { ready = !!imageTexture(id); frameImages.set(id, ready); }
      if (!ready) return -1;
      if (fx) return indexOf('fx:image:' + id);
      const uv = Array.isArray(particle.uv) && particle.uv.length === 4 ? particle.uv : null;
      return indexOf('image:' + id + (uv ? '#' + uv.join(',') : ''));
    }
    const shape = SHAPES[Math.max(0, SHAPES.indexOf(particle.sprite_shape))];
    return fx ? indexOf('fx:' + shape) : SHAPES.indexOf(shape);
  }
  function mapFor(source) {
    if (isFx(source)) { const base = baseOf(source); return base.startsWith('image:') ? imageTexture(base.slice(6)) : textures.get(base); }
    if (!isImage(source)) return textures.get(source);
    const hash = source.indexOf('#'), image = imageTexture(hash < 0 ? source.slice(6) : source.slice(6, hash));
    if (hash < 0 || !image) return image;
    let cell = cellTextures.get(source);
    if (!cell || cell.source !== image.source) {
      cell?.dispose(); const [u, v, w, h] = source.slice(hash + 1).split(',').map(Number);
      cell = cloneTexture(image); cell.offset.set(u, image.flipY ? 1 - v - h : v); cell.repeat.set(w, h); cellTextures.set(source, cell);
      const clone = cell, retire = () => { image.removeEventListener('dispose', retire); clone.dispose(); if (cellTextures.get(source) === clone) cellTextures.delete(source); };
      image.addEventListener('dispose', retire);
    }
    return cell;
  }
  function cellAspect(source) { const hash = source.indexOf('#'); if (hash < 0) return 1; const [, , w, h] = source.slice(hash + 1).split(',').map(Number); return w > 0 && h > 0 ? w / h : 1; }
  function aspectOf(map) { const image = map?.image; const w = Number(image?.naturalWidth ?? image?.width), h = Number(image?.naturalHeight ?? image?.height); return w > 0 && h > 0 ? w / h : 1; }
  const groups = new Map(), pending = new Map();
  const object = new THREE.Object3D(), identity = new THREE.Quaternion();
  let count = 0, retainedCapacity = 0, fxCapacity = 0, compactions = 0, disposed = false;

  function disposeGroup(group) {
    scene.remove(group.mesh); group.mesh.dispose(); group.material.dispose();retainedCapacity-=group.capacity;
    if (group.fx) { group.mesh.geometry.dispose(); fxCapacity -= group.capacity; }
  }
  function fxGeometry(capacity) {
    const instanced = geometry.clone();
    for (const name of FX_ATTRIBUTES) {
      const attribute = new THREE.InstancedBufferAttribute(new Float32Array(capacity * 4), 4);
      attribute.setUsage(THREE.DynamicDrawUsage); instanced.setAttribute(name, attribute);
    }
    return instanced;
  }
  function createGroup(key, {shape, additive, alphaBin, tint, layer}, capacity) {
    const map = mapFor(shape), fx = isFx(shape);
    const material = new THREE.MeshBasicMaterial({
      map, color: tint, vertexColors: false, transparent: true,
      opacity: alphaBin / (ALPHA_BINS - 1), alphaTest: 0.01, depthTest: true, depthWrite: false,
      // One pass: three.js otherwise draws transparent DoubleSide twice and re-flags the material before each pass.
      side: THREE.DoubleSide, forceSinglePass: true, toneMapped: false,
      ...blendOver(THREE, additive),
    });
    if (fx) fxMaterial(material);
    const mesh = new THREE.InstancedMesh(fx ? fxGeometry(capacity) : geometry, material, capacity);
    mesh.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
    mesh.frustumCulled = false;
    mesh.count = 0; mesh.visible = false;
    scene.add(mesh);
    const group = {mesh, material, capacity, shape, additive, alphaBin, layer, idleFrames:0, fx, flipY:map?.flipY===true, aspect:isImage(shape)?aspectOf(map)*(fx?1:cellAspect(shape)):1,
      debugKey:`${shape}|${additive?1:0}|${alphaBin}|${Math.round(tint.r*(COLOR_BINS-1))}|${Math.round(tint.g*(COLOR_BINS-1))}|${Math.round(tint.b*(COLOR_BINS-1))}`};
    groups.set(key, group);
    retainedCapacity+=capacity; if (fx) fxCapacity += capacity;
    return group;
  }

  function compactPool() {
    let planned=retainedCapacity;
    for(const [key,list] of pending)if(list.length){const old=groups.get(key)?.capacity??0;if(old<list.length)planned+=capacityFor(list.length)-old;}
    // Active bins need less than twice their live count after power-of-two rounding.
    // Keep short-term headroom; crossing the high-water budget compacts toward a separate
    // low-water budget, so a stable scene does not resize buffers on subsequent frames.
    const high=Math.max(4096,count*4),low=Math.max(2048,count*2);
    if(planned<=high)return;
    const candidates=[];
    for(const [key,group] of groups){const n=pending.get(key)?.length??0,needed=n?capacityFor(n):0;
      if(group.capacity>needed)candidates.push({key,group,needed,saving:group.capacity-needed});}
    candidates.sort((a,b)=>b.saving-a.saving);compactions++;
    for(const {key,group,needed,saving} of candidates){
      if(planned<=low)break;
      disposeGroup(group);groups.delete(key);
      if(needed)createGroup(key,lookOf(key),needed);
      else pending.delete(key);
      planned-=saving;
    }
  }

  // What one batch shares, packed into its key: numeric bins avoid allocating a temporary string for every particle on
  // every draw. A frame without a 3D camera adds the place on its sprites' layers.
  function keyOf(particle, alpha, sourceIndex, placeOf, flat) {
    const alphaBin = Math.max(1, Math.min(ALPHA_BINS - 1, Math.round(alpha * (ALPHA_BINS - 1))));
    const rBin = colorBin(particle.color?.[0] ?? 1), gBin = colorBin(particle.color?.[1] ?? 1), bBin = colorBin(particle.color?.[2] ?? 1);
    const tinted=((((sourceIndex*2+(particle.additive===true?1:0))*ALPHA_BINS+alphaBin)*COLOR_BINS+rBin)*COLOR_BINS+gBin)*COLOR_BINS+bBin;
    return flat?`${tinted}@${Math.floor(placeOf(particle))}`:tinted;
  }
  function lookOf(key) {
    const at=typeof key==='string'?key.indexOf('@'):-1,layer=at<0?null:Number(key.slice(at+1));
    let packed=at<0?key:Number(key.slice(0,at));
    const bBin=packed%COLOR_BINS;packed=Math.floor(packed/COLOR_BINS);
    const gBin=packed%COLOR_BINS;packed=Math.floor(packed/COLOR_BINS);
    const rBin=packed%COLOR_BINS;packed=Math.floor(packed/COLOR_BINS);
    const alphaBin=packed%ALPHA_BINS;packed=Math.floor(packed/ALPHA_BINS);
    return {shape:sources[Math.floor(packed/2)],additive:packed%2===1,alphaBin,layer,
      tint:new THREE.Color(rBin / (COLOR_BINS - 1), gBin / (COLOR_BINS - 1), bBin / (COLOR_BINS - 1))};
  }
  // Sorts the particles that show into the batches of `pending`.
  function collect(samples, placeOf, flat) {
    for(const list of pending.values())list.length=0;
    count = 0; frameImages.clear();
    for (const particle of samples) {
      const alpha = Math.max(0, Math.min(1, Number(particle.color?.[3] ?? 1)));
      if (alpha <= 0 || !(particle.size > 0)) continue;
      const source=sourceFor(particle);
      if(source<0)continue;
      const key=keyOf(particle,alpha,source,placeOf,flat);
      let list = pending.get(key); if (!list) pending.set(key, list = []);
      list.push(particle); count++;
    }
  }
  function groupFor(key, size) {
    const group = groups.get(key);
    if (group && group.capacity >= size) return group;
    if (group) disposeGroup(group);
    return createGroup(key, lookOf(key), capacityFor(size));
  }
  function farthestFirst(particles, from) {
    particles.sort((a, b) => {
      const da = (a.position.x-from.x)**2+(a.position.y-from.y)**2+(a.position.z-from.z)**2;
      const db = (b.position.x-from.x)**2+(b.position.y-from.y)**2+(b.position.z-from.z)**2;
      return db-da;
    });
  }
  // Cells are top-left texture rects; a flipped image keeps its first row at the top (v from the bottom).
  function setCell(attribute, i, [u, v, w, h], flipY) { attribute.setXYZW(i, u, flipY ? 1 - v - h : v, w, h); }
  // One particle's cells and erosion; returns how much wider than high its cell is.
  function setFx(group, i, p) {
    const {aCell, aCellNext, aFx} = group.mesh.geometry.attributes;
    const own = Array.isArray(p.uv) && p.uv.length === 4 ? p.uv : [0, 0, 1, 1];
    const next = Array.isArray(p.uv_next) && p.uv_next.length === 4 ? p.uv_next : own;
    setCell(aCell, i, own, group.flipY); setCell(aCellNext, i, next, group.flipY);
    const erosion = Array.isArray(p.erosion) && p.erosion.length === 2 ? p.erosion : null;
    aFx.setXYZW(i, Number(p.frame_blend ?? 0), erosion ? erosion[0] : 0, erosion ? erosion[1] : 1, erosion ? 1 : 0);
    return own[2] > 0 && own[3] > 0 ? own[2] / own[3] : 1;
  }
  // Upload only the live instances, not the pooled capacity.
  function upload(attribute, length) { attribute.clearUpdateRanges(); attribute.addUpdateRange(0, length); attribute.needsUpdate = true; }
  function fill(group, particles, facing) {
    const {mesh, layer} = group;
    for (let i = 0; i < particles.length; i++) {
      const p = particles[i], aspect = group.fx ? group.aspect * setFx(group, i, p) : group.aspect;
      // Clear of the band its layer's sprites keep their own order in (SPRITE_ORDER_BAND).
      object.position.set(p.position.x, p.position.y, layer === null ? p.position.z : Math.max(p.position.z ?? 0, layer / 1000 + 5e-4));
      object.quaternion.copy(facing);
      object.rotateZ(p.rotation ?? 0);
      object.scale.set(p.size * aspect, p.size, 1);
      object.updateMatrix(); mesh.setMatrixAt(i, object.matrix);
    }
    mesh.count = particles.length; mesh.visible = particles.length > 0;
    upload(mesh.instanceMatrix, particles.length * 16);
    if (group.fx) for (const name of FX_ATTRIBUTES) upload(mesh.geometry.attributes[name], particles.length * 4);
  }
  // Hides the groups this frame has nothing for, and lets go of those that stay empty.
  function retireIdle() {
    for (const [key, group] of groups) {
      const list=pending.get(key);
      if(!list?.length){
        group.mesh.count=0;group.mesh.visible=false; // an empty group is skipped, not set up and drawn with no instances
        if(++group.idleFrames>=IDLE_GROUP_FRAMES){disposeGroup(group);groups.delete(key);pending.delete(key);}
      }
      // Scratch capacity can be reused, but samples from the previous world must not stay alive.
      if(list)list.length=0;
    }
  }

  // `placeOf` gives a particle's place among what else is drawn (shared/picture-list.mjs); `flat` is a frame without a
  // 3D camera, whose places stand on the layers of its sprites.
  function draw(samples = [], camera = null, placeOf = particle => particle.additive === true ? .5 : 0, flat = false) {
    if (disposed) return;
    collect(samples, placeOf, flat);
    compactPool();
    for (const [key, particles] of pending) {
      if(!particles.length)continue;
      const group = groupFor(key, particles.length);
      if (!group.additive && camera?.position) farthestFirst(particles, camera.position);
      group.idleFrames=0;
      // The fainter first, without reaching the next place.
      group.mesh.renderOrder=placeOf(particles[0])+group.alphaBin*1e-9;
      fill(group, particles, camera?.quaternion ?? identity);
    }
    retireIdle();
  }

  return {
    draw,
    contextLost(retire){retire(geometry);for(const texture of textures.values())retire(texture);for(const group of groups.values()){retire(group.mesh);retire(group.material);if(group.fx)retire(group.mesh.geometry);}},
    get count() { return count; },
    metrics(){return {groups:groups.size,capacity:retainedCapacity,instance_buffer_bytes:retainedCapacity*64+fxCapacity*48,compactions};},
    get drawCalls() { let total=0; for (const group of groups.values()) if (group.mesh.count > 0) total++; return total; },
    get debugBatches() { return [...groups.values()].map(group=>({key:group.debugKey,count:group.mesh.count,firstMatrix:[...group.mesh.instanceMatrix.array.slice(0,16)],...(group.fx?{firstFx:[...group.mesh.geometry.attributes.aFx.array.slice(0,4)],firstCell:[...group.mesh.geometry.attributes.aCell.array.slice(0,4)],firstCellNext:[...group.mesh.geometry.attributes.aCellNext.array.slice(0,4)]}:{})})); },
    dispose() {
      if (disposed) return; disposed = true;
      for (const group of groups.values()) disposeGroup(group);
      groups.clear();pending.clear(); geometry.dispose(); for (const texture of textures.values()) texture.dispose(); textures.clear();
      for (const cell of cellTextures.values()) cell.dispose(); cellTextures.clear(); count = 0;
    },
  };
}
