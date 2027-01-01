# 0069: Letters are kept in one texture that is packed again when it is full

Status: implemented in the native player (`ui/letters.rs`, `ui/cells.rs`, `ui/fonts.rs`).

## The gap

A page with many words took 35 to 57 ms of the interface's own time on a phone when it opened, and a button whose words grow and
shrink cost something in every frame. The texture letters are painted into was suspected, and had been changed several times.

Measured on an M4, it was something else. Laying out one short text took 0.51 ms, and nine tenths of that went into opening the
font's file, mapping it, and letting it go again, four times for every text and letter. Painting fifty letters took 0.5 ms.

## What others do

| | When the texture is full | When words change their size |
| --- | --- | --- |
| Skia (Chrome, Android), [GrDrawOpAtlas](https://skia.googlesource.com/skia/+/main/src/gpu/ganesh/GrDrawOpAtlas.h) | Up to four pages in plots; the plot used longest ago is emptied | Large ones from a distance field or as shapes |
| Flutter, [Impeller](https://www.github.com/flutter/engine/pull/52849) | A larger one; the GPU copies the old one over | Painted at the new size |
| Unreal, [Slate](https://forums.unrealengine.com/t/logslate-warning-fontcache-flush-requested-reason-large-atlases-out-of-space-2-1-textures/2609158) | Everything is thrown away past a number of pages; its users see that as a hitch | Painted at the new size, unless the font is a distance field |
| Unity, [TextMesh Pro](https://docs.unity3d.com/Packages/com.unity.textmeshpro@3.2/manual/FontAssetsDynamicFonts.html) | One more texture, if the font asset allows it | A distance field is stretched |

All of them keep a font open.

A distance field would answer the last column for good. It blurs the corners of small Chinese characters unless each takes a
large cell, and that is most of what these games show. So letters stay painted at their size.

## Decision

- **A font that text was set in stays open** for as long as the player runs. Only those are mapped, not the hundreds installed.
- **The character that no named font has is looked up once.** The answer is kept with the fonts that were tried.
- **A full texture is packed again.** The letters the page shows, and then those used last until half of it is taken, are copied
  by the GPU into a new one, 1024 to 4096 pixels a side as the page asks. No letter is painted twice for that. The page on the
  screen is drawn from the old one until the next page is whole.
- **Words that change their size from frame to frame** take the nearest of sixteen sizes between one and its double, and the GPU
  stretches them by 2 % at most. Eight frames after they came to rest they are painted at their own size. The Web player
  stretches such a block too.

## What was measured

The same M4, one short text and then a game's menu, a wheel with a button that grows and shrinks, and the page after it:

| | Before | After |
| --- | --- | --- |
| Laying out one text | 0.51 ms | 0.035 ms |
| The interface's time in 1,400 frames (mean of 6 and 8 runs) | 62 ms | 25 ms |
| Frames in which letters were painted | every one in which the button moved | 18 |

Packing took 1 to 2 ms. Not known from a phone yet.
