# Timed effects: drawn by the engine from their age

Also searched as: effect follows its age, battle effect, skill effect, vfx, ring effect, slash effect, trail, lightning, projectile trail, aura, shockwave, mesh rebuilt every tick, geometry3d every frame, effect animation, 特效, 技能特效, 刀光, 拖尾, 閃電, 光環, 衝擊波, 特效每幀重建.

`api.fx` draws effects whose picture is a function of their age and of a few
numbers given at birth: a ring that grows, a slash that sweeps and fades, a
dart's trail, lightning between two fighters, a rock thrown on an arc. The game
declares each effect once, as an fx kind in the scene, and emits a piece with
one call. From then on the GPU places every vertex from the piece's age. Luau
writes again only when something new happens: the piece is told to end, its
head moves, or a parameter changes.

The same effect built with `api.geometry3d.set` every tick costs Luau the
vertices, the host a copy and an upload, and the collector their garbage, on
every frame of its life. `game perf` names such meshes:
`PERF_MESH_REWRITTEN_EVERY_FRAME` (docs/profiling.md).

| The effect is | Use |
| --- | --- |
| A shape whose look follows its age, perhaps with a head gameplay moves | `api.fx` |
| A spray or cloud of many small sprites: sparks, dust, smoke | `api.particle` ([native particles](native-particles.md)) |
| One thing whose numbers move and are read or belong to an entity: a card, a door, a counter, a transition | `api.tween` ([tweens](tween.md)) |
| Geometry rebuilt from gameplay state every tick (a mesh that deforms to terrain) | `api.geometry3d` |

## A first effect

Add a kind to `scene.json`:

```json
{
  "fx_kinds": {
    "shockwave": {
      "clock": "engine",
      "max_alive": 32,
      "life": 0.6,
      "fade": {"in": 0.04, "out": 0.25},
      "params": {"reach": 3},
      "parts": {
        "ring": {
          "shape": {"kind": "ring", "segments": 48},
          "radius": {"keys": [[0, 0.2], [0.45, "$reach", "ease_out"]]},
          "width": {"keys": [[0, 0.4], [0.6, 0.05]]},
          "color": [0.6, 0.9, 1.6],
          "material": {"blend": "additive"}
        }
      }
    }
  }
}
```

and emit it where the blow lands:

```luau
api.fx.emit("shockwave", {at = target.position, params = {reach = 4}})
```

That is the whole effect. It grows for 0.45 s, fades out over its last 0.25 s
and frees itself at 0.6 s. Nothing runs in Luau while it plays.

## Units and axes

- **Time** is seconds of the piece's age: every key, `life`, `fade`, `arrive`,
  `length` and `loop`. Nothing is a share of life.
- **Angles** are radians, anticlockwise about the up axis, 0 along the piece's
  facing.
- **Up** is set in `project.unone.json`: `"fx": {"up": "y"}` (default) or
  `"z"`, with `"max_pieces"` (default 8192). A `ground` plane is
  perpendicular to up, and gravity points down along it.
- **Points relative to a piece** never name axes: `{"forward": f, "left": l,
  "up": u}` or `{"angle": a, "distance": d, "up": u}`. A turned piece turns
  them with it, whichever axis is up.
- **A point in world space** is a Vec3 parameter: `"$target"`.
- **Colour** is linear RGB. Above 1 glows brighter under additive blending.
  The drawn colour is texture × `color` × `alpha` × the piece's fade.
- **Names** of kinds, parts, parameters and clocks start with a letter and
  hold letters, digits, `_` or `-`.

## Kinds, parts and shapes

A kind is one effect: parts drawn together that share one id, one clock and
one life. A scene may declare 256 kinds of up to 8 parts each.

