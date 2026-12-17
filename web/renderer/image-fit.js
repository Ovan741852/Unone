// How large each image is drawn, against the pixels it holds: which images cost memory that nobody sees.
// Off until start(); then one drawn frame in EVERY (or start({every})) is measured, so a run of the game's own screens collects the
// largest size each image was shown at. docs/texture-cache.md explains the report.
//
// A size is what the whole image would cover on screen, in drawing-buffer pixels along its own width and height: a
// sprite sheet of 4 x 4 cells shown 80 pixels wide needs 320. It comes from how fast texture coordinates change per
// pixel at points inside the drawn triangles, so tilted, perspective and stretched uses count as they look, and
// parts outside the screen do not count.
const EVERY = 10, TRIANGLES = 64;
// The size that covers this share of a mesh's drawn area: one stretched sliver must not decide for the whole mesh.
const SHARE = .9;
// Where a triangle is measured (barycentric): its middle; when a mesh has few triangles, points across each; and for
// one that covers much of the screen, the points of a screen grid inside it, which a ground running past the viewer needs.
const MIDDLE = [[1 / 3, 1 / 3, 1 / 3]], LATTICE = [], FEW = 8, STEPS = 4, GRID = 12;
for (let i = 0; i < STEPS; i++) for (let j = 0; i + j < STEPS; j++) LATTICE.push([(i + 1 / 3) / STEPS, (j + 1 / 3) / STEPS, 1 - (i + j + 2 / 3) / STEPS]);
// a, b, c are clip-space corners in pixels from the middle of the screen: [x, y, w].
function gridPoints(a, b, c, width, height) {
  const cross = (p, q) => [p[1] * q[2] - p[2] * q[1], p[2] * q[0] - p[0] * q[2], p[0] * q[1] - p[1] * q[0]];
  const bc = cross(b, c), ca = cross(c, a), ab = cross(a, b), volume = a[0] * bc[0] + a[1] * bc[1] + a[2] * bc[2], found = [];
  if (!volume) return found;
  for (let i = 0; i < GRID; i++) for (let j = 0; j < GRID; j++) {
    const x = ((i + .5) / GRID - .5) * width, y = ((j + .5) / GRID - .5) * height;
    const at = [bc, ca, ab].map(n => (n[0] * x + n[1] * y + n[2]) / volume), sum = at[0] + at[1] + at[2];
    if (Math.min(...at) >= 0 && sum > 0) found.push(at.map(value => value / sum));
  }
  return found;
}

// Textures the renderer builds from a declared image carry its ID; a Texture.clone() keeps it.
export function nameTexture(texture, id) { (texture.userData ??= {}).unoneAsset = id; return texture; }
const nameOf = texture => texture?.isTexture ? texture.userData?.unoneAsset ?? null : null;
const sizeOf = image => [image?.naturalWidth ?? image?.width ?? 0, image?.naturalHeight ?? image?.height ?? 0];
function covering(samples) {
  samples.sort((a, b) => a[0] - b[0]);
  let total = 0, area = 0;
  for (const sample of samples) total += sample[1];
  for (const [size, weight] of samples) { area += weight; if (area >= total * SHARE) return size; }
  return 0;
}

// window.unonePlayerImageFit: start(), then play, then report(). A configurable property, removed by the returned call.
export function installImageFitAccessor(target, getRenderer) {
  if ('unonePlayerImageFit' in target) return () => {};
  const fit = () => { const value = getRenderer()?.imageFit; if (!value) throw Error('IMAGE_FIT_UNAVAILABLE: the official WebGL renderer is not running yet'); return value; };
  const api = Object.freeze({start: options => fit().start(options), stop: () => fit().stop(), report: () => fit().report()});
  Object.defineProperty(target, 'unonePlayerImageFit', {value: api, configurable: true});
  return () => { if (target.unonePlayerImageFit === api) delete target.unonePlayerImageFit; };
}

