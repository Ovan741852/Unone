# Skeleton animation in UI artwork

`@unone/skeleton` 0.1.0 (`api.ui.skeleton`) moves a character made of cut-out
parts by its bones. It reads skeleton JSON in the Spine format and writes
ordinary `image_batch` quads, so it plays the same in the official Web player
and in native players, in every export. It is pure Luau written for Unone: it
contains no code of the Spine Runtimes. Files made with the Spine editor stay
subject to that editor's own licence.

Declare `"runtime_packages": {"@unone/skeleton": "0.1.0"}` in
`project.unone.json`.

```luau
local hero = api.ui.skeleton.create(DATA, REGIONS) -- once, in start
local quads = {}
hero.draw(quads, {animation="attack", time=now-since, x=30, y=20, scale_x=0.1, scale_y=0.1*aspect})
-- {kind="image_batch", id="hero", rect={x=0,y=0,width=100,height=100}, quads=quads}
```

- `DATA` is the skeleton as a Luau table: `bones`, `slots`, `skins`,
  `animations`. `REGIONS` maps each attachment name (its `path` or `name` when it has one) to
  `{asset="texture://sheet", source={x,y,width,height}}`. Pack the parts unrotated
  with a transparent pixel around each.
- A pose is a plain table. The game keeps the clock: `time` is seconds, `loop`
  wraps it, otherwise the last frame holds. `from` and `mix` cross-fade two clips.
- The stage is 100 x 100 units whatever its shape. Use
  `scale_x = scale_y / aspect` (`api.ui.getViewport().aspect`), negative to face
  the other way.
- `slots={arm=true}` draws a part of the character: a trail behind a weapon is
  the same pose at earlier times with one slot, a tint and an opacity.
- `point(bone, pose, x, y)` tells where a hand or a muzzle is on the stage;
  `events(name, after, upto)` lists the animation events passed.
- Nothing is kept between calls: the same pose always gives the same quads.

## What is read

Spine 4.x JSON, and the bezier curves of 3.8. Bones with `normal` and
`onlyTranslation` inheritance, scale and shear; region attachments, skins,
slot colours; timelines for rotate, translate, scale, shear (and their single
axes), attachment, rgba/rgb/alpha, draw order and events.

Meshes, weights, clipping, IK, path, transform and physics constraints,
additive or dark slots, sequences, binary `.skel` and `.atlas` files are not
read; each stops `create` with `SKELETON_UNSUPPORTED` rather than drawing
something else.

This is separate from the optional `spine` system (`api.animation`), whose
playback needs a host with the Spine Runtimes.

## The quad transform

The package draws through one general feature: a quad of an `image_batch` may
carry `transform={a,b,c,d,tx,ty}`, `x'=a*x+c*y+tx, y'=b*x+d*y+ty` over the
corners of its `rect`, in the batch's coordinates. A turned quad may leave the
batch rectangle, which clips it. `pixel_snap` refuses it. To turn by an angle on
a stage of another shape than square, scale x by the aspect first:

```luau
-- width w and height h in stage height units, centre x,y
local c, s = math.cos(turn), math.sin(turn)
quad.rect = {x=0, y=0, width=1, height=1}
quad.transform = {a=c*w/aspect, b=s*w, c=-s*h/aspect, d=c*h,
    tx=x-(c*w-s*h)/2/aspect, ty=y-(s*w+c*h)/2}
```
