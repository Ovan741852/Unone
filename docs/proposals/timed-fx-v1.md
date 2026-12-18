# Timed effects (`api.fx`): proposed v1 contract

**Status: implemented for the Web player and headless runs; [docs/timed-fx.md](../timed-fx.md) is the contract.** Revised after three blind reads (two by subagents, one by Codex) before it was built. Where v1 differs from this proposal:

- A span ribbon's end is the shape field `to` (usually `"$to"`), not a fixed parameter name.
- Shapes take `sheet: {"columns", "rows"}`, and `frame` picks its cell.
- `mesh` parts are not built yet.
- Names of kinds, parts, parameters and clocks start with a letter.
- A part with no texture draws a soft glow of its shape.
- `over_length` applies to ribbons only.
- Each part's program is compiled for its own shape and path (defines), not one program per shape family: one program holding every path did not compile in time on D3D-backed WebGL.
- Custom fragment stages read `fxParam(i)` instead of an `fx_params` array.

The rest of this page is the proposal as reviewed.

## The problem

A battle effect in a Unone game is usually a runtime mesh (`api.geometry3d.set`). Luau recomputes its vertices every tick:

- a ring grows, so every vertex of the ring is written again;
- a slash fades, so its colours are written again;
- a shard flies, so its quad is written again.

The picture is nearly always a function of the effect's age and of a few numbers fixed at birth. Yet the work is paid every tick in Luau, then copied, uploaded and drawn. In JYRogue's 36-fighter arena (about 9 ms a tick), effect drawing is about half of the sampled tick.

What JYRogue's effects show about the need:

