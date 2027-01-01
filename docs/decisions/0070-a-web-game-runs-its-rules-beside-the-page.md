# 0070: A Web game runs its rules beside the page

Status: implemented in the Web player (`web/player/launch.mjs`, `web/shared/runtime-backend.mjs`) and the exporter.

## The gap

Since 2026-12-31 a game could ask for its rules to run in a Worker (`runtime_backend: "auto"`). Hardly any did. Of thirteen games on
Funppy three had the line. In the others a frame still took the rules and the drawing one after the other.

The reason for asking was one frame of delay, a sixtieth of a second, which a light game would pay for nothing. Nobody notices it.

## Decision

**There is no choice any more. Every Web game runs its rules in a Worker and draws on the page.**

- `runtime_backend` is gone. A project that still names it is read as before, so that no old project stops to build, and the word has
  no effect.
- The page runs the rules itself only where no Worker opens, or one does not answer within ten seconds. That is a way out and not a
  setting: a game must not stay black because a browser refuses a Worker.
- The number of processors is not asked any more. Two are enough, see below.
- `?backend=main` and `?backend=worker` in the address stay for measuring.

## Checked

A race of 暴力激鬥賽車場 with the processor four times slower: 23 pictures a second before, 56 after, together with other repairs of that
game. The same race held to two processors, three times slower, twice each and on other processors the second time: what the page does
for a picture falls from 7.7 to 4 ms, and the pictures a second stay the same. A browser without Workers still plays (`open-worker.test.mjs`).
