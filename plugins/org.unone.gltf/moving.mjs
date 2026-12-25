// gltf.apply_moving: what a project needs to draw many moving copies of a model with skins and animations. The
// importer bakes the poses, runtime/unone-moving.luau plays them, and a scene shader material moves the vertices.
import {mkdir, readFile, writeFile} from 'node:fs/promises';
import {dirname, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
export const MOVING_ID = 'unone.gltf.moving', IMAGE_ID = 'unone.gltf.image';
const EXTENSION = {'image/jpeg': 'jpg', 'image/webp': 'webp'};
const own = file => readFile(resolve(HERE, 'runtime', file), 'utf8');

/** The data, image and texture assets of model `base`. */
export function movingAssets(base, input, gltf, {fps, scale, clips, levels} = {}) {
  const bake = {importer: MOVING_ID, inputs: {model: input}, params: {...(fps ? {fps} : {}), ...(scale ? {scale} : {}), ...(clips ? {clips} : {}), ...(levels === false ? {levels} : {})}};
  return [
    {id: `data://${base}.info`, kind: 'data', source: `assets/imported/${base}.info.json`,
      encoding: {format: 'json', mime: 'application/json', decoder: 'json'}, import: {...bake, product: 'info'}},
    {id: `data://${base}.moving`, kind: 'data', source: `assets/imported/${base}.moving.bin`,
      encoding: {format: 'binary', mime: 'application/octet-stream', decoder: 'bytes'}, import: {...bake, product: 'data'}},
    ...(gltf.images ?? []).map((image, index) => ({id: `texture://${base}-${index}`, kind: 'texture2d',
      source: `assets/imported/${base}-${index}.${EXTENSION[image.mimeType] ?? 'png'}`,
      import: {importer: IMAGE_ID, product: 'image', inputs: {model: input}, params: {index}}})),
  ];
}

/** The scene.shader_materials entry: one per model, because its samplers read that model's poses. */
export async function movingMaterial() {
  return {
    vertex: await own('moving.vert.glsl'), fragment: await own('moving.frag.glsl'), uniforms: {light: [0.4, 1, 0.5]},
    attributes: [{name: 'joints', size: 4}, {name: 'weights', size: 4}, {name: 'facing', size: 3}],
    varyings: [{name: 'world_facing', size: 3}, {name: 'world_place', size: 3}, {name: 'copy_extra', size: 4, interpolation: 'flat'}],
    samplers: {poses: {}, copies: {}},
  };
}

export const movingUse = (base, images) => `local Moving = require("./unone-moving")
local crowd = Moving.new(api, {id = "${base}", material = "${base}", asset = "${base}", textures = {${
  Array.from({length: images}, (_, index) => `"texture://${base}-${index}"`).join(', ')}}})
-- every frame:
crowd:begin(); crowd:add({x = 0, y = 0, z = 0, clip = "<clip>", time = seconds}); crowd:finish()`;

/** The module beside the entry script: its path, and whether the project changed its copy. */
export async function modulePlan(project, config) {
  const path = resolve(project, dirname(config.entry_script ?? 'main.luau'), 'unone-moving.luau');
  const source = await own('unone-moving.luau'), existing = await readFile(path, 'utf8').catch(() => null);
  return {path, source, status: existing === null ? 'new' : existing === source ? 'unchanged' : 'changed'};
}

export async function installMoving(project, config, base, module) {
  const effects = [];
  if (module.status !== 'unchanged') {
    await mkdir(dirname(module.path), {recursive: true});
    await writeFile(module.path, module.source, 'utf8');
    effects.push(`wrote ${module.path}`);
  }
  if (config.main_scene) {
    const path = resolve(project, config.main_scene), scene = JSON.parse(await readFile(path, 'utf8'));
    if (!scene.shader_materials?.[base]) {
      scene.shader_materials = {...scene.shader_materials, [base]: await movingMaterial()};
      await writeFile(path, `${JSON.stringify(scene, null, 2)}\n`, 'utf8');
      effects.push(`added shader material "${base}" to ${config.main_scene}`);
    }
  }
  return effects;
}