export function createImageFit(THREE) {
  const rows = new Map(), modelView = new THREE.Matrix4(), instance = new THREE.Matrix4(), point = new THREE.Vector4();
  let active = false, every = EVERY, drawn = 0, measured = 0, run = 0;
  function note(id, image, width, height, where, throughShader = false) {
    if (!(width > 0) || !(height > 0)) return;
    let row = rows.get(id);
    if (!row) { const [w, h] = sizeOf(image); rows.set(id, row = {width: w, height: h, drawnWidth: 0, drawnHeight: 0, where: new Set(), throughShader: false, frames: 0, last: -1}); }
    if (row.last !== measured) { row.last = measured; row.frames++; }
    row.drawnWidth = Math.max(row.drawnWidth, width); row.drawnHeight = Math.max(row.drawnHeight, height);
    row.where.add(where); if (throughShader) row.throughShader = true;
  }
  // The instance drawn largest, with the part of the image it shows (a particle flipbook cell).
  function largest(mesh) {
    const matrices = mesh.instanceMatrix.array, cells = mesh.geometry.attributes.aCell?.array;
    let best = -1, found = -1;
    for (let i = 0; i < mesh.count; i++) {
      const o = i * 16, size = Math.hypot(matrices[o + 4], matrices[o + 5], matrices[o + 6]) / (cells ? cells[i * 4 + 3] || 1 : 1);
      if (size > best) { best = size; found = i; }
    }
    return found;
  }
  function measure(mesh, camera, width, height) {
    const material = Array.isArray(mesh.material) ? mesh.material[0] : mesh.material, textures = [];
    if (nameOf(material?.map)) textures.push([material.map, false]);
    for (const uniform of Object.values(material?.uniforms ?? {})) if (nameOf(uniform?.value)) textures.push([uniform.value, true]);
    const {position, uv, unoneOffset: offset} = mesh.geometry?.attributes ?? {}, index = mesh.geometry?.index;
    if (!textures.length || !position || !uv) return;
    modelView.multiplyMatrices(camera.matrixWorldInverse, mesh.matrixWorld);
    let cellWidth = 1, cellHeight = 1;
    if (mesh.isInstancedMesh) {
      const at = largest(mesh); if (at < 0) return;
      mesh.getMatrixAt(at, instance); modelView.multiply(instance);
      const cell = mesh.geometry.attributes.aCell; if (cell) { cellWidth = cell.getZ(at) || 1; cellHeight = cell.getW(at) || 1; }
    }
    const range = mesh.geometry.drawRange, last = Math.min(index ? index.count : position.count, range.start + range.count);
    const step = Math.max(1, Math.floor((last - range.start) / 3 / TRIANGLES)) * 3, widths = [], heights = [];
    const clip = i => {
      point.set(position.getX(i), position.getY(i), position.getZ(i), 1).applyMatrix4(modelView);
      if (offset) { point.x += offset.getX(i); point.y += offset.getY(i); }
      point.applyMatrix4(camera.projectionMatrix);
      return [point.x * width / 2, point.y * height / 2, point.w, uv.getX(i), uv.getY(i)];
    };
    const few = last - range.start <= FEW * 3;
    for (let k = range.start; k + 2 < last; k += step) {
      const [a, b, c] = [0, 1, 2].map(i => clip(index ? index.getX(k + i) : k + i));
      const u1 = b[3] - a[3], v1 = b[4] - a[4], u2 = c[3] - a[3], v2 = c[4] - a[4], texels = u1 * v2 - u2 * v1;
      if (Math.abs(texels) < 1e-12) continue;
      // Clip-space x, y and w change evenly across the image; what they are on screen is x/w and y/w.
      const alongU = [0, 1, 2].map(i => ((b[i] - a[i]) * v2 - (c[i] - a[i]) * v1) / texels);
      const alongV = [0, 1, 2].map(i => ((c[i] - a[i]) * u1 - (b[i] - a[i]) * u2) / texels);
      const grid = few ? gridPoints(a, b, c, width, height) : [], onGrid = grid.length >= 4;
      const points = onGrid ? grid : few ? LATTICE : MIDDLE;
      for (const [i, j, l] of points) {
        const w = a[2] * i + b[2] * j + c[2] * l; if (!(w > 0)) continue;
        const x = (a[0] * i + b[0] * j + c[0] * l) / w, y = (a[1] * i + b[1] * j + c[1] * l) / w;
        if (Math.abs(x) > width / 2 || Math.abs(y) > height / 2) continue;
        const xu = (alongU[0] - x * alongU[2]) / w, yu = (alongU[1] - y * alongU[2]) / w;
        const xv = (alongV[0] - x * alongV[2]) / w, yv = (alongV[1] - y * alongV[2]) / w;
        const area = onGrid ? 2 * width * height / GRID / GRID : Math.abs((xu * yv - xv * yu) * texels) / points.length;
        if (!(area > 0)) continue;
        widths.push([Math.hypot(xu, yu), area]); heights.push([Math.hypot(xv, yv), area]);
      }
    }
    if (!widths.length) return;
    const w = covering(widths) / cellWidth, h = covering(heights) / cellHeight;
    for (const [texture, shader] of textures) note(nameOf(texture), texture.image, w / (texture.repeat?.x || 1), h / (texture.repeat?.y || 1), 'world', shader);
  }
  return {
    get active() { return active; },
    // A still interface is not composed again by itself; it compares this and measures what it already shows.
    get run() { return run; },
    start(options = {}) { every = options.every ?? EVERY; rows.clear(); drawn = measured = 0; active = true; run++; },
    stop() { active = false; },
    // Called with everything placed and the sprites not yet packed into batches.
    world(scene, camera, width, height) {
      if (!active || drawn++ % every) return;
      measured++; scene.updateMatrixWorld(); camera.updateMatrixWorld();
      scene.traverseVisible(object => { if (object.isMesh && object.count !== 0) measure(object, camera, width, height); });
    },
    // One interface quad: its axes in pixels and the part of the image it shows.
    ui(texture, axisX, axisY, uv) {
      const id = active ? nameOf(texture) : null;
      if (id) note(id, texture.image, Math.hypot(...axisX) / Math.abs(uv[2] - uv[0]), Math.hypot(...axisY) / Math.abs(uv[3] - uv[1]), 'ui');
    },
    // held: the texture cache's owners, so an image kept in memory without being drawn shows too. cache: its budget.
    report(held = [], cache = null) {
      const images = new Map();
      const at = id => { let row = images.get(id); if (!row) images.set(id, row = {id, bytes: 0, copies: 0}); return row; };
      for (const owner of held) if (owner.asset_id) { const row = at(owner.asset_id); row.bytes += owner.bytes; row.copies++; }
      for (const id of rows.keys()) at(id);
      let bytes = 0, fitted = 0;
      for (const row of images.values()) {
        const seen = rows.get(row.id);
        if (!seen) { Object.assign(row, {width: null, height: null, drawn_width: 0, drawn_height: 0, larger_by: null, seen_frames: 0, drawn_in: [], through_shader: false}); bytes += row.bytes; continue; }
        const across = seen.width / seen.drawnWidth, down = seen.height / seen.drawnHeight;
        Object.assign(row, {width: seen.width, height: seen.height, drawn_width: Math.round(seen.drawnWidth), drawn_height: Math.round(seen.drawnHeight),
          larger_by: Math.round(Math.min(across, down) * 10) / 10, seen_frames: seen.frames, drawn_in: [...seen.where], through_shader: seen.throughShader});
        bytes += row.bytes; fitted += row.bytes / Math.max(1, across) / Math.max(1, down);
      }
      return {measured_frames: measured, ...(cache ? {cache} : {}), held_bytes_estimate: bytes, fitted_bytes_estimate: Math.round(fitted),
        images: [...images.values()].sort((a, b) => b.bytes - a.bytes || (a.id < b.id ? -1 : 1))};
    },
  };
}
