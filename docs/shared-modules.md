# Shared modules

Luau files the SDK carries for games: what several games needed in the same form. A game keeps the ones it
uses in `unone/` beside its entry script and requires them like its own modules.

```
game --project . project modules words sounds canvas
```

```luau
local Words = require("./unone/words")
```

The files in `unone/` belong to the SDK. `game project modules`, `project sync` and `project prepare` bring them
up to the SDK in use, so a fix in the engine reaches every game with its next build. Commit them, and do not
change them: replace a function from the game's own module instead (`K.tip = function ... end`). The type check,
hot reload, exports and a plain `luau` test see ordinary files, and an export runs in any player.

| Module | For |
|---|---|
| `scenes` | Loading what a scene needs, and the curtain between scenes. See [Scenes and bundles](scenes.md) |
| `words` | The words of a game in every language it speaks; fetches only the language that is spoken |
| `sounds`, `sound-rules` | Every sound of a game: a small core, and gaps, limits, songs, ducking, pausing and distance as rules that come and go. See [Sounds](sounds.md) |
| `sound` | The older and smaller one, for the games that have it: a gap and a budget, sounds that go on, one song that steps back when something else is heard, and a wilder one on top of it for a while (`Sound.over`). A new game takes `sounds` |
| `canvas` | Menus on one canvas: atlas pictures, text that fits, buttons, bubbles, lessons, and what a finger presses |
| `bursts` | Particle effects over such a canvas, and pictures that fly along a bow to a counter |
| `page` | What the page or App around the game knows: language, device, clock, what the site can do. See [Host data](host-data.md) |
| `world` | Under a game in 3D: buffers of copies filled again every frame, one camera, a place on the picture and back |
| `pointer` | A hand in place of the mouse pointer: it lags, presses, springs back and waves when it is left alone. See [Mouse pointer](ui-cursor.md) |
| `pulse` | How far players get and how smoothly the game runs, as a few reports a session |

Each file says at its top how it is used. A smallest page:

```luau
local Words = require("./unone/words")
local K = require("./unone/canvas")
K.setup({atlas = require("./atlas"), pages = {"texture://ui/atlas"}, words = Words, font = "Round"})

function Game.start(api)
	K.start(api)
	Words.start(api.assets)
end
function Game.update(api, dt)
	K.t += dt
	local press = K.input()
	if press then press() end
	K.begin()
	K.button("go", K.V.w / 2 - 25, K.V.h - 30, 50, 18, K.T("開始"), function() end, {kind = "red", glow = true})
	K.finish("menu")
end
```

`project.unone.json` lists the languages' files as data assets; mark every `data://words/<code>` as `on_demand`.

## Drawing everything every time costs little

A game draws its whole page in every frame. `canvas` compares it with the last frame and gives the engine the same frozen tables again
for what did not change, so a frame costs what moved in it. Two things follow:

- **A picture that was drawn may not be changed afterwards.** What `K.quad` puts into `batch.quads` is frozen; writing to it stops the
  game with "attempt to modify a readonly table". To dim or move pictures that are drawn already, put a changed copy in their place:
  `local other = table.clone(quad); other.opacity = .5; batch.quads[i] = other`.
- **Draw in the same order every time.** A picture is looked for at its last place in the batch and up to two places beside it. A batch
  whose order is shuffled is sent anew in full.

A batch of more than 16 pictures becomes several nodes, `name`, `name.17`, `name.33` and so on. `K.flush(batch, "hud")` names a batch
that is to be found again.
