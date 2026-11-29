import test from 'node:test';
import assert from 'node:assert/strict';
import { createUiFollow } from './ui-follow.mjs';

const label = (id, entity, extra = {}) => Object.freeze({
  kind: 'component', id, component: 'name', follow: Object.freeze({ entity, y: -1 }),
  rect: Object.freeze({ x: 47, y: 48, width: 6, height: 2 }),
  children: Object.freeze([
    Object.freeze({ kind: 'panel', id: id + '-paper', rect: Object.freeze({ x: 47, y: 48, width: 6, height: 2 }) }),
    Object.freeze({ kind: 'image_batch', id: id + '-mark', rect: Object.freeze({ x: 49, y: 50, width: 2, height: 2 }),
      quads: Object.freeze([Object.freeze({ asset: 'a', rect: Object.freeze({ x: 49, y: 50, width: 2, height: 2 }) })]),
      transform: Object.freeze({ a: 1, b: 0, c: 0, d: 1, tx: 49, ty: 50 }) }),
  ]),
  ...extra,
});
function snapshot(entities, children) {
  const hud = Object.freeze({ kind: 'text', id: 'hud', rect: Object.freeze({ x: 1, y: 1, width: 5, height: 2 }), text: 'HUD' });
  return { world: { camera: { position: { x: 10, y: 5 }, zoom: 1, view_height: 20 }, entities,
    ui: Object.freeze({ kind: 'screen', id: 's', node: 's', children: Object.freeze([hud, ...children]) }) } };
}

test('a following component moves to where its entity projects, snapped to device pixels', () => {
  const follow = createUiFollow();
  const s = snapshot({ npc: { transform: { x: 14, y: 6 } } }, [label('tag', 'npc')]);
  const out = follow.resolve(s, { width: 1000, height: 500 });
  // Visible 40 x 20 world units: (14, 6 - 1) is 10% right of centre and level with it.
  const tag = out.world.ui.children[1];
  assert.deepEqual(tag.rect, { x: 57, y: 48, width: 6, height: 2 });
  assert.deepEqual(tag.children[0].rect, { x: 57, y: 48, width: 6, height: 2 });
  assert.deepEqual(tag.children[1].quads[0].rect, { x: 59, y: 50, width: 2, height: 2 });
  assert.equal(tag.children[1].transform.tx, 59);
  assert.equal(out.world.ui.children[0], s.world.ui.children[0], 'untouched nodes keep their objects');
  assert.equal(s.world.ui.children[1].rect.x, 47, 'the published tree is not modified');
  // 0.13 world units is 0.325 stage units, 3.25 device pixels: snapped to 3 pixels.
  const nudged = follow.resolve(snapshot({ npc: { transform: { x: 14.13, y: 6 } } }, [s.world.ui.children[1]]), { width: 1000, height: 500 });
  assert.ok(Math.abs(nudged.world.ui.children[1].rect.x - 57.3) < 1e-9);
});

test('a component that did not move keeps its object, a missing entity hides it, plain trees pass through', () => {
  const follow = createUiFollow();
  const tag = label('tag', 'npc');
  const a = follow.resolve(snapshot({ npc: { transform: { x: 14, y: 6 } } }, [tag]), { width: 1000, height: 500 });
  const b = follow.resolve(snapshot({ npc: { transform: { x: 14, y: 6 } } }, [tag]), { width: 1000, height: 500 });
  assert.equal(a.world.ui.children[1], b.world.ui.children[1]);
  const gone = follow.resolve(snapshot({}, [tag]), { width: 1000, height: 500 });
  assert.deepEqual(gone.world.ui.children.map(n => n.id), ['hud']);
  const plain = snapshot({}, []);
  assert.equal(follow.resolve(plain, { width: 10, height: 10 }), plain);
  // A follow nested in an ordinary component is reached through it.
  const group = Object.freeze({ kind: 'component', id: 'g', component: 'g', rect: Object.freeze({ x: 0, y: 0, width: 100, height: 100 }), children: Object.freeze([tag]) });
  const nested = follow.resolve(snapshot({ npc: { transform: { x: 10, y: 6 } } }, [group]), { width: 1000, height: 500 });
  assert.equal(nested.world.ui.children[1].children[0].rect.x, 47);
});
