# Sounds: a small core and rules

`sounds` plays what a game asks for and keeps what is heard. Everything else (gaps, limits, stepping back, muting, pausing,
distance) is a rule: a small table that can be added and taken off at any time. `sound-rules` has the usual ones, and a game
writes its own the same way. Both are [shared modules](shared-modules.md):

```
game --project . project modules sounds
```

In `project.unone.json`, declare the example's named groups with `"audio": {"categories": {"calls": {}, "songs": {}}}`.

```luau
local Sounds, Rules = require("./unone/sounds"), require("./unone/sound-rules")

local s = Sounds.open(api, {
	step = {files = {"step-1", "step-2"}, volume = .4},
	bell = {group = "calls", weight = 2},
	night = {group = "songs", volume = .3, loop = true},
}, {Rules.turns("step"), Rules.gap("step", .2), Rules.duck("bell", {"songs"}, .4, .3)})

s:play("night")
local x = s:play("step", {volume = .2}) -- anything in the list may be said otherwise for this once
s:update(dt)                            -- once a tick: here everything asked for is decided
```

`project modules`, `project sync` and `project prepare` also write `unone/sound-lengths.luau`: how long every sound of the asset
manifest plays, measured from its file (WAV, FLAC, Ogg, MP3). So the game writes no lengths, and a name without a file is an error
when the game starts. Run `project modules` after adding a sound.

## The list of sounds

| Field | |
|---|---|
| `file` | the asset, `step-1` for `audio://step-1`, or a whole id. Without it: the sound's own name |
| `files` | several takes, one after the other with `Rules.turns` |
| `group` | Defaults to `"sfx"` for the module's rules. Defaulted sounds also use the engine's `sfx` category when declared. An explicitly named group must be declared in the project's `audio.categories`. Use `api.audio.setCategoryVolume(group, v)` to control that category's volume. |
| `volume`, `speed`, `pan` | 1, 1, 0 |
| `loop` | goes on until it is stopped |
| `weight` | 1; the heavier is decided first and stays when there is a limit |
| `rise` | seconds in which it comes in |
| `after` | it is asked for that many seconds later |
| `length` | only to end it earlier than its file, or for a file that could not be measured |

`play` gives back a plain table with these fields. It is the game's: change `volume`, `speed` and `pan` whenever you like, also while
it is heard, and put fields of your own on it for your rules. `x.asked` is when it was asked for.

## What can be asked and said

| | |
|---|---|
| `s:play(name, how?)` | asks for a sound and gives it back |
| `s:state(x)` | `"asked"`, `"heard"`, `"going"` (it fades out), or nil: over, or never heard |
| `s:stop(x, fade?)` | ends it; one that still waits is called off |
| `s:list(on?)` | what is heard, oldest first; `s:list(on, "asked")` is what still waits |
| `s:hold(owner, on, level, fade?)` | keeps `on` at `level` (0 to 1) of its loudness, there after `fade` seconds. The lowest of all owners counts; different `on` multiply |
| `s:free(owner, on?)` | lets go of what this owner holds, as fast as it was taken |
| `s:add(rule)`, `s:remove(rule)` | `add` gives the rule back; removing it frees what it held |
| `s:why(name)` | why the last one asked for was not heard; nil when it was |
| `s:loudness(x)`, `s.now` | how loud it is, or would be; seconds counted by `update` |

`on` is always the same thing: the name of a sound, a group, a function of the sound (keep it if you want to `free` by it), or nil for
everything. An `owner` is any value that is the caller's own.

## Rules

A rule has a `name`, an `on`, and any of these:

| | |
|---|---|
| `ask(rule, x, s)` | once, before it starts: return words to refuse it, or change `x` for good. The next rule may still refuse, so note nothing down here. `s:stop(y)` said here makes room: it happens only when `x` is really heard |
| `played(rule, x, s)`, `ended(rule, x, s)` | it is heard now; it is over |
| `mix(rule, x, out, s)` | every tick, for each sound: change `out.volume`, `out.speed`, `out.pan`, `out.paused`. It starts from `x` anew each time, so there is nothing to undo: without the rule the sound is as before |
| `update(rule, dt, s)` | every tick, before what was asked for is decided |
| `added(rule, s)`, `removed(rule, s)` | |

Something that lasts belongs in `mix` or in a `hold`; something of the moment a sound starts belongs in `ask`. Rules are asked in the
order they were added, until one refuses. In a tick the heaviest sound is decided first, and of those the loudest; a game that wants
another order gives its own `s.first(x, y, loudX, loudY)`.

A great blow clears the air for a moment, as a game's own rule:

```luau
local till = -1
s:add({
	name = "hush",
	ask = function(_, x, s) if x.weight < 2 and s.now < till then x.volume *= .45 end end,
	played = function(_, x, s) if x.weight >= 2 then till = s.now + .3 end end,
})
```

| Ready-made in `sound-rules` | |
|---|---|
| `gap(on, seconds, always?)` | each name by itself not again so soon; those `always(x)` says yes to are never dropped |
| `most(on, count, oldest?)` | a heavier one takes the place of the lightest; with `oldest = true` one just as heavy takes that of the oldest |
| `turns(on)` | the `files` one after the other |
| `vary(on, by)` | never quite the same speed twice |
| `song(group, fade)` | one at a time: the next comes in while the last goes, and the same one goes on |
| `duck(on, others, level, fade)` | while `on` is heard, the others step back |
| `mute(on, fade)` | |
| `pause(but)` | all stands still but `but`, and goes on where it was when the rule is removed; what was asked for meanwhile is never heard |
| `din(on, room, lull)` | the more is heard, the softer the next |
| `place(on, ear, far)` | sounds with `x` and `z`, which may move; `ear()` returns the listener's |

## Beside it

- The engine takes 64 live sounds at once, including voices and loops the game started directly. This module uses at most 60 and reports either limit in `why`. `most(nil, 40)` lets the heavier ones in.
- A category that the project declares `exclusive` ends one song when another starts, so `song` cannot let them overlap in it.
- `api.audio.play`, `loop` and `voice` still work beside it, for a sound that needs no rule.
