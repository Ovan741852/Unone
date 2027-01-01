# 0073: A page is painted with no more than each part needs

Status: implemented in the native player (`ui.wgsl`, `ui/paints.rs`, `ui/runs.rs`, `bloom.wgsl`,
`render/clock.rs`, `render/pace.rs`). The Web player's pages are drawn by the browser.

## The gap

A phone's GPU slows its clock until a light picture takes 13 ms of the 16.7 it has ([0067](0067-how-fast-the-gpu-runs-is-measured.md)).
Then there is no room: whatever comes on top makes a frame late. On the developer's phone 22 of 278 stretches of five seconds had six
late frames or more, most of them in the first seconds of a game or after the App came back, while the game itself worked for 2 to 4 ms
a frame. What a game can do about it is need less, and in games without a 3D world nearly all of the GPU's work is the page.

One program painted every rectangle of a page, and for each pixel it worked out everything a rectangle can have: a box with round
corners, a border, what may be read of the picture's file, a tint. Taken apart on an M4, one game's page at a phone's size:

| The page's pass, at the GPU's full speed | ms |
| --- | --- |
| One colour, nothing read | 0.05 |
| The picture read, nothing else | 0.17 |
| and its colour made the screen's | 0.21 |
| and its tint and what may be read of it | 0.30 |
| and the box: as it was | 0.45 |

The power function in it, which was suspected first, cost nothing that could be measured. The numbers that each pixel takes from the
corners and the box did. In ten games more than 97 % of what pages cover lies clear of the edges of its box.

## Decision

**Each rectangle is painted with the least that shows the same.** `paints.rs` has the five paints: a whole picture, a part of one, a
letter, one colour, and the one for everything. Which will do is worked out from the middles of the pixels the rectangle covers, since
no other place of it is ever asked for. So it is not a guess, and a game does not choose.

- Neighbours on the page that read the same picture stay one draw call. Only what covers 2 % of the screen gets one of its own for
  the sake of its paint (`runs.rs`).
- A picture that is not made smaller and is shown to its very edge is not held off that edge: the sampler stops there by itself.

**The pass that puts a glow over the scene has a program that does not read the depth** (`composite_flat`). Shading in corners and fog
were switched off in every game that was measured, and still took a tenth of the pass.

**The GPU is asked for a frame's times when it is through with the frame.** Asked for at once, the pass that paints the screen had no end
yet in 24 of 25 frames, and a page is that pass. A 3D world keeps its pace by the time until that pass, as before (`UNTIL_SCREEN`).
The GPU's speed is followed in games without one too, so that a phone's log tells it.

## What was measured

An M4 at a phone's size, the same frames with both players in turn, the GPU at full speed:

| | The last pass, ms | | The whole frame |
| --- | --- | --- | --- |
| breakout | 0.474 to 0.267 | -44 % | -44 % |
| dinner-rush | 0.225 to 0.126 | -44 % | -14 % |
| matchwar | 0.333 to 0.207 | -38 % | -38 % |
| clap-track | 0.285 to 0.185 | -35 % | -18 % |
| crazy-barber | 0.245 to 0.163 | -33 % | -31 % |
| sea-fortress, its glow in the same pass | 0.363 to 0.293 | -19 % | -14 % |
| smash-circuit | 0.202 to 0.175 | -13 % | 0 % |

The program without the depth came after that: another 12 % of sea-fortress' last pass and 13 % of lantern-brawl's, 8 and 3 % of the
frame, with the same pictures.

The processor's time stayed as it was. 600 rectangles by chance show the same to the last bit with their own paint and with the one for
everything; so did 15 of 16 frames of eight games, and in the other one pixel differed by 3 of 255. Not known from a phone yet.