| Level | Fields |
| --- | --- |
| Kind | `clock`, `max_alive`, `life`, `fade` (all required); `params`, `then`, `parts` |
| Part | `shape`, `count`, `space`, `offset`, `path`, `align`, `branch`, `texture`, `material`, and channels |
| `shape` | `kind`, then what is fixed for that shape: `plane`, `anchor`, `segments`, `sweep_from`, `ripple_count`, `stations`, `source`, `to`, `bend_every`, `jag`, `segment_length`, `min_segments`, `uv`, `sheet`; or `of` for a layer |

- `clock` is `"engine"` (simulation time) or a clock of the game's, such as
  `"battle"` (see Clocks).
- `max_alive` is how many pieces of the kind live at once, at most 4096.
- `life` is seconds, `"$param"`, or `"held"` (until `api.fx.finish`).
- `params` declares what `"$name"` reads, with its default: a number, or a
  vector `[x, y, z]`. A kind holds at most 32 floats of parameters.
- `count` (default 1, at most 256) draws that many instances of the part; each
  draws its own `random` values.
- `offset` places the part away from the piece's point: a relative point.
- `space` is `"piece"` (default: the part follows the piece when `update`
  moves or turns it) or `"world"` (it stays where the piece was born, like
  thrown shards or a crack left behind).
- `align: "path"` turns a quad with its point's direction of motion.

| `shape.kind` | Draws | Shape fields | Channels it reads |
| --- | --- | --- | --- |
| `quad` | A rectangle | `plane` (`ground`, `upright`, `camera`), `anchor` (`center`, `bottom`), `sheet` | `size`, or `width` and `height`; `spin`, `tilt`, `roll` |
| `ring` | A band around the point | `segments` (default 32, at most 128), `plane` (default `ground`), `sweep_from` (`start`, `middle`), `ripple_count`, `uv`, `sheet` | `radius`, `width`, `start`, `sweep`, `ripple` |
| `disc` | A filled circle or fan | `segments`, `plane`, `sweep_from`, `sheet` | `radius`, `start`, `sweep` |
| `ribbon` | A strip of `stations` points (at most 64), facing the camera or lying on the ground | `source` (`trail`, `span`), `plane` (`camera` default, `ground`), `to`, `bend_every` (default 0.05; 0 draws once), `jag`, `segment_length`, `min_segments` (the last five: span), `uv`, `sheet` | `width`; `length` (trail); `bend`, `reveal`, `lift` (span; lift with a jag) |
| `layer` | Part `of`'s shape again, with its own look | `of` | its leader's |

Every shape also reads `alpha`, `color`, `uv_scroll` (texture widths) and
`frame` (a cell of the shape's `sheet: {"columns": c, "rows": r}`, counted
from 0 at the top left). A channel the shape does not read is refused, naming
the shapes that read it.

- **Rings and discs.** `sweep` is the whole arc (default a full turn). From
  `"sweep_from": "start"` it opens anticlockwise from `start`, relative to the
  facing; from `"middle"` it opens equally to both sides of the facing.
  `ripple` waves the radius `ripple_count` times around.
- **Trail ribbons** (`"source": "trail"`) draw where the part's point was over
  the last `length` seconds (default 0.2), newest at the head. They follow its
  path and every `update` that moved the piece.
- **Span ribbons** (`"source": "span"`) draw from the part's point to the
  shape's `to`, usually `"$to"`. `bend` scatters the inner stations both ways
  as seen from the camera, drawn again every `bend_every` seconds (0: drawn
  once, as a crack should be), with both ends held still: a wobbling beam. A `jag` makes lightning of it (below).
  `reveal` (0 to 1, default 1) draws only that share of the line from its
  start; the stations past it sit on the front, so a crack grows without its
  kinks sliding.
- **`uv`** is `"stretch"` (default) or `{"tile": <world units>}`, along a
  ribbon or around a ring.
- **`"plane": "ground"`** lays a ribbon's width across its line on the ground
  (a crack, a skid mark) instead of turning it to the camera.
