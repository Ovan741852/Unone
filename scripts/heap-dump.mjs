#!/usr/bin/env node
/**
 * Reads what the native player wrote with --heap-dumps: what the scripts hold, and by which way it is reached. With two
 * dumps it tells what grew from the first to the second: what a game keeps of every round it played.
 *   node scripts/heap-dump.mjs round-2.json [round-3.json] [--depth 4] [--list 40]
 * A thing counts for the first place it is reached from, nearest to the start: docs/profiling.md, "What a round leaves behind".
 */
import {readFileSync} from 'node:fs';
import {pathToFileURL} from 'node:url';

const name = (objects, address) => {
  const one = objects[address];
  if (!one) return '?';
  if (one.type === 'string') return JSON.stringify(one.data ?? '').slice(1, 41).replace(/"$/, '');
  if (one.type === 'function') return `function ${one.name ?? ''}:${one.line ?? ''}`;
  return one.type;
};

/** What an object leads to: [address, how it is called there]. */
function ways(objects, one) {
  const found = [];
  const add = (address, called) => {if (typeof address === 'string' && objects[address]) found.push([address, called]);};
  for (let at = 0; at < (one.pairs?.length ?? 0); at += 2) {
    const [key, value] = [one.pairs[at], one.pairs[at + 1]];
    const called = typeof key === 'string' && objects[key]?.type === 'string' ? name(objects, key) : '[ ]';
    add(value, called);
    add(key, `key ${called}`);
  }
  one.array?.forEach(value => add(value, '[ ]'));
  one.upvalues?.forEach((value, at) => add(value, `upvalue ${at + 1}`));
  one.constants?.forEach(value => add(value, 'constant'));
  one.protos?.forEach(value => add(value, 'inner'));
  one.stack?.forEach((value, at) => add(value, one.stacknames?.[at] || 'stack'));
  for (const link of ['metatable', 'env', 'proto', 'object']) add(one[link], link);
  return found;
}

/** Bytes and number of objects behind each way from the roots, `depth` steps long. */
export function held(dump, depth) {
  const {objects, roots} = dump, seen = new Set(), sums = new Map();
  let level = Object.entries(roots).map(([called, address]) => ({address, path: [called]}));
  while (level.length) {
    const next = [];
    for (const {address, path} of level) {
      const one = objects[address];
      if (!one || seen.has(address)) continue;
      seen.add(address);
      const label = one.type === 'function' || one.type === 'proto' ? `${path.at(-1)}(${name(objects, address)})` : path.at(-1);
      const here = path.length <= depth ? [...path.slice(0, -1), label] : path;
      const key = here.slice(0, depth).join(' > '), sum = sums.get(key) ?? sums.set(key, {bytes: 0, count: 0}).get(key);
      sum.bytes += one.size ?? 0;
      sum.count++;
      for (const [to, called] of ways(objects, one)) if (!seen.has(to)) next.push({address: to, path: here.length < depth ? [...here, called] : here});
    }
    level = next;
  }
  return sums;
}

const mb = bytes => (bytes / 1048576).toFixed(2).padStart(9);

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const args = process.argv.slice(2), option = (key, or) => args.includes(`--${key}`) ? Number(args[args.indexOf(`--${key}`) + 1]) : or;
  const files = args.filter((one, at) => !one.startsWith('--') && !args[at - 1]?.startsWith('--'));
  if (!files.length) throw Error('Usage: node scripts/heap-dump.mjs <dump.json> [<later dump.json>] [--depth n] [--list n]');
  const [first, second] = files.map(file => held(JSON.parse(readFileSync(file, 'utf8')), option('depth', 4)));
  const rows = [...(second ?? first)].map(([path, {bytes, count}]) => {
    const before = second ? first.get(path) ?? {bytes: 0, count: 0} : {bytes: 0, count: 0};
    return {path, bytes: bytes - before.bytes, count: count - before.count, now: bytes};
  }).sort((a, b) => b.bytes - a.bytes);
  console.log(`${mb(rows.reduce((sum, row) => sum + row.bytes, 0))} MB ${second ? 'more' : 'held'}`);
  for (const row of rows.slice(0, option('list', 40))) console.log(`${mb(row.bytes)} MB ${String(row.count).padStart(8)}  ${row.path}`);
}
