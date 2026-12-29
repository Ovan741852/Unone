// Following UI components (UiFollow): a component and its children are authored as
// if the followed point (an entity's position plus x, y world units) were at the
// stage centre, (50, 50). Each frame they move by where that point projects through
// the world camera, snapped to whole device pixels so text keeps its raster phase.
// A missing entity hides the component. Only the containers on the way to a
// following component are rebuilt; a component that did not move keeps its object.
import {visibleHeightOf} from './webgpu-snapshot.js';
const CENTRE = 50;

function translatedNode(node, dx, dy) {
  const out = { ...node };
  if (node.rect) out.rect = Object.freeze({ ...node.rect, x: node.rect.x + dx, y: node.rect.y + dy });
  if (Array.isArray(node.quads)) {
    out.quads = Object.freeze(node.quads.map(quad => Object.freeze(quad.transform ? { ...quad, transform: Object.freeze({ ...quad.transform, tx: quad.transform.tx + dx, ty: quad.transform.ty + dy }) } : { ...quad, rect: Object.freeze({ ...quad.rect, x: quad.rect.x + dx, y: quad.rect.y + dy }) })));
  }
  if (node.transform) out.transform = Object.freeze({ ...node.transform, tx: node.transform.tx + dx, ty: node.transform.ty + dy });
  if (Array.isArray(node.children)) out.children = Object.freeze(node.children.map(child => translatedNode(child, dx, dy)));
  return Object.freeze(out);
}

export function createUiFollow() {
  // ui root -> Set of containers holding a following component somewhere below, or null.
  const plans = new WeakMap();
  // following component -> {dx, dy, node} from the frame it last moved.
  const moved = new WeakMap();
  function planOf(ui) {
    let plan = plans.get(ui);
    if (plan !== undefined) return plan;
    const containers = new Set();
    const visit = node => {
      let found = false;
      for (const child of node.children ?? []) {
        if (child?.kind === 'component' && child.follow) found = true;
        else if (child?.kind === 'component' && visit(child)) found = true;
      }
      if (found) containers.add(node);
      return found;
    };
    plan = visit(ui) ? containers : null;
    plans.set(ui, plan);
    return plan;
  }
  function resolve(snapshot, surface) {
    const world = snapshot?.world, ui = world?.ui;
    if (!ui || !Array.isArray(ui.children)) return snapshot;
    const plan = planOf(ui);
    if (!plan) return snapshot;
    const width = Math.max(1, surface?.width || 1), height = Math.max(1, surface?.height || 1);
    const camera = world.camera ?? {};
    const visibleHeight = visibleHeightOf(camera);
    const visibleWidth = visibleHeight * width / height;
    const cx = camera.position?.x ?? 0, cy = camera.position?.y ?? 0;
    const entities = world.entities ?? {};
    const offset = follow => {
      const entity = Object.hasOwn(entities, follow.entity) ? entities[follow.entity] : undefined;
      if (!entity?.transform) return null;
      const x = CENTRE + (entity.transform.x + (follow.x ?? 0) - cx) / visibleWidth * 100;
      const y = CENTRE + (entity.transform.y + (follow.y ?? 0) - cy) / visibleHeight * 100;
      // Whole device pixels: the authored sub-pixel phase of every glyph is kept.
      return [Math.round(x * width / 100) * 100 / width - CENTRE, Math.round(y * height / 100) * 100 / height - CENTRE];
    };
    const place = node => {
      const delta = offset(node.follow);
      if (!delta) return null;
      const last = moved.get(node);
      if (last && last.dx === delta[0] && last.dy === delta[1]) return last.node;
      const next = translatedNode(node, delta[0], delta[1]);
      moved.set(node, { dx: delta[0], dy: delta[1], node: next });
      return next;
    };
    const rebuild = node => {
      const children = [];
      for (const child of node.children) {
        if (child?.kind === 'component' && child.follow) { const placed = place(child); if (placed) children.push(placed); }
        else if (plan.has(child)) children.push(rebuild(child));
        else children.push(child);
      }
      return Object.freeze({ ...node, children: Object.freeze(children) });
    };
    return { ...snapshot, world: { ...world, ui: rebuild(ui) } };
  }
  return { resolve };
}