- **No texture** draws a soft glow of the shape: brightest at a quad's or
  disc's centre and along a ring's or ribbon's middle line, falling linearly
  to nothing at its edge.

### Jagged lines: lightning, arcs, cracks

A span ribbon with a `jag` swings its kinks to alternate sides, so the line
jags instead of wobbling:

```text
"jag": {"swing": [0.4, 1], "lift": [0.5, 1], "slide": 0.47, "swell": 0.75, "floor": 0.04}
```

| Field | Default | What it does |
| --- | --- | --- |
| `swing` | `[0.4, 1]` | Each kink swings across the line by the `bend` channel times a share drawn in this range |
| `lift` | `swing` | Each kink rises by the `lift` channel times a share drawn in this range |
| `slide` | 0 | Moves each kink along the line, either way, by up to half this share of a segment |
| `swell` | 1 | The power of `sin(pi * u)` that holds both ends still; below 1 is fuller |
| `floor` | none | A world height on the project's up axis that no kink goes below |

- A line of n segments has n + 1 stations, its two ends and n - 1 kinks.
  Kink 1 swings to the line's left, kink 2 to its right, and so on. Left is
  across the line on the ground: for a level line, the swing is sideways and
  the lift is straight up. The closer a line comes to vertical, the more its
  swing follows the piece's left (turned by its `facing`), with the lift
  across both, so a bolt from the sky jags the same way from any camera.
  All the shares are drawn again every `bend_every` seconds; 0 draws them
  once.
- `bend` and `lift` are world units, like every channel: a jag that should
  scale with the hop takes its amplitude as a parameter. `lift` is read only
  with a jag; on any other ribbon it is refused. A negative `bend` or `lift`
  mirrors the jag.
- `segment_length` gives a line `ceil(length / segment_length)` segments,
  from `min_segments` (default 1) to `stations - 1`, counted from its ends as
  they are now: a short hop has few kinks, a long one many. Without it every
  station is used. The stations a line does not use sit on its end and draw
  nothing.
- The CPU places a jag's stations as the GPU does: `api.fx.sample` reports
  the n + 1 it uses, from start to end, as the part's `stations` (its first
  instance).

**Layers.** `"shape": {"kind": "layer", "of": "core"}` draws part `core`
again: the same shape, path, place and random values, so a wide soft halo
stays on a thin bright core however it jags. The layer starts from its
leader's look and replaces what it gives: `alpha`, `color`, `uv_scroll`,
`frame`, `size`, `width`, `height`, `texture`, `material`; any other field
is refused, since it would move the line. Its random values are its
leader's: a `width` with per-station jitter varies along the halo where it
varies along the core. Any part can be a leader except another layer, and a
layer cannot be a branch's parent.

**Branches.** `"branch": {"of": "core", "at": 0.5}` starts a part at a
station of span ribbon `core`, which must have a jag and no path and must not
itself be a branch: station `round(at * n)` of its n segments, 0 its start
and 1 its end. The part's relative points are measured from there: forward
along the whole parent line (start to end), left the side that kink swings
to (so a fork turns outward), up the parent's lift axis. As n changes with
the parent's length, a fork can land on a kink of the other side and turn
with it. `at` is a channel: `{"spread": [0.2, 1]}` or
`{"random": [0.2, 0.9]}` puts each of `count` forks at its own kink, and
instance i leaves from the parent's instance i (modulo its count). A branch
has its parent's space and takes no `offset`, `path` or `space` of its own.
It is hidden until the parent's `reveal` reaches its kink, then drawn whole;
its channels still follow the piece's age. Any shape can branch: a flare at
the tip is a quad with `"at": 1`. `api.fx.sample` gives a branch's root as
its `point`, and alpha 0 while it is hidden.

## Lifecycle

Every piece is born, lives and dies; nothing pops in or out unless the game
calls `stop`.

- `fade.in` and `fade.out` are seconds (0 is allowed). Every part is
  multiplied by the fade.
