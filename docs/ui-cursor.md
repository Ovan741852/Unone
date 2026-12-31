# A picture in place of the mouse pointer

`api.ui.setCursor(cursor)` declares presentation only. Games choose the picture, its pose and its timing in Luau;
the Web player and the native player keep it at the real mouse and draw it over everything else. A finger has no
pointer: on a phone nothing is drawn, and the picture is not even fetched.

```lua
api.ui.setCursor({kind="image",asset="texture://hand",width=256,height=256,hotspot_x=14,hotspot_y=12,filter="linear",size=11})
api.ui.setCursor({kind="hidden"})
api.ui.setCursor({kind="default"})
```

| Field | |
|---|---|
| `asset` | A declared image, `texture://` or `asset://`. The native player draws PNG, JPEG, WebP and KTX2, no SVG |
| `width`, `height` | Integers in 1..512 |
| `hotspot_x`, `hotspot_y` | The place in it that touches, integers from its top left |
| `filter` | `nearest` or `linear` |
| `size` | Optional. The height in percent of the stage's, 0.5..25. `width`, `height` and the hotspot are then only proportions |
| `source` | Optional `{x,y,width,height}`: the part of the picture that shows, in its own pixels. Several poses in one file cost one download |
| `scale_x`, `scale_y` | Optional, -4..4. Stretches away from the hotspot; a negative one mirrors |
| `rotation` | Optional, radians clockwise around the hotspot, after the scale |
| `offset_x`, `offset_y` | Optional, -512..512. Moves it from the mouse, in declared pixels to the right and down |

Without `size`, `width` and `height` are pixels of the drawing buffer. A game does not know how dense a screen is, so
such a pointer is half as large on a sharp one: use `size` for anything that is not pixel art of a fixed size.

Everything from `source` down is the pose. It may change every tick: the Web player only moves, turns and stretches a
small layer by its CSS transform, and the native player writes one rectangle. A pointer at rest stands on whole pixels
of the screen. A schema-invalid change preserves the previous state.

## A hand that plays along

The shared module `pointer` ([Shared modules](shared-modules.md)) does the motion: the hand lags behind the way it
goes, presses with a squash, springs back, and does something of the game's choice when it is left alone. The game
brings the picture with the poses. `game project modules pointer`; how to set it up is at the top of the file.

A picture drawn by the game follows the mouse one frame later than the system's own arrow. For a still picture of up
to 32 pixels a page may use a CSS cursor instead, which has no such lag but no motion, no larger size at the edges of
the window, and does not exist in the native player.

## What the hosts do

Real mouse/pen coordinates are mapped using the current canvas rectangle and drawing-buffer extent, including DPR and
resize. The picture never creates input events, captures a pointer, adds hit regions or changes simulation
coordinates. At the edge it reaches over the canvas, as the system's pointer does. While a finger plays, the mouse has
left, the window has lost the focus or the picture is still coming, the system's own pointer shows (on the Web the
canvas's prior CSS cursor). Stale asynchronous images cannot revive a cleared cursor. Hidden mode hides only while a
real mouse/pen is inside.

A `source` that is not in the picture is `UI_CURSOR_SOURCE_BOUNDS`, reported once by the host, which knows the
picture's size.

An app that embeds the native player hides the system's pointer over the view while
`EmbeddedPlayer::hides_pointer()` is true.

Absent/default omits `ui_cursor` from Core snapshots, and a field at rest (no turn, scale 1, no offset) is omitted
too, so existing games keep their snapshot shape. New scenes clear cursor state. Core declarations/headless replays do
not prove a host painted a cursor. There is no pointer-lock, OS acceleration or game-specific policy here.

The Web player's public `data-player-cursor` metrics report mode, visibility, resource and the pixel rectangle of the
picture before its pose. The cursor layer is not a source-game raster equivalence claim: source palette conversion,
hotspot and selection policy must be separately established by the project.
