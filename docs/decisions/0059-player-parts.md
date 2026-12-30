# 0059: The Web player is put together from parts

Status: implemented.

`web/player/main.js` had 677 lines and one scope: sixty variables that every function could read and
write. A change to pausing had to be read against the start, the renderer's loss and the save. Its
tests cut functions out of the file as text and ran them with invented surroundings, so they broke
when a line moved and passed when the real player did not work.

Each part now owns its state and says at its top what that is:

| Part | Owns |
| --- | --- |
| `session.mjs` | the runtime and the newest state it published |
| `screen.mjs` | the renderer, the canvas it draws on, what replaces a lost one |
| `stage.mjs` | the box the game is shown in, and what the runtime was told of it |
| `ui-hosts.mjs`, `controls.mjs` | the UI and its cursor; keys, pointers, gamepads, the ordered queue |
| `ticks.mjs`, `frames.mjs` | one command of ticks; one drawing |
| `save-slot.mjs`, `profile.mjs`, `performance.mjs`, `first-frame.mjs` | the save; the profile; what the page can measure; when the start is over |

`content.mjs`, `image-plan.mjs` and `launch.mjs` only read what the page and its presentation say.

`main.js` puts them together, starts the game step by step and ends it. It holds what the start makes,
null until then, and gives the parts functions to look at that. A part never imports another part's
state; it gets what it needs when it is made. What an export leaves out (UI, audio, save, the
development tools) is imported by `main.js` only, so the exporter changes that one file.

`web/player/fixtures/main-page.mjs` runs the real `main.js` with all its parts on a page without a
browser; the tests of a part make that part. Nothing cuts source text any more.

Two rules that the split showed:

- Whoever asks the runtime for something accepts the answer in the same turn it arrives. A wait in
  between lets a newer state be accepted first and then be overwritten (`session.request`; `ticks.mjs`, `send`).
- A renderer, a UI host or a profiler that is not there yet is `null`, and the part that owns it says
  so (`screen.canDraw`), not each of its readers.

Three older faults of a game's end were repaired on the way (`player-end.test.mjs`): a game that fails or
is left closes its network room; with `ordered_physical_v1` the page tells why a game failed, where
ending it used to fail too; and what fails because the game ended no longer replaces the first reason.

Nothing else a page, a game or a host can see changed: `host.js`, the page's `window.unone…` accessors,
`document.body.dataset` and the file name `web/player/main.js`.