- A fixed `life` fades out over its last `fade.out` seconds and ends at
  `life`.
- A `"held"` piece lives until `api.fx.finish(id)`: its keys hold their last
  value, or repeat with `"loop"`.
- `finish` at age `a` fades from `a` to `a + fade.out` (or to `life`, if
  sooner). Trails stop recording then.
- `"then": "kind"` emits that kind where a fixed life ended by itself (not
  after `finish` or `stop`), with the same point, facing and seed. It keeps
  the parameters both kinds declare with the same width.

## Channels

A channel is a number (or a colour) over age. Its value is one of:

- **A value:** `0.18`, `"$radius"`, `[r, g, b]`, or `{"random": [min, max]}`,
  fixed for the piece and different for each `count` instance;
  `{"spread": [a, b]}` gives instance i of n `a + (b - a) * i / n`: b itself
  is never reached, so four forks at `{"spread": [0, 6.2832]}` point four
  ways without two on the same angle.
- **Keys:** `{"keys": [[age, value, ease?], ...]}`, at most 16. The ease
  shapes the segment that ends at that key. Before the first key the first
  value holds; after the last, the last.
- **A rate:** `{"speed": v}`, growing by `v` each second (spin, orbit angle).
- **A value with modifiers:** `{"value": v, ...}`.

Any form may add:

- `"loop": <seconds>` repeats its keys;
- `"wave": {"amount": a, "period": p, "phase": f}` adds
  `a·sin(2π·age/p + f)`;
- `"jitter": {"amount": a, "every": s}` adds a random offset in ±a, drawn
  again every `s` seconds; with `"per_station": true` it is drawn for each
  station of a ribbon (each segment end of a ring), so a bolt's width varies
  along it;
- `"over_length": [[0, 1], [1, 0]]` (ribbons only) multiplies the channel
  from head (0) to tail (1); a span's head is its start, its tail its `to`.

Eases, for `t` in 0..1, so gameplay can compute the same number:

| Ease | Value |
| --- | --- |
| `linear` | `t` |
| `smooth` | `t²(3 − 2t)` |
| `ease_in` | `t³` |
| `ease_out` | `1 − (1 − t)³` |
| `ease_back` | `1 + 2.70158(t − 1)³ + 1.70158(t − 1)²` |
| `arch` | `sin(πt)`: 0 → 1 → 0 |
| `step` | 0 until `t` reaches 1 |

Defaults: `alpha`, `color`, `size`/`width`/`height`, `radius` and `reveal`
are 1; `sweep` is a full turn; others are 0.

## Paths

A part's point starts at the piece's point plus `offset` and moves along its
`path`. Every path input takes any channel form.

| `path.kind` | Inputs | Moves |
| --- | --- | --- |
| `still` | | Default: stays. |
| `line` | `to`, `arrive` (default 1), `ease` | Reaches `to` at `arrive` seconds, then stays. |
| `throw` | `to`, `arrive`, `height` (default 1) | A parabola that lands exactly on `to` at `arrive`. |
| `bezier` | `c1`, `c2`, `to`, `arrive`, `ease` | A cubic curve. |
| `circle` | `radius`, `angle`, `center` (default the start) | An arc (keys on `angle`), an orbit (`speed`) or a spiral (both). |
| `fall` | `velocity`, `gravity` (default 9.8), `drag` | Free ballistic motion. |

## Clocks

Each kind names a clock. Every name exists from the start at time 0 and rate
1, moving with simulation time; at most 16 clocks.

- `api.fx.clock("battle", {rate = 0})` pauses every piece on it; `0.3` is
  slow motion (rate 0 to 100). Call it when the speed changes, not every
  tick. Native particles are not affected.
- `api.fx.clock("battle", {time = t})` sets it now. Live pieces show their age
  at that time; a piece younger than 0 is hidden.
