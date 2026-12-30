import assert from 'node:assert/strict';
import test from 'node:test';
import { deviceKind, startHostData } from './page-facts.mjs';

const view = ({ coarse = false, calm = false, width = 390, height = 844, store = new Map() } = {}) => ({
  matchMedia: (q) => ({ matches: q.includes('coarse') ? coarse : calm }), screen: { width, height },
  localStorage: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, v) },
});
test('the device, by its pointer and its screen', () => {
  assert.equal(deviceKind(view()), 'pc');
  assert.equal(deviceKind(view({ coarse: true })), 'phone');
  assert.equal(deviceKind(view({ coarse: true, width: 1180, height: 820 })), 'tablet');
  assert.equal(deviceKind({}), 'pc');
});
test('a start hears the clock, and what the page adds', () => {
  const { page } = startHostData('game', { can: { feedback: true } }, view({ calm: true }));
  assert.ok(Math.abs(page.now - Date.now()) < 1000); assert.equal(page.zone, -new Date().getTimezoneOffset());
  assert.equal(page.calm, true); assert.deepEqual(page.can, { feedback: true }); assert.equal(page.newly, undefined);
});
test('newly: only when the page spoke another language at the last visit', () => {
  const store = new Map(), at = (lang) => startHostData('game', { lang }, view({ store })).page.newly;
  assert.deepEqual([at('ja'), at('ja'), at('en'), at('en')], [false, false, true, false]);
  const { page } = startHostData('game', { lang: 'ja' }, { get localStorage() { throw new Error('refused'); } });
  assert.equal(page.lang, 'ja'); assert.equal(page.newly, undefined);
});
