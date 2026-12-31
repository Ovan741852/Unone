import assert from 'node:assert/strict';
import test from 'node:test';
import {collections, parseLog, study} from './frame-log.mjs';

const HEAD = 'frame\tat_ms\tinterval_ms\twork_ms\twaited_ms\trules_ms\ttick_wait_ms\tpictures_ms\tsound_ms\tdraw_ms\tgpu_ms\theap_bytes\tgpu_bytes\tdraws\tbeside\tmark\tphases';
const row = (frame, {work = 3, tick = 1, pictures = 0, draw = 2, gpu = 1, heap = 100, mark = '', phases = ''} = {}) =>
  [frame, frame * 16, 16, work, 0, tick, tick, pictures, 0, draw, gpu, heap << 20, 5 << 20, 9, 1, mark, phases].join('\t');

test('every late frame is listed with what took its time', () => {
  const {rounds, late} = study(parseLog([HEAD,
    row(1, {mark: 'round 1 fight'}), row(2, {work: 20, tick: 18}), row(3, {work: 19, draw: 18, phases: 'ui=2.00 particle_batch=14.10'}),
    row(4, {mark: 'round 2 road', work: 9}), row(5, {gpu: 5}), row(6, {work: 17, pictures: 15})
  ].join('\n')));
  assert.deepEqual(late.map(one => [one.frame, one.round, one.cause]), [[2, 1, 'rules'], [3, 1, 'draw particle_batch'], [6, 2, 'pictures']]);
  assert.deepEqual(rounds.map(one => [one.round, one.frames, one.late]), [[1, 3, 2], [2, 3, 1]]);
});

test('a slower machine is asked for with factors', () => {
  const rows = [HEAD, row(1, {work: 9}), row(2, {gpu: 5})].join('\n');
  assert.equal(study(parseLog(rows)).late.length, 0);
  assert.deepEqual(study(parseLog(rows), {cpu: 2, gpu: 4}).late.map(one => one.cause), ['draw', 'gpu']);
});

test('a frame that waited for other programs is told apart from one that worked', () => {
  const head = HEAD.replace('draw_ms', 'draw_ms\tworked_ms\trules_worked_ms');
  const line = (frame, worked, ticked) => row(frame, {work: 20, tick: 10, draw: 10}).split('\t').toSpliced(10, 0, worked, ticked).join('\t');
  assert.deepEqual(study(parseLog([head, line(1, 6, 4), line(2, 9, 9.5)].join('\n'))).late.map(one => [one.frame, one.cause]), [[1, 'disturbed'], [2, 'rules']]);
});

test('a collection is a fall of the heap from its top, however many frames it takes', () => {
  const heaps = [100, 120, 140, 130, 115, 101, 102, 120, 141, 125, 104, 104];
  const found = collections(heaps.map((heap, at) => ({heap_bytes: heap, at_ms: at})));
  assert.deepEqual(found.map(one => [one.top, one.low]), [[140, 101], [141, 104]]);
});