- **A clock that follows a timer the game already keeps** (a presentation
  clock that pauses, slows and replays with the fight) is set from it every
  drawn frame: `api.fx.clock("spell", {rate = 0, time = myClock})`. Rate 0
  keeps the engine from moving it between frames; setting a clock costs
  nothing. Pieces emitted afterwards are born at that time.
- `api.fx.time("battle")` reads it. Gameplay that must land with the picture
  (the damage of a thrown rock) times itself on this clock, so slow motion
  and pauses cannot make them drift.

## Luau API

```luau
local id = api.fx.emit(kind, {at = vec3, facing = radians?, params = {...}?, seed = n?})
api.fx.emitMany(kind, {piece, ...})          -- up to 4096 pieces at different points; no ids
api.fx.update(id, {at = vec3?, facing = n?, params = {...}?}) -- false once ended
api.fx.finish(id)                            -- death fade now; false once ended
api.fx.stop(id)                              -- gone now, no fade
api.fx.clock(name, {rate = n?, time = n?})
api.fx.time(name)
api.fx.sample(id, age?)   -- {age, ended_at, fade, parts = {[part] = {point, alpha, width, ..., stations?}}}, or nil
api.fx.stats()            -- {alive, max, dropped, by_kind = {[kind] = {alive, dropped}}}
```

- Parameters are numbers or `{x, y, z}`. An unknown kind, clock or parameter
  is an error that lists what the scene declares.
- An id never reaches a newer piece: once its piece ended, every call with it
  returns false.
- `sample` is computed on the CPU by the code the GPU runs, so a test can
  check where a part is at any age. Gameplay rarely needs it: it chose the
  timing.

## Limits

- When a kind is full (`max_alive`), or the world (`fx.max_pieces`), the next
  emit still succeeds: the oldest piece of the kind (or of the world) stops.
  `stats().dropped` counts these, and the trace logs one `fx_dropped` event
  per kind. A crowded fight never errors on effects.
- One burst of many sparks from one point is one piece with `"count"`, or a
  native particle effect. `emitMany` is for pieces at different points.

## Custom looks

`material` takes `blend` (`transparent` by default, `additive`, `cutout`,
`opaque`), `alpha_cutoff`, `double_sided` (default true), `filter`, `address`,
`order` (draw order among transparent parts) and `depth_bias`.

`material.shader` names a scene shader material with a fragment stage only:

```glsl
vec4 unoneShade(vec2 uv, vec4 color) {
    // color: texture × the part's colour and alpha, already faded.
    float pulse = 0.5 + 0.5 * sin(fx_age * speed + fx_u * 12.566);
    return vec4(color.rgb * pulse, color.a);
}
```

It also reads `fx_age` and `fx_end` (seconds; −1 while held), `fx_u` (0..1
along a ribbon or around a ring), `fx_seed`, `fx_index` (the `count`
instance), `fxParam(i)` (the piece's i-th parameter float: parameters in the
order of their names, a vector taking three) and its own uniforms. `material.uniforms` on the part sets them for
that part, so one material serves many kinds. Materials with their own vertex
stage, attributes, varyings or samplers are refused: parts place their own
vertices.

## Worked examples

Each example's JSON is checked by the engine's tests, which compile it and play
every kind it declares.

### A growing ring with thrown shards

```json
{
  "fx_kinds": {
    "frost_burst": {
      "clock": "battle", "max_alive": 64, "life": 0.6, "fade": {"in": 0.04, "out": 0.2},
      "params": {"radius": 2.4},
      "parts": {
        "ring": {
          "shape": {"kind": "ring", "segments": 40},
          "radius": {"keys": [[0, 0.2], [0.15, "$radius", "ease_out"]]},
          "width": 0.18, "color": [0.6, 0.85, 1.4], "material": {"blend": "additive", "order": 12}
        },
        "shards": {
          "count": 8, "space": "world",
          "shape": {"kind": "quad", "plane": "camera"},
          "path": {"kind": "throw", "to": {"angle": {"random": [0, 6.283]}, "distance": "$radius"}, "arrive": 0.5, "height": 0.8},
          "size": {"random": [0.15, 0.3]}, "spin": {"speed": {"random": [-6, 6]}},
          "material": {"order": 13}
        }
      }
    }
  }
}
```

