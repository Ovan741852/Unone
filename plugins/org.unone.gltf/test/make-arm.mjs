// A small moving GLB for tests: an arm of one quad on two joints (its upper half follows the second), a triangle held
// by the second joint without a skin, and a clip "bend" that turns that joint a quarter around z in one second.
// Normals are quantized, as gltf-transform writes them.
import {writeFileSync} from 'node:fs';

const f32 = list => Buffer.from(new Float32Array(list).buffer);
const pad = buffer => Buffer.concat([buffer, Buffer.alloc((4 - (buffer.length % 4)) % 4)]);

export function makeArm() {
  const half = Math.SQRT1_2, parts = [], accessors = [], bufferViews = [];
  let at = 0;
  const add = (bytes, componentType, type, count, extra = {}) => {
    const data = pad(bytes);
    parts.push(data);
    bufferViews.push({buffer: 0, byteOffset: at, byteLength: bytes.length, ...(extra.byteStride ? {byteStride: extra.byteStride} : {})});
    at += data.length;
    accessors.push({bufferView: bufferViews.length - 1, componentType, type, count, ...(extra.normalized ? {normalized: true} : {}), ...(extra.max ? {min: [0], max: extra.max} : {})});
    return accessors.length - 1;
  };
  const position = add(f32([0, 0, 0, 1, 0, 0, 0, 2, 0, 1, 2, 0]), 5126, 'VEC3', 4);
  const normal = add(Buffer.from([0, 0, 127, 0, 0, 0, 127, 0, 0, 0, 127, 0, 0, 0, 127, 0]), 5120, 'VEC3', 4, {normalized: true, byteStride: 4});
  const joints = add(Buffer.from([0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]), 5121, 'VEC4', 4);
  const weights = add(Buffer.from([255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0]), 5121, 'VEC4', 4, {normalized: true});
  const indices = add(Buffer.from(new Uint16Array([0, 1, 2, 1, 3, 2]).buffer), 5123, 'SCALAR', 6);
  const held = add(f32([0, 0, 0, 1, 0, 0, 0, 1, 0]), 5126, 'VEC3', 3);
  // The second joint stands at (0, 1, 0), so its inverse bind matrix moves back down.
  const inverse = add(f32([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, -1, 0, 1]), 5126, 'MAT4', 2);
  const times = add(f32([0, 1]), 5126, 'SCALAR', 2, {max: [1]});
  const turns = add(f32([0, 0, 0, 1, 0, 0, half, half]), 5126, 'VEC4', 2);
  const bin = Buffer.concat(parts);
  const gltf = {
    asset: {version: '2.0'}, scene: 0, scenes: [{nodes: [0, 3]}],
    extensionsRequired: ['KHR_mesh_quantization'], extensionsUsed: ['KHR_mesh_quantization'],
    nodes: [{name: 'shoulder', children: [1]}, {name: 'elbow', translation: [0, 1, 0], children: [2]}, {name: 'torch', mesh: 1, translation: [0, 1, 0]}, {name: 'arm', mesh: 0, skin: 0}],
    skins: [{joints: [0, 1], inverseBindMatrices: inverse}],
    meshes: [{name: 'Arm', primitives: [{attributes: {POSITION: position, NORMAL: normal, JOINTS_0: joints, WEIGHTS_0: weights}, indices, material: 0}]},
      {name: 'Torch', primitives: [{attributes: {POSITION: held}, material: 1}]}],
    materials: [{name: 'Skin'}, {name: 'Wood', pbrMetallicRoughness: {baseColorFactor: [0.5, 0.25, 0, 1]}}],
    animations: [{name: 'bend', samplers: [{input: times, output: turns}], channels: [{sampler: 0, target: {node: 1, path: 'rotation'}}]}],
    accessors, bufferViews, buffers: [{byteLength: bin.length}],
  };
  const json = Buffer.from(JSON.stringify(gltf)), jsonChunk = Buffer.concat([json, Buffer.alloc((4 - (json.length % 4)) % 4, 0x20)]);
  const head = Buffer.alloc(20), binHead = Buffer.alloc(8);
  [0x46546C67, 2, 28 + jsonChunk.length + bin.length, jsonChunk.length, 0x4E4F534A].forEach((n, i) => head.writeUInt32LE(n, i * 4));
  binHead.writeUInt32LE(bin.length, 0); binHead.writeUInt32LE(0x004E4942, 4);
  return Buffer.concat([head, jsonChunk, binHead, bin]);
}

if (process.argv[2]) writeFileSync(process.argv[2], makeArm());
