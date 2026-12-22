# Tweens: numbers that move by themselves

Also searched as: tween, tweening, animate a value, easing, ease in out, timeline, animation sequence, keyframes, transition, screen transition, pop in, slide in, fade in, count up, stagger, yoyo, spring, bounce, delay, timer, 補間, 緩動, 時間軸, 轉場, 彈出, 淡入淡出, 數字跳動, 動畫.

`api.tween` moves numbers from key to key over time. The game says once where
each number goes and when; the engine moves them every fixed frame, writes the
ones that belong to entities and shader uniforms, and keeps the rest for the
game to read. It replaces counting frames and writing curves by hand in Luau,
and everything it moves can be listed, counted and measured.

| What moves | Use |
| --- | --- |
| A panel, a card, a door, a counter, a screen transition: one thing whose numbers the game or an entity uses | `api.tween` |
| Sparks, shots, rings, trails: many short-lived pictures nothing reads | `api.fx` ([timed effects](timed-fx.md)) |
| A flip-book | sprite sheets and sprite animations |
| What physics moves | the physics API |

## One move

```luau
api.tween.to("card", {x = slot.x, y = slot.y, scale = 1}, 0.25, {ease = "ease_back"})
```

The entity goes from wherever it is to the new numbers. A second `to` for the
same numbers takes over from the first, from wherever that one had got to.

## A timeline

A sequence, steps that overlap, a delay: all are keys on one timeline.

```luau
api.tween.play("reward", {
    entities = {
        chest = {
            y = {{0, 12}, {0.5, 0, "bounce"}},
            scale = {{0.9, 1}, {1.0, 1.2, "ease_out"}, {1.3, 1, "spring"}},
        },
    },
    uniforms = {sunburst = {strength = {{1.0, 0}, {1.4, 1, "ease_out"}}}},
    values = {
        shade = {{0, 0}, {0.2, 0.7}},
        coins = {{1.2, 0}, {2.0, prize, "ease_out"}},
    },
    marks = {land = 0.18, open = 1.0},
})
```

A track is a list of keys `{seconds, value, ease}`. The ease is the curve that
arrives at that key; without one it is linear. Two keys at the same second are
a jump. Before its first key a value holds that key's number, while an entity or
uniform goes there from where it is. After its last key everything stays.

Playing a name again starts it over, so a name is a thing on the screen
(`"reward"`), not an event (`"reward 17"`).

Reading and reacting, in `Game.update`:

```luau
local v = api.tween.values("reward")
if v then
    drawShade(v.shade)
    drawCount(math.floor(v.coins + 0.5))
end
if api.tween.passed("reward", "land") then api.audio.play("thud") end
if api.input.wasPressed("confirm") then api.tween.finish("reward") end
```

- `value(name, value, fallback)` reads one number. The fallback is for a tween
  that is not kept: never played, stopped, or forgotten.
- `values(name)` reads all of them in one call.
- `passed(name, mark)` is true in exactly one update each time the mark is reached.
- `isPlaying(name)`, `time(name)`.
- `finish(name)` jumps to the end, `stop(name)` forgets the tween and leaves
  what it moved where it is, `seek(name, seconds)` goes on from there.

What a tween decides is what is drawn. Keep rules (when a shot hits, who wins)
in game state: a player who skips an animation jumps over its marks.

## Options

| Field | Meaning |
| --- | --- |
| `loop` | `"repeat"` starts over at the end; `"mirror"` goes back the way it came |
| `delay` | Seconds before second 0. What it drives already stands at second 0 |
| `clock` | The clock it runs on, `"engine"` by default |
| `hold` | `false` forgets the values when it ends. By default they stay readable until `stop` or the next play of the name |

## Eases

`linear`, `smooth` (slow, fast, slow), `ease_in`, `ease_out`, `ease_in_out`
(cubic), `ease_back` (past the end and back to it), `anticipate` (back first,
then off), `spring` (swings round the end), `bounce`, `arch` (there and back:
it ends where it began), `step` (jumps on arrival). The names `api.fx` keys
also take draw the same curve in both.

## Clocks

```luau
api.tween.clock("battle", {rate = 0.15}) -- slow motion
api.tween.clock("battle", {rate = 0})    -- paused
```

Naming a new clock makes it. A clock the scene's `fx_kinds` name is one clock
for both: effects and tweens on it slow down together. `"engine"` is simulation
time and cannot be changed.

## What an entity has

2D: `x`, `y`, `rotation`, `scale` (both axes), `scale_x`, `scale_y`, `opacity`
(needs a sprite). With a Transform3D: `x`, `y`, `z`, `rotation_x`, `rotation_y`,
`rotation_z`, `scale` (every axis), `scale_x`, `scale_y`, `scale_z`. Opacity is
kept within 0 to 1, and a scale of 0 draws nothing. Numbers a rigid body moves
are refused (`TWEEN_PHYSICS`).

UI nodes have no numbers of their own to tween. Read a value and set it in the
node, or let a subtree follow an entity (`follow`) and tween the entity: then
the screen is not published again while it moves.

## Frames

Tweens move at the beginning of every fixed frame, before `Game.update`. What
update reads is what this frame shows. One played inside an update stands at its
second 0 for that frame, and its marks begin to pass in the next. Everything is
deterministic: replays and checkpoints include tweens, and observations carry
how many play and a hash of where they are.

## Finding out what is going on

- A mistake fails at the call and names the tween, the track, the key and what
  there is: `TWEEN_INVALID: values.glow key 2: "easy" is not an ease; use linear, smooth, ...`.
- `api.tween.list()` gives every tween with its clock, time, length and the
  numbers it drives, such as `card.x`: the answer to "what is moving this?".
- `api.tween.stats()` counts those playing, held and started, the numbers a
  newer tween took over (`taken`), and those whose entity went away (`lost`).
  The first of each kind of trouble is also a `tween_warning` in the trace.
- `game perf` shows the time tweens take as the span `engine.tween` and how many
  a frame has.
- At most 1024 are kept. When that is full, the oldest that has ended is
  forgotten; only 1024 that all still play make `play` fail (`TWEEN_FULL`).
