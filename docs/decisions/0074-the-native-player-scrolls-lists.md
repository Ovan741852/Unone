# 0074: The native player scrolls lists

Status: implemented in the native player (`ui/page.rs`, `ui/scroll.rs`, and where they are used: `ui/input.rs`, `ui/surface.rs`,
`controls.rs`, `game.rs`). `@unone/ui` and the Web player are as they were.

## The gap

`scrollView`, `virtualList` and `virtualGrid` worked on the Web only. The native player refused the page with
`UI_HOST_CAPABILITY_UNSUPPORTED`, which ended the game: a game that was whole on the Web stopped in the App at the first list it
opened. Every game could draw and pull its lists by itself instead, and then each would do it a little differently.

The package makes the same `scroll_view` node for both players and knows nothing of fingers or pixels. What was missing was the host's
part, so it was added there and nowhere else.

## Decision

**One place says where everything on a page is.** `page.rs` walks the tree once and gives each leaf its place on the stage, the
rectangle it is cut to and the list it is in. Painting, pressing and scrolling all ask it. So a button is pressed where it is seen, and
not where it is cut off.

**The rules are the Web's.** `scroll.rs` has the same numbers as `web/shared/ui-scroll.mjs`: 8 CSS pixels until a press is a pull, the
decay of the glide and its limits, 24 CSS pixels to a line of the wheel, which list takes a pull or a wheel step, and which row stays
where it is when rows come or go above it. Its tests are the Web's tests. A change to one belongs in the other.

**How far a list is scrolled belongs to the player, not to the game.** It moves between two ticks and while the game stands still, and
neither the state of the game nor its random numbers change. Rows that come into view are asked for between ticks (`ui_request`), once
for each stretch of rows. When they fail, a tool run ends and a released game warns and goes on with the rows it has.

**A button in a list acts when it is let go**, as it may still become a pull. The game then sees the press and its end in two ticks.
Sliders and fields of choices keep their press.

**The GPU cuts, by whole pixels, and nothing is painted again for a move.** Each rectangle of a leaf is made smaller before it is drawn,
together with what it reads of its picture. Offsets are rounded to pixels of the screen, so words stay sharp. A row that the edge of the
screen cuts is painted whole all the same: it is about to come in. Lists often reach that edge, and there a row was painted again in
every frame.

**A list that moves does not wait for pictures.** A page that changes stays on the screen until its new pictures are ready. A list
follows the finger at once, and the pictures of the rows that come in follow when they are there.

## What was measured

A list of 40 rows, each a box, a picture, words, a button and a paragraph, at a phone's size (2532 x 1170), moved in every frame, on the
desktop's processor:

| | Median | 95 % | Sent to the GPU |
| --- | --- | --- | --- |
| The list ends inside the screen | 0.30 ms | 2.1 ms | 21 KB a frame |
| It reaches the edge, before rows were painted whole there | 1.36 ms | 2.0 ms | 200 KB |
| It reaches the edge, now | 0.29 ms | 1.5 ms | 24 KB |

What is over the median is a new row that is painted for the first time. Not known from a phone yet.

## What it does not do

No scroll bar, no focus on single rows (this player shows none), no bounce at the ends, and no rows of different heights in a virtual
list. A replay of `--input-sequence` carries the game's input only, so its lists stay at their beginning.