```luau
api.fx.emit("frost_burst", {at = hit.position})
```

### A homing dart and its trail

The game moves the dart; the trail records where it went, with no other call.

```json
{
  "fx_kinds": {
    "dart": {
      "clock": "battle", "max_alive": 128, "life": "held", "fade": {"in": 0.03, "out": 0.15},
      "parts": {
        "head": {"shape": {"kind": "quad", "plane": "camera"}, "size": 0.35, "color": [2, 1.6, 0.6], "material": {"blend": "additive"}},
        "trail": {
          "shape": {"kind": "ribbon", "source": "trail", "stations": 16},
          "length": 0.25, "width": {"value": 0.2, "over_length": [[0, 1], [1, 0]]},
          "color": [1.6, 0.9, 0.3], "material": {"blend": "additive"}
        }
      }
    }
  }
}
```

```luau
dart.fx = api.fx.emit("dart", {at = dart.position})
-- each tick, after moving the dart:
api.fx.update(dart.fx, {at = dart.position})
-- on hit: the head and trail fade out together
api.fx.finish(dart.fx)
```

### Lightning between moving fighters

```json
{
  "fx_kinds": {
    "chain_lightning": {
      "clock": "battle", "max_alive": 16, "life": "held", "fade": {"in": 0.05, "out": 0.1},
      "params": {"to": [0, 0, 0]},
      "parts": {
        "bolt": {
          "shape": {"kind": "ribbon", "source": "span", "stations": 16, "to": "$to", "bend_every": 0.06},
          "width": 0.12, "bend": 0.35, "color": [1.5, 1.8, 3], "material": {"blend": "additive"}
        },
        "glow": {
          "shape": {"kind": "ribbon", "source": "span", "stations": 2, "to": "$to"},
          "width": 0.6, "alpha": 0.35, "color": [0.6, 0.8, 2], "material": {"blend": "additive"}
        }
      }
    }
  }
}
```

```luau
local bolt = api.fx.emit("chain_lightning", {at = caster.hand, params = {to = foe.chest}})
-- each tick while channelling:
api.fx.update(bolt, {at = caster.hand, params = {to = foe.chest}})
```

### Chain lightning: a jagged core, its halo and forks

A hop from the caster to a foe, drawn again 29 times a second: four segments
for a short hop, up to seventeen for a long one, the tip thinner, forks turning
out of its kinks and a flare where it lands.

```json
{
  "fx_kinds": {
    "chain_hop": {
      "clock": "battle", "max_alive": 96, "life": 0.22, "fade": {"in": 0, "out": 0.16},
      "params": {"to": [3, 0, 0.6], "amp": 0.35},
      "parts": {
        "core": {
          "shape": {"kind": "ribbon", "source": "span", "to": "$to", "stations": 18, "segment_length": 0.32,
            "min_segments": 4, "bend_every": 0.0345, "jag": {"swing": [0.38, 1], "lift": [0.48, 1], "slide": 0.47, "swell": 0.73, "floor": 0.04}},
          "bend": "$amp", "lift": 0.21,
          "width": {"value": 0.2, "jitter": {"amount": 0.04, "every": 0.0345, "per_station": true}, "over_length": [[0, 1], [0.85, 1], [1, 0.36]]},
          "color": [1.3, 1.7, 3.2], "material": {"blend": "additive", "order": 17}
        },
        "halo": {"shape": {"kind": "layer", "of": "core"}, "width": {"value": 0.5, "jitter": {"amount": 0.1, "every": 0.0345, "per_station": true}},
          "alpha": 0.5, "color": [0.5, 0.8, 2.2], "material": {"blend": "additive", "order": 13}},
        "forks": {
          "count": 3, "branch": {"of": "core", "at": {"spread": [0.25, 0.85]}},
          "shape": {"kind": "ribbon", "source": "span", "stations": 5, "bend_every": 0.0345, "jag": {},
            "to": {"angle": {"random": [0.5, 1.1]}, "distance": 0.45, "up": -0.2}},
          "bend": 0.1, "lift": 0.08, "width": {"value": 0.05, "over_length": [[0, 1], [1, 0.3]]},
          "color": [1.3, 1.7, 3.2], "material": {"blend": "additive", "order": 17}
        },
        "flare": {"branch": {"of": "core", "at": 1}, "shape": {"kind": "quad", "plane": "camera"},
          "size": {"keys": [[0, 0.5], [0.1, 0.8, "ease_out"]]}, "color": [1.3, 1.7, 3.2], "material": {"blend": "additive", "order": 12}}
      }
    }
  }
}
```

