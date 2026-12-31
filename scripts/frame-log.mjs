#!/usr/bin/env node
/**
 * Reads what the native player wrote with --frame-log: how each round's memory stands beside the round before, how often the
 * scripts' garbage was collected, and every single frame that came too late, with what took its time.
 *   node scripts/frame-log.mjs run.tsv [--budget 16.7] [--cpu 1] [--gpu 1] [--list 40] [--json out.json]
 * "disturbed" are frames that waited while the processor did something else: other programs, or a call that sleeps.
 * --cpu 2 --gpu 4 asks what a machine would show whose processor is two times and whose GPU four times slower.
 * A round is a number the game told in its observation "frame_mark" ("round 3 …"); without one the run is one round.
 * docs/profiling.md, "Every frame of a long run".
 */
import {readFileSync, writeFileSync} from 'node:fs';
import {pathToFileURL} from 'node:url';

/** Heap has to fall by this share from its top before that counts as a collection. */
const COLLECTED = .08;

export function parseLog(text) {
  const [head, ...lines] = text.trimEnd().split('\n').map(line => line.split('\t'));
  let mark = '';
  return lines.map(cells => {
    const row = Object.fromEntries(head.map((name, at) => [name, name === 'mark' || name === 'phases' ? cells[at] ?? '' : cells[at] === '' ? null : Number(cells[at])]));
    row.mark = mark = row.mark || mark;
    return row;
  });
}

/** The tops and the bottoms of the heap: each fall from a top is one collection of garbage. */
export function collections(rows) {
  const found = [];
  let top = rows[0]?.heap_bytes ?? 0, low = top, falling = false;
  for (const {heap_bytes: heap, at_ms: at} of rows) {
    if (falling) {
      if (heap < low) low = heap;
      else if (heap > low * (1 + COLLECTED / 2)) {
        found.at(-1).low = low;
        [falling, top] = [false, heap];
      }
    } else if (heap > top) top = heap;
    else if (heap < top * (1 - COLLECTED)) {
      found.push({at, top, low: heap});
      [falling, low] = [true, heap];
    }
  }
  if (falling) found.at(-1).low = low;
  return found;
}

/**
 * How long the frame would have taken on a machine with nothing else to do: what the processor worked for the drawing thread,
 * and for the tick as far as the drawing waited for it. Where the log does not tell, the time on the clock.
 */
export function undisturbed(row) {
  if (row.worked_ms == null) return row.work_ms;
  return Math.min(row.work_ms, row.worked_ms + Math.min(row.tick_wait_ms, row.rules_worked_ms ?? row.tick_wait_ms));
}

/** What took the most of a late frame: a part of the frame, and the renderer's phase where the drawing did. */
export function cause(row, {budget, cpu, gpu}) {
  if (row.gpu_ms * gpu > Math.max(budget, row.scaled_work)) return 'gpu';
  if (undisturbed(row) * cpu <= budget) return 'disturbed';
  const parts = {rules: row.tick_wait_ms, pictures: row.pictures_ms, sound: row.sound_ms, draw: row.draw_ms - row.waited_ms};
  const [part] = Object.entries(parts).reduce((most, one) => one[1] > most[1] ? one : most);
  if (part !== 'draw') return part;
  const [phase] = row.phases.split(' ').filter(one => one.includes('=') && !one.startsWith('prepare=')).map(one => one.split('=')).reduce((most, one) => Number(one[1]) > Number(most[1] ?? 0) ? one : most, []);
  return phase ? `draw ${phase}` : 'draw';
}

const median = values => [...values].sort((a, b) => a - b)[values.length >> 1] ?? null;
const mb = bytes => bytes === null ? null : Math.round(bytes / 1048576 * 10) / 10;

/** The rounds of a run and its late frames; `cpu` and `gpu` are how much slower the asked machine is. */
export function study(rows, {budget = 1000 / 60, cpu = 1, gpu = 1} = {}) {
  const rounds = new Map(), late = [];
  for (const row of rows) {
    row.scaled_work = row.work_ms * cpu;
    const took = Math.max(row.scaled_work, (row.gpu_ms ?? 0) * gpu);
    const round = Number(/round (\d+)/.exec(row.mark)?.[1] ?? 0);
    if (!rounds.has(round)) rounds.set(round, []);
    rounds.get(round).push(row);
    if (took > budget) late.push({frame: row.frame, at_ms: row.at_ms, round, mark: row.mark, took, work_ms: row.work_ms, gpu_ms: row.gpu_ms, cause: cause(row, {budget, cpu, gpu}), phases: row.phases});
  }
  return {
    frames: rows.length,
    rounds: [...rounds].map(([round, own]) => {
      const gone = collections(own);
      return {
        round, frames: own.length, seconds: (own.at(-1).at_ms - own[0].at_ms) / 1000,
        work_median_ms: median(own.map(row => row.scaled_work)), gpu_median_ms: median(own.filter(row => row.gpu_ms !== null).map(row => row.gpu_ms * gpu)),
        late: late.filter(one => one.round === round).length,
        heap_low_mb: mb(Math.min(...gone.map(one => one.low), own[0].heap_bytes)), heap_top_mb: mb(own.reduce((most, row) => Math.max(most, row.heap_bytes), 0)),
        collections: gone.length, gpu_end_mb: mb(own.at(-1).gpu_bytes), gpu_top_mb: mb(own.reduce((most, row) => Math.max(most, row.gpu_bytes ?? 0), 0))
      };
    }),
    late
  };
}

function print({frames, rounds, late}, list) {
  const fixed = (value, digits = 1) => value === null ? '-' : value.toFixed(digits);
  console.log('round  frames  seconds  work  gpu  late  heap low..top MB  collections  gpu memory end/top MB');
  for (const one of rounds) {
    console.log([String(one.round).padStart(5), String(one.frames).padStart(7), fixed(one.seconds).padStart(8), fixed(one.work_median_ms).padStart(5), fixed(one.gpu_median_ms).padStart(4),
      String(one.late).padStart(5), `${one.heap_low_mb}..${one.heap_top_mb}`.padStart(17), String(one.collections).padStart(12), `${one.gpu_end_mb}/${one.gpu_top_mb}`.padStart(22)].join(' '));
  }
  const why = {};
  for (const one of late) (why[one.cause] ??= []).push(one);
  console.log(`\n${late.length} of ${frames} frames late`);
  for (const [cause, ones] of Object.entries(why).sort((a, b) => b[1].length - a[1].length)) {
    console.log(`  ${String(ones.length).padStart(5)}  ${cause}, worst ${fixed(Math.max(...ones.map(one => one.took)))} ms`);
  }
  for (const one of [...late].sort((a, b) => b.took - a.took).slice(0, list)) {
    console.log(`  frame ${one.frame}  ${fixed(one.took)} ms  ${one.cause}  [${one.mark}]  ${one.phases}`);
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const [file, ...args] = process.argv.slice(2), option = (name, or) => args.includes(`--${name}`) ? args[args.indexOf(`--${name}`) + 1] : or;
  if (!file) throw Error('Usage: node scripts/frame-log.mjs <run.tsv> [--budget ms] [--cpu factor] [--gpu factor] [--list n] [--json file]');
  const found = study(parseLog(readFileSync(file, 'utf8')), {budget: Number(option('budget', 1000 / 60)), cpu: Number(option('cpu', 1)), gpu: Number(option('gpu', 1))});
  if (option('json')) writeFileSync(option('json'), JSON.stringify(found));
  print(found, Number(option('list', 40)));
}
