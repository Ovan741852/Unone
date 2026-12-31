# Audio voices, pan and on-demand decoding

`api.audio.play` fires a sound nothing can touch again. A game with its own mixer
(a voice limit that cuts the lightest voice, sounds that follow things on screen)
needs to keep hold of a sound while it plays:

```luau
local voice = api.audio.voice("sfx://hit", {category = "sfx", volume = 0.5, pan = -0.5})
api.audio.set(voice, {pan = 0.25, volume = 0.1})   -- any of volume, speed, pan, x, y
api.audio.stop(voice)
```

- A voice plays its clip **once**. It stays live in `world.audio_loops` (with
  `once = true`) until `audio.stop`, even after the clip has ended: the engine never
  learns when a clip ends, so the game stops the handle when it knows the length.
- Its play and stop events in `world.audio_events` say `loop = true` (a live source,
  not a one-shot) and `once = true`, like its record.
- It counts toward the 64 live sources, like a loop.
- `audio.pause` holds it where it is, and `audio.resume` goes on from there, on every player.
- `audio.set` also works on a loop. It answers whether the handle is live.
- `pan` is left (-1) to right (1) on `audio.play`, `audio.loop` and `audio.voice`.
  Centre is left out of the observation, so a game that never pans keeps its digests.
- Volume, category and fade rules are the same as for a loop.
- The shared module `sounds` keeps the handles, knows the lengths and has limits, ducking and pausing as rules: see
  [Sounds](sounds.md).

## Decoding on demand

The Web host loads every sound in the background from the start; the game does not wait for
them, and a one-shot asked for early plays when its sound arrives. A bank too large to hold
decoded marks its assets:

```json
{"id": "audio://bank/17", "kind": "audio", "source": "bank/17.wav",
 "encoding": {"format": "wav", "mime": "audio/wav", "decoder": "audio", "on_demand": true}}
```

The Web host fetches and decodes such an asset the first time it is played. A one-shot
waits for its decode; a voice or loop starts on the first sync after it. Either way the
first use starts late by as long as the decode takes. The native host decodes each
play anyway, so the flag changes nothing there.

## A phone in silent mode

A game is heard whenever the phone's volume is up, also while its ring switch is off. Nothing has to be set for it, and
there is no setting to turn it off: that is what the volume is for.

- **iPhone, native player:** before the first sound the player gives the app's audio session the category `playback`,
  mixed with others, so the player's own music goes on (`src/audio/session.rs`). A host app that set a category itself
  keeps it.
- **iPhone, Web:** `navigator.audioSession.type = "playback"` (Safari 16.4 and newer). Safari takes it from the outermost
  page only and silently ignores a frame. A site that shows a game in an `iframe` sets it on its own page while the game
  runs, and back to `"auto"` when the game goes or the page is hidden: with `playback` a page may sound in the
  background. The Web player itself is silent on a hidden page.
- **Android:** a game's sound is media sound and never followed the ring switch.