```luau
api.fx.emit("chain_hop", {at = caster.hand, params = {to = foe.chest, amp = math.clamp(distance * 0.115, 0.16, 0.57)}})
```

### A slash arc

A 120° arc centred on the facing, sweeping open, then thinning.

```json
{
  "fx_kinds": {
    "slash": {
      "clock": "battle", "max_alive": 32, "life": 0.35, "fade": {"in": 0, "out": 0.15},
      "parts": {
        "arc": {
          "shape": {"kind": "ring", "segments": 32, "sweep_from": "middle"},
          "radius": 1.6, "sweep": {"keys": [[0, 0.2], [0.12, 2.094, "ease_out"]]},
          "width": {"keys": [[0, 0.5], [0.35, 0.05]]},
          "color": [2.2, 1.9, 1.4], "material": {"blend": "additive"}
        }
      }
    }
  }
}
```

```luau
api.fx.emit("slash", {at = fighter.position, facing = fighter.facing})
```

### Pausing and slow motion

```luau
api.fx.clock("battle", {rate = 0})     -- the game pauses: battle effects freeze
api.fx.clock("battle", {rate = 0.3})   -- a finishing blow in slow motion
api.fx.clock("battle", {rate = 1})
```

Kinds on `"engine"` keep moving, so a pause menu's own effects still play.

### A thrown rock that lands on time

The rock lands on `target` at `flight` seconds of the battle clock and shows
its own impact. The damage stays the game's, timed on the same clock.

```json
{
  "fx_kinds": {
    "rock": {
      "clock": "battle", "max_alive": 32, "life": "$flight", "fade": {"in": 0.05, "out": 0.02},
      "params": {"target": [0, 0, 0], "flight": 0.8}, "then": "rock_impact",
      "parts": {
        "stone": {
          "shape": {"kind": "quad", "plane": "camera"}, "size": 0.5, "texture": "texture://rock",
          "path": {"kind": "throw", "to": "$target", "arrive": "$flight", "height": 2.5},
          "spin": {"speed": 8}, "material": {"blend": "cutout"}
        }
      }
    },
    "rock_impact": {
      "clock": "battle", "max_alive": 32, "life": 0.5, "fade": {"in": 0, "out": 0.3},
      "params": {"target": [0, 0, 0]},
      "parts": {
        "dust": {
          "shape": {"kind": "disc", "segments": 24},
          "path": {"kind": "line", "to": "$target", "arrive": 0},
          "radius": {"keys": [[0, 0.3], [0.4, 1.4, "ease_out"]]}, "alpha": 0.6, "color": [0.7, 0.6, 0.5]
        }
      }
    }
  }
}
```

```luau
local flight = 0.8
api.fx.emit("rock", {at = thrower.hand, params = {target = foe.position, flight = flight}})
pending[#pending + 1] = {at = api.fx.time("battle") + flight, foe = foe}
-- each tick: deal the damage of every entry whose `at` the battle clock has reached
```

