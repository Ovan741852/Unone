# 0067: How fast the GPU runs is measured

Status: implemented in the native player (`render/gauge.rs`, `render/pace.rs`). The Web player times frames only.

## The gap

A 3D world becomes smaller when the GPU cannot keep up, and should become larger again once there is room
([a smaller world](../render-pipeline.md#a-smaller-world)). On a phone it never did: after one hard fight it stayed at the
least size for the whole game, 42 % of the pixels.

The player asked for a frame time that leaves room. A phone's GPU never shows one. With little to do it slows its clock
until the work nearly fills the frame, so a menu takes 13 ms as well as a fight does. No system tells that clock to an app.

## What others do

Unreal and Meta's runtime hold the GPU's time of a frame near a budget: down at once, up in small steps to see whether it still
fits. Each try that fails is a late frame, and none says how it deals with a clock that changes. Waiting longer after each try
that failed helps little: in a simulation with a phone's clock such rules were late as often as they were sharp.

## Decision

**After a timed frame the GPU does a small work that is always the same, timed by itself: the gauge.** Each of its rounds needs
the one before, so it takes as long as the clock says, however many cores there are. The shortest it ever took is the GPU at
full speed; now against then is how fast it runs.

- **Larger** when the frame, at full speed and with the larger world, would take less than three quarters of its time.
- **Smaller** when frames nearly fill their time, as before. Such a GPU gives all it has, so what the gauge takes then is full
  speed from then on, also when that is less than it was: a warm phone is slower.
- Where the adapter times no such work the rule is the old one.

**Added on 2027-01-01: a fight that begins does not wait for the mean.** The mean of fifteen timed frames takes a second, and
each frame of that second is late. With the gauge one frame says whether it would be late at full speed too. Three such frames
in a row are enough, and after the first of them every frame is timed. Times of frames that were drawn before the change do not
count. On an M4 whose GPU suddenly got too much to do the world was smaller after 2 to 8 frames in four runs; with the mean alone
after 52 and 119 in two of them, and in the others not within 160.

It costs about 0.1 ms of one core in one frame of four. Its program is built beside the frames.

## What was measured

An M4, a town at an iPhone's resolution, with a gauge four times as long as the one that was kept:

| | World pass | Gauge | World pass at full speed |
| --- | --- | --- | --- |
| clock high | 5.5 ms | 0.59 ms | 1 |
| clock low | 6.3 ms | 0.73 ms | 0.93 |

The world pass divided by the gauge stayed within 4 % either way, while the time alone said the picture had become heavier.

Then the rule itself, the same town held to 60 frames a second, with more work than the GPU can do for three to five seconds in
the middle. Its clock went between 41 and 100 % of full speed. One run each at two sizes:

| | Back at full size, after the heavy part | Frames over 20 ms after it |
| --- | --- | --- |
| 3600 x 1661, old rule | 3.5 s | 79 |
| 3600 x 1661, gauge | 1.5 s | 71 |
| 4300 x 1984, old rule | 3.2 s | 115 |
| 4300 x 1984, gauge | 2.2 s | 48 |

The world never went to and fro, and the frames that made its larger targets took 17 to 19 ms. The late frames were there at a
size that did not change too: the machine was doing other things. Without the limit of 60 the two rules are equally fast.

An M4 does not slow down as far as a phone, so there the old rule was not stuck. That case is a test
(`a_gpu_that_slows_down_when_it_may_does_not_keep_the_world_small`), and a phone tells it by `gpu_speed` of
`unone_player_load`. Not known from a phone yet.
