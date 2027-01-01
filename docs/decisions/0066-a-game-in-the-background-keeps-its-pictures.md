# 0066: A game in the background keeps its pictures

Status: implemented in the native player (iOS, Android, macOS, Windows). How to measure it: [`--away`](../profiling.md#back-from-the-background).

## The gap

A game that came back from the background stood still: 0.6 to 0.7 s in a game with many pictures on an iPhone, 0.2 s in a
light one. The player dropped its whole renderer when the app left the screen, so the first frame after it had to decode
every picture, paint every text and make every program again. Only the window has to go.

## Decision

**There are two ways to leave the screen, and the host says which.**

- `unone_player_rest`: the app went to the background. The window and what every frame draws anew (depth, antialias, the
  copies of the scene) go. Pictures, painted text, meshes and programs stay.
- `unone_player_suspend`: the game is out of sight for longer, or something else needs the memory, such as the lobby under a
  game. Nothing of it stays on the GPU.

**`unone_player_resume` says whether the pictures of before are still there.** A host that hands over pictures of its own
(`set_host_image`) has to do it again only when they are not.

**What stays may be taken, once the host says so.** `unone_player_offer_pictures` marks them as purgeable on Apple's systems:
the system takes them when it runs short of memory, where it would otherwise end the app. A host calls it when the system is
about to stop the app, not at once: on a machine with little memory left the pictures were gone after four seconds. Then, or
when the device was lost meanwhile or the new window has another format, the player makes everything again, and prints
`UNONE_RENDERER_ANEW` with the reason. So a game comes back at once or a little later, but it always comes back.

Called while the game is played, it lets go of the pictures the game does not show ([0070](0070-the-picture-budget-never-refuses-what-is-needed.md)).

**Making everything again uses every core.** The pictures a game names for its first frame (`startup` in its image groups) were
decoded one after another, before the others were decoded together. Now they all are, which also opens the game sooner.

The order on the way out matters: the decoders stop first, since they hand work to the GPU too, then the player waits for the
GPU, because iOS stops the work of an app in the background and counts it as failed.

## What it costs and saves

On an M4, at an iPhone's resolution, 250 frames into the title of four games; the first frame after it:

| Game | Before | Nothing left | Pictures kept |
| --- | --- | --- | --- |
| dinner-rush | 399 ms | 152 ms | 5 ms |
| yes-sir | 238 ms | 232 ms | 3 ms |
| breakout | 102 ms | 93 ms | 3 ms |
| stair-buddies | 102 ms | 80 ms | 4 ms |

The picture fifty frames later is the same to the byte as without having been away. 150 to 280 MB stay on the GPU; what of it
is purgeable is not counted as the app's memory.
