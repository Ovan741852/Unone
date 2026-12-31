# 0063: Garbage is collected between ticks

Status: implemented in the native player and the Web player's Worker.

## The gap

Luau collects as it allocates: every byte made pays for two units of the collector's work, on the spot. So the tick that
makes most does most of the collecting, which is the tick with the least room. We had made each object given back dearer
(vendor/luau0-src/UNONE.md, "The price of sweeping"), so that the work spread over more ticks. That trades one for the
other: at price 32 one game had a quarter of the late ticks and a heap 13 % larger, because the garbage stays longer.

The work is the same whenever it is done: marking what lives and passing over the rest, once for every doubling of the
heap. When it is done is free. The rules' thread has a tick of 1 to 4 ms every 16.7 ms and sleeps for the rest.

## Decision

After it gave the answer of a tick, the thread that owns the VM collects until something is asked of it or nothing is left
to collect. `ScriptHeap::collect_a_little` does one part of some ten microseconds and says whether there was one; the
host asks again. What is asked meanwhile waits for that part.

- **When it begins.** Not before the collector itself would: when the heap has doubled since the last collection, or would
  within a tick like the latest ones. A game that makes little garbage has the thread asleep as before.
- **What if there is no time.** Then the ticks pay as they did. Luau counts the parts done between ticks as paid ahead, so
  nothing is done twice, and a slow phone is where it was. The price of sweeping stays for this case.
- **In the Worker** a part is sixteen of those, and each has a task of its own (`MessageChannel`), so a command that comes
  meanwhile is next. The runtime on the main thread (no Worker) does not collect between ticks: drawing is waiting there.

One step cannot be divided: the end of marking, which goes over the stacks and the weak tables again (up to 2 ms at 100 MB
on an M4). It was inside a tick before.

## Measured

Two games, 50,000 ticks each on an M4, three times, with 2 ms between ticks to use. Before is price 32.

| | A before | A now | B before | B now |
|---|---|---|---|---|
| script heap, mean / most (MB) | 156 / 222 | 108 / 146 | 33 / 46 | 24 / 35 |
| ticks over 3 ms | 86 to 123 | 36 to 55 | 306 to 338 | 115 to 120 |
| collecting inside a tick, mean (ms) | 0.024 | 0.000 | 0.086 | 0.000 |
| collecting altogether, per tick (ms) | 0.024 | 0.024 | 0.086 | 0.095 |

With only 0.3 ms between ticks A keeps 114 / 162 MB and B 30 / 46 MB.

## Not done

- **A lower goal** (a collection at 1.5 times instead of twice what lives). A would keep 79 / 98 MB for 1 % more work, B
  19 / 26 MB for 4.5 % more: battery for megabytes a game of 1 GB does not miss.
- **A collector on a thread of its own.** Every write of a script would need a barrier, and there is time to spare already.
- **Making garbage collection a game's business.** No script can see when it happens (docs/luau-determinism.md).