A follow-on piece is born at the point the first piece was emitted at (the
thrower's hand), with its parameters. The dust reaches `target` by its path:
a `line` that arrives at age 0 is already there.

### A volley: one mark on each of thirty foes

```json
{
  "fx_kinds": {
    "mark": {
      "clock": "battle", "max_alive": 256, "life": 1.2, "fade": {"in": 0.1, "out": 0.4},
      "parts": {
        "sigil": {
          "shape": {"kind": "quad", "plane": "ground"}, "offset": {"up": 0.03},
          "size": {"keys": [[0, 0.4], [0.2, 1.1, "ease_back"]]}, "spin": {"speed": 1.5},
          "color": [1.8, 0.4, 0.3], "material": {"blend": "additive"}
        }
      }
    }
  }
}
```

```luau
local pieces = {}
for i, foe in foes do pieces[i] = {at = foe.position} end
api.fx.emitMany("mark", pieces)
```

### A held aura

```json
{
  "fx_kinds": {
    "aura": {
      "clock": "battle", "max_alive": 64, "life": "held", "fade": {"in": 0.3, "out": 0.5},
      "parts": {
        "halo": {
          "shape": {"kind": "ring", "segments": 48, "ripple_count": 5},
          "radius": {"value": 0.9, "wave": {"amount": 0.05, "period": 1.2}},
          "width": 0.1, "ripple": 0.06, "start": {"speed": 0.8},
          "color": [0.5, 1.4, 0.8], "material": {"blend": "additive"}
        },
        "motes": {
          "count": 6, "shape": {"kind": "quad", "plane": "camera"}, "size": 0.12,
          "path": {"kind": "circle", "radius": 0.7, "angle": {"speed": {"random": [1.5, 3]}}},
          "offset": {"up": {"random": [0.3, 1.6]}},
          "alpha": {"keys": [[0, 0], [0.6, 1], [1.2, 0]], "loop": 1.2},
          "color": [0.7, 1.6, 1], "material": {"blend": "additive"}
        }
      }
    }
  }
}
```

```luau
hero.aura = api.fx.emit("aura", {at = hero.position})
-- when the hero moves:
api.fx.update(hero.aura, {at = hero.position})
-- when the buff ends:
api.fx.finish(hero.aura)
```

## Hosts

- **Web player.** One draw per part, of every live piece of its kind. The
  table and the pieces' rows cross to the GPU only when they change; each
  frame adds the clocks. A part's program holds only its shape and path.
  Where the browser compiles in the background (`KHR_parallel_shader_compile`),
  every part's program is compiled as soon as the scene's kinds reach the
  player, a few at a time, so the first piece of a kind does not wait for its
  shader; `fx_programs_prepared` in the renderer metrics counts them and
  `fx_programs_waiting` those not compiled yet, for a page that would rather
  wait for 0 before play starts. A part drawn before its program is ready
  waits for it in that draw. Direct3D (Windows) takes 0.2 to 1 s for a
  program: the vertex shader reads the channels at one place, as a driver
  that inlines copies every call.
- **Native player.** The same, on threads beside the frames: a part's program
  is built from the moment the scene has its kind, a few at a time, and the
  game's first picture does not wait for them. In a game that is running, a part
  is left out until its program is ready: a flash comes some frames late the
  first time, and the game does not halt. Tool runs wait for it in that frame.
- **Headless runs and tests.** Pieces are evaluated on the CPU only when read
  (`sample`). Observations carry each kind's alive count and a hash of its
  pieces' inputs, so replay and refactor checks cover effects.
- **Native player.** The same vertex stage, translated (`crates/unone-shader`),
  with the 2D camera and with `camera3d`: one draw per part, and every part's
  program is built when the scene's kinds arrive.
