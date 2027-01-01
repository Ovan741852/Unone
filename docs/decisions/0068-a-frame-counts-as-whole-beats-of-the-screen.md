# 0068: A frame counts as whole beats of the screen

Status: implemented in the native player (`pace.rs`) and the Web player (`web/shared/fixed-step-scheduler.mjs`).

## The gap

A player reported a stutter in a game's menus. The phone's log said 60 frames a second and no frame late.

The game ticks 60 times a second of the time that passed between frames, and that time was taken where a frame begins. A frame
that had to wait for the screen begins a millisecond or two early or late. On a screen of 60 pictures a second the sum then lies
close to the edge between one tick and the next, and goes to and fro over it: a picture shows no tick and the next one two. In a
simulation with the jitter of that phone 1.5 to 31 of 100 frames were uneven, in the worst five seconds 45. Whatever moves
evenly in the game, such as a wheel's light, stands and jumps.

Browsers have it too. Safari rounds the time of a frame to a millisecond, which is enough.

## Decision

**The screen's beat is learned, and a frame counts as the whole beats it is nearest to.**

- The beat is the middle one of the last 31 frames' lengths, when that is within 6 % of a whole number of ticks or a whole part
  of one: 120, 60, 30 and 20 Hz.
- A frame within 0.3 of a beat of a whole number of them counts as that number. What is over is carried on, a tenth less each
  time, so that the count neither drifts from the time nor stays at an edge.
- Any other frame, and every frame of a screen that does not fit (90, 144, 75, 50 or 165 Hz), counts as the time it took.

A frame that stays on the screen twice as long is two ticks, as before.

## Checked

Simulated screens of 60, 59.94 and 60.1 Hz with frames up to 3 ms late: each of 4,000 frames is one tick. 120 Hz takes turns, 30
Hz takes two. The screens that do not fit keep their time within 10 ticks in 6,000. The old scheduler fails the same tests. Not
known from a phone yet: there the App's log tells it by `stood` and `jumped`.