- **Scale.** About 95 effect modules and 236 mesh ids, with 36 files calling `geometry3d.set` every tick.
- **Curves.** Effect code already uses curves of age alone (`smooth`, `lifespan`, `arch`, `easeOut`, `easeBack`). It calls them by name over 900 times, often per vertex or per trail station.
- **One effect already draws from time on the GPU.** Its mesh is uploaded once; each tick sends only `setTransforms`. Time and strength travel inside the transform's scale, because instances have no other per-instance inputs.
- **Packed inputs.** Fragment shaders that animate by age get the age and seed packed into the vertex colour. Some materials serve several effects by offsetting `uv.x`, because a scene may declare only 64 materials.
- **Mixed motion.** Most effects combine three kinds of part:
  - parts that follow only their age (rings, cracks, falling shards, fades);
  - a head that gameplay moves (a flying blade at the projectile's position);
  - a trail behind that head.

  A few re-randomise on a time bucket (lightning re-jagged from a hash of seed and age bucket).

The engine can already run a game-written vertex stage with per-vertex attributes and `unone_time`. Using it means writing GLSL, managing slots by hand and reading a clock the game does not control. Nobody does it.

## The idea

Luau says what happened, once: *this ring was born here, growing to this radius*. From then on the engine draws it from its age with closed-form formulas. Luau writes again only when something new happens:

- the effect is told to end;
- its head moves;
- a parameter changes.

[Native particles](../native-particles.md) already work this way for random sprays: closed-form, seeded and seekable. Timed effects do the same for shapes the game places itself: rings, discs, quads, ribbons, beams and mesh assets.

### Which tool for which effect

| The effect is | Use |
| --- | --- |
| A spray or cloud of many small sprites from one point: sparks, dust, smoke, motes | `api.particle` (emitter shapes, turbulence, per-particle variation) |
| An authored shape whose look follows its age, perhaps with a head gameplay moves | `api.fx` |
| Geometry rebuilt from gameplay state every tick (a mesh that deforms to terrain, UI-like overlays) | `api.geometry3d` |

## Units and axes, everywhere

- **Time.** Seconds of the piece's age. Every key, `life`, `fade`, `arrive`, `length` and `every` uses it. Nothing in this API is a share of life.
- **Angles.** Radians, anticlockwise about the up axis, 0 along the piece's facing. This matches `api.particle.play`'s `rotation`.
- **Positions.** World units.
- **The up axis.** Set in `project.unone.json`: `"fx": {"up": "y"}` (default) or `"z"`. It applies to fx only. A `ground` plane is perpendicular to up through the part's point, and gravity points down along up.
- **Points relative to a piece** never name axes: `{"forward": f, "left": l, "up": u}` or `{"angle": a, "distance": d, "up": u}`, in the piece's frame. Forward is the piece's facing, so the same kind works whichever axis is up.
- **Absolute points.** A Vec3 parameter, `"$target"`.
- **Vectors.** `[x, y, z]` in JSON and `Vec3` (`{x, y, z}`) in Luau. A vector counts as three floats.
- **Colour.** Linear RGB; values above 1 glow brighter under additive blending. The drawn colour is texture × `color` × `alpha` × the piece's fade.

## A kind: one effect, several parts

Kinds are scene data, beside `particle_effects`, validated by `fx.schema.json`. A kind is one effect. Its parts are drawn together, share one id and live and die together.

```json
"fx_kinds": {
  "frost_burst": {
    "clock": "battle",
    "max_alive": 64,
    "life": 0.6,
    "fade": {"in": 0.04, "out": 0.2},
    "params": {"radius": 2.4},
    "parts": {
      "ring": {
        "shape": {"kind": "ring", "segments": 40, "plane": "ground"},
        "texture": "texture://jy/battle-fx/frost-ring",
        "material": {"blend": "additive", "order": 12},
        "radius": {"keys": [[0, 0.2], [0.15, "$radius", "ease_out"]]},
        "width": 0.18,
        "color": [0.6, 0.85, 1.4]
      },
      "shards": {
        "count": 8,
        "space": "world",
        "shape": {"kind": "quad", "plane": "camera"},
        "texture": "texture://jy/battle-fx/ice-shard",
        "material": {"blend": "transparent", "order": 13},
        "path": {"kind": "throw", "to": {"angle": {"random": [0, 6.283]}, "distance": "$radius"}, "arrive": 0.5, "height": 0.8},
        "size": {"random": [0.15, 0.3]},
        "spin": {"speed": {"random": [-6, 6]}}
      }
    }
  }
}
```

### Where each field goes

| Level | Fields |
| --- | --- |
| Kind | `clock`, `max_alive`, `life`, `fade` (all four required), `params`, `then`, `parts` |
| Part | `shape`, `count`, `space`, `offset`, `path`, `align`, `texture`, `material`, and its channels |
| `shape` | What is fixed for the kind: `kind`, `segments`, `stations`, `plane`, `anchor`, `sweep_from`, `ripple_count`, `source`, `bend_every`, `uv`, `asset` |

- `count` draws that many instances of the part, at most 256. Each instance gets its own `random` values. A piece is one piece whatever its counts.
- `offset` is a relative point that places the part away from the piece's point, e.g. an aura glow at chest height.
- `space` is `"piece"` (default) or `"world"`. A `"piece"` part follows the piece when `update` moves or turns it. A `"world"` part stays where the piece was at birth: thrown shards, a crack left behind.

### Lifecycle

Every piece has a birth, a middle and a death. Nothing appears or vanishes abruptly unless the game calls `stop`.

- **Fade.** `fade.in` and `fade.out` are seconds; either may be 0 if the game wants that. Every part, trails included, is multiplied by the fade.
- **Fixed life.** `life` is seconds, or `"$param"`. The death fade ends at `life`, so it runs from `life - out` to `life`.
- **Held pieces.** `"life": "held"` keeps the piece until `finish`. Its keys hold their last value, or repeat with `"loop": <seconds>` on the channel.
- **`finish(id)`** at age `a` starts the death fade now, from `a` to `a + out`, or to `life` if that is sooner. Trail parts stop recording when the death fade starts. When it ends, the piece is freed.
- **Follow-on kinds.** `"then": "kind"` emits another kind when a fixed life ends naturally, but not after `finish` or `stop`. The new piece takes the old one's point, facing, seed and params. A rock with `"life": "$flight"` and `"then": "rock_impact"` shows its own impact; the damage is still the game's.

### Channels

A part's look is a set of channels, each a number or colour over age.

| Channel | Means | Read by |
| --- | --- | --- |
| `alpha`, `color`, `uv_scroll`, `frame` | Opacity, RGB, texture scroll, flipbook cell | All shapes |
| `size`, or `width` and `height` | Quad size, uniform or per side | `quad` |
| `spin`, `tilt`, `roll` | Turns in radians: about up, about the facing's side, about forward | `quad`, `mesh` |
| `radius`, `width`, `start`, `sweep`, `ripple` | Radius, band width, arc start, whole arc, radius wave amount | `ring`, `disc` (no `width`) |
| `length`, `width`, `bend` | Seconds of trail kept, strip width, sideways jag distance | `ribbon` |
| `size` | Uniform scale | `mesh` |

A channel's value is one of these forms:

- **A value.** `0.18`, `"$radius"`, `[r, g, b]`, or `{"random": [min, max]}`. A random value is fixed for the piece, differs for each `count` index, and is drawn from the seed.
- **Keys.** `{"keys": [[age, value, ease?], ...]}`: the value at each age in seconds. The optional ease shapes the segment that ends at that key; the default is `linear`. Before the first key the first value holds; after the last, the last value holds.
- **A rate.** `{"speed": value}`: the value grows by this much per second of age, e.g. `spin`.
- **A value with modifiers.** `{"value": v, ...modifiers}`.

Any form may add these modifiers:

- `"loop": <seconds>` repeats its keys.
- `"wave": {"amount", "period", "phase"}` adds a sine.
- `"jitter": {"amount", "every"}` adds a fresh random offset every `every` seconds of age, drawn from the seed. It is the same on every host.
- On a ribbon, `"over_length": [[0, 1], [1, 0]]` multiplies the channel from head (0) to tail (1).

Eases use the same formulas as JYRogue's `ease.luau`:

- `linear`;
- `smooth` (smoothstep);
- `ease_in` and `ease_out` (cubic);
- `ease_back` (overshoot of 1.70158);
- `arch` (sin bow, 0→1→0);
- `step`.

`docs/timed-fx.md` prints each formula, so gameplay that needs the same number can compute it itself.

`$name` reads the value given at emit, or else the kind's `params` default. A parameter is a number or a vector; a kind may declare up to 32 floats.

### Shapes

| `shape.kind` | Geometry | Shape fields |
| --- | --- | --- |
| `quad` | A textured quad | `plane`: `ground`, `upright` (stands on up, turned to the camera) or `camera`. `anchor`: `center` (default) or `bottom`. |
| `ring` | An annulus around the part's point | `segments`, `plane` (default `ground`), `sweep_from`, `ripple_count`, `uv` |
| `disc` | A filled circle or fan | `segments`, `plane` (default `ground`), `sweep_from` |
| `ribbon` | A camera-facing strip of `stations` points | `stations`, `source`, `bend_every`, `uv` |
| `mesh` | A mesh3d asset | `asset` |

Rings and discs:

- `sweep` is the whole arc in radians.
- `"sweep_from": "start"` (default) opens the arc anticlockwise from `start`, which is relative to the facing.
- `"sweep_from": "middle"` opens it equally to both sides of the facing, and `start` is not read. A 120° slash centred on the facing is `"sweep_from": "middle"` with `sweep` keyed to 2.094.
- `ripple` waves the radius `ripple_count` times around the ring.

Ribbons:

- **`"source": "trail"`** draws the part's own point over the last `length` seconds of its clock, newest at the head. It follows wherever that point went, by its path or by `update`.
  - Recording is by clock time, not by calls. A paused clock freezes the trail, and calling `update` with the same point changes nothing.
- **`"source": "span"`** draws from the part's point to `$to`, a Vec3 parameter.
  - `bend` jags its inner stations sideways, re-randomised every `bend_every` seconds. A lightning bolt is a span ribbon with `bend`.
  - `update(id, {at = hand, params = {to = chest}})` keeps the bolt between two moving fighters.
- **`uv`** is `"stretch"` (default) or `{"tile": <world units>}`, along a ribbon or around a ring.

`"align": "path"` on a part turns it with its point's direction of motion, whether that comes from its path or from `update`.

### Paths

A part's point moves along its `path`, from the piece's point plus `offset`.

| `path.kind` | Inputs | Notes |
| --- | --- | --- |
| `still` | (none) | Default. |
| `line` | `to`, `arrive`, `ease` | Reaches `to` at `arrive` seconds, then stays. |
| `throw` | `to`, `arrive`, `height` | A parabola that lands exactly on `to` at `arrive`; gravity is implied. |
| `bezier` | `c1`, `c2`, `to`, `arrive`, `ease` | Cubic. |
| `circle` | `radius`, `angle`, `center` | An arc (keys on `angle`), an orbit (`speed` on `angle`) or a spiral (both). |
| `fall` | `velocity`, `gravity`, `drag` | Free ballistic motion, closed form. |

`to`, `center`, `c1` and `c2` are relative points or Vec3 parameters (see Units). Every path input accepts any channel form: a value, `$param`, `random`, keys or a rate.

## Clocks

Every kind names its clock: `"engine"` (simulation time) or a name of the game's, such as `"battle"`. Every clock name exists from the start at time 0 and rate 1, advancing with simulation time.

- **Speed.** `api.fx.clock(name, {rate = r})` changes its speed: 0 pauses, 0.3 is slow motion. It is one call when the speed changes, not one a tick. Pausing a clock pauses its pieces only; `api.particle` is not affected.
- **Setting.** `api.fx.clock(name, {time = t})` sets its value now; it then keeps advancing at its rate. A game that keeps its own fight time may set it every tick, and the frame shows the value set.
- **Reading.** `api.fx.time(name)` reads it. Gameplay that must land with the picture (a rock's damage) times itself on this clock, not on ticks. Slow motion and pauses then cannot make them drift.
- **Going backwards.** Setting a clock backwards shows live pieces at their earlier age. A piece whose age would be negative is hidden. Ended pieces stay ended and `finish` times stay. Only a snapshot restore brings back the past exactly.

The picture is evaluated at the drawn simulation frame, the same frame `update` writes in. A moved head and its age-driven parts therefore step together.

## Luau API

```luau
type FxEmit = {
    at: Vec3,                               -- the piece's point
    facing: number?,                        -- radians about up; turns its parts and relative points
    params: {[string]: number | Vec3}?,
    seed: number?,                          -- default: a per-kind counter
}
api.fx.emit(kind: string, emit: FxEmit) -> string                -- a piece id
api.fx.emitMany(kind: string, emits: {FxEmit}) -> ()             -- many pieces at different points; no ids
-- Moves or turns a live piece, or changes the params it names, from now on at its current age.
-- "piece" parts follow; "world" parts stay. A trail part records where its point goes, so a dart moved by
-- gameplay leaves its trail with no other call. Returns false for an ended piece; an old id never reaches
-- a newer piece.
api.fx.update(id: string, inputs: {at: Vec3?, facing: number?, params: {[string]: number | Vec3}?}) -> boolean
api.fx.finish(id: string) -> boolean                             -- start the death fade
api.fx.stop(id: string) -> boolean                               -- remove now, no fade
api.fx.clock(name: string, change: {rate: number?, time: number?}) -> ()
api.fx.time(name: string) -> number
api.fx.sample(id: string, age: number?) -> FxSample?             -- age in seconds; default its current age
api.fx.stats() -> {alive: number, max: number, dropped: number, by_kind: {[string]: {alive: number, dropped: number}}}
```

`FxSample` gives the piece's `age` and `ended_at` (when its death fade ends, if known), and for each part its point and every channel's value at that age. It is computed on the CPU by the code the hosts use.

Gameplay that must agree with the picture normally needs no sample, because it chose the timing. A rock thrown with `{"kind": "throw", "to": "$target", "arrive": "$flight"}` lands on `target` at `flight` seconds of the battle clock, and the game deals the damage then.

### Limits

- **Project budget.** The project sets `"fx": {"max_pieces": 8192}`. Each kind must set `max_alive`.
- **Volleys.** One burst of 200 sparks from one point is one piece with `"count": 200`, or a native particle effect. `emitMany` is for pieces at different points, such as a mark on each of 30 foes.
- **A full kind.** When a kind is full, the next emit still succeeds. The engine stops that kind's oldest piece to make room and counts it in `stats().dropped`. The development runtime warns once per kind, naming the kind and its limit.
- **No errors.** A crowded fight never errors on effects. A game that wants a hard ceiling checks `stats()` in its own tests.

## Custom looks

A part may name a scene shader material in `material.shader`.

- **Fragment inputs.** The material's fragment stage receives the shape's `uv` and colour, plus these varyings:
  - `fx_age` (seconds);
  - `fx_end` (seconds, or −1 while held);
  - `fx_seed`;
  - `fx_index` (its `count` index);
  - `fx_u` (0..1 along a ribbon or around a ring);
  - `fx_params` (the piece's parameters).
- **Shared materials.** `material.uniforms` on the part sets that material's uniforms for this kind. One material can then serve many kinds without offset tricks, within the scene's 64-material limit.
- **No custom vertex stage in v1.** Shapes, paths and channels place everything, so placement is the same on every host and `sample` is exact. Effects that need their own vertex stage keep `api.geometry3d` with a shader material, as today.

## Hosts and costs

### Web

- **Draws.** One draw per (kind, part), of `alive × count` instances.
- **Programs.** One shared program per shape family. A kind's keys and eases live in a data texture the program reads, so a new kind compiles nothing. Only a custom fragment stage compiles, as any shader material does.
- **Piece inputs.** One row per piece in a data texture: born, ends, seed, point, facing and params. An emit or update writes one row. These are not vertex attributes, so WebGL2's 16-attribute limit does not apply.
- **Slots and draw order.**
  - Slots are stable.
  - Additive and cutout parts reuse free slots in any order.
  - Transparent parts draw in birth order through a small order list, which is the only thing rewritten when pieces start or end.
  - Parts of different kinds order by `material.order`, as meshes do; within one `order` value they draw in kind order, then birth order. There is no per-pixel depth sort across kinds.
- **Time precision.** Times are kept relative to an epoch the host moves forward, so f32 ages stay exact in long sessions.
- **Trails.**
  - A trail whose point is never moved by `update` is evaluated in closed form: its stations are the path at earlier ages, with no history.
  - Otherwise the host keeps a ring of the point's places over the last `length` seconds, recorded once per simulation frame while the clock moves.

### Headless (tests, servers)

Pieces are evaluated on the CPU, in Rust, only when something reads them: `sample`, a screenshot, a test. Nothing is evaluated per frame for nobody.

### Native player

The native player does not draw runtime meshes today and refuses them (`HOST_GEOMETRY3D_UNSUPPORTED`). It refuses fx kinds the same way until native meshes land (roadmap 34).

### Determinism

- Random values come from one integer hash of (seed, part, index, bucket), written identically in GLSL and Rust.
- Gameplay never reads the GPU. Only the CPU evaluation is authoritative, and the drawn picture matches it within float tolerance.

### Snapshots and observations

- Pieces, clocks and trail rings are world state, snapshotted like particles. A restore rebuilds the GPU rows.
- Observations carry, per kind, its alive count and a hash of every live piece's inputs. Refactor checks that compare observation digests therefore still cover effects, without listing pieces.

## Knowing when to use it

- **Finding it.** `game find "effect"`, `game api search fx` and `game api describe fx.emit` lead to `docs/timed-fx.md`. It has a worked example per case, and each example is also an engine test:
  - a growing ring;
  - a homing dart with its trail;
  - lightning between moving fighters;
  - a slash arc;
  - a pause;
  - a thrown rock that lands on time;
  - a volley;
  - a held aura.
- **A profiler hint.** The profiler reports meshes rewritten every tick with the same index count and material, as bytes per tick per mesh id. Past 4 KB/tick it adds a hint:

  > *"<id> is rewritten every tick with the same topology: if its picture follows age, declare an fx kind and emit it once (docs/timed-fx.md)."*

  It is a hint, not a failure. A project that wants a ceiling sets one in its own checks.
- **Schema errors.** The schema refuses each of these, naming the field and where it goes:
  - a kind without `clock`, `max_alive`, `life` or `fade`;
  - a key age above a fixed `life`, a sign of shares of life;
  - a channel the part's shape does not read;
  - a shape field on the part, or a part field inside `shape`.

## What stays with Luau

- **Gameplay:** hits, targets and the timing of casts.
- **Choosing effects:** which kind to emit, with which parameters.
- **Moving the heads it owns.**
- **Effects genuinely rebuilt from gameplay state every tick.** These keep `api.geometry3d`.

## Open questions

1. **Phase changes.** A flying sword lifts, pierces, returns and fades. Should `update` accept a new path, applied from the current age and starting where the part is now? Or does Luau `finish` one kind and `emit` the next with `fade.in = 0`?
2. **Depth across kinds.** Is ordering by `material.order`, then kind, then birth enough for overlapping transparent pieces of different kinds?
3. **Attaching to entities.** Should a piece follow an entity by itself (`attach = entityId`), instead of Luau calling `update` every tick for an aura?
4. **Particles on a part.** A part could play a native particle effect at its point and finish it when the piece ends. Should that be in v1 or wait?
