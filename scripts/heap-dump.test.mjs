import assert from 'node:assert/strict';
import test from 'node:test';
import {held} from './heap-dump.mjs';

const dump = logs => ({
  roots: {registry: 'r'},
  objects: {
    r: {type: 'table', size: 10, pairs: ['k', 'keep']}, k: {type: 'string', data: 'log', size: 1},
    keep: {type: 'table', size: 20, array: logs.map(([address]) => address), metatable: 'k'},
    ...Object.fromEntries(logs.map(([address, size]) => [address, {type: 'string', data: address, size}]))
  }
});

test('everything counts once, for the first place it is reached from', () => {
  const sums = held(dump([['a', 5], ['b', 7]]), 3);
  assert.equal([...sums.values()].reduce((sum, one) => sum + one.bytes, 0), 10 + 1 + 20 + 12);
  assert.deepEqual(sums.get('registry > log > [ ]'), {bytes: 12, count: 2});
});

test('what is deeper than asked counts for the way it lies behind', () => {
  const sums = held(dump([['a', 5]]), 2);
  assert.deepEqual(sums.get('registry > log'), {bytes: 25, count: 2});
});
