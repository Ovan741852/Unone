# When the player leaves and returns

Two optional functions of the returned `Game` table tell a game that its player put it away, and that they are back:

```luau
function Game.onHide(api)
	api.save.set(progress)
end

function Game.onShow(api, away)
	if not menu.open then menu.openPause(api) end -- the player picks up where they were
	if away > 60 then earnings += perMinute * away / 60 end
end
```

`away` is how many real seconds the player was gone. `dt` of the next update is an ordinary step: no time passes in the
game while nobody looks, so a game needs `onShow` only for what it wants to do about it.

Also searched as: pause in the background, resume, app switch, hidden tab, visibilitychange, offline progress, 離開遊戲, 切到背景, 回到前景, 背景暫停, 離線收益.

## What counts

| Put away | Still here |
| --- | --- |
| Another browser tab, or the browser minimized | A click beside the game's frame, a browser dialog: the window lost the keyboard, nothing more |
| The App in the background, or the phone locked | A lost WebGL context, a developer's pause |
| The host page's own pause (`unone-host-pause`, `unone-host-resume`) | |
| A page kept for the way back, and a frame scrolled out of sight | |

A minimized window of the desktop player on Windows counts for a game with one of the functions: it stands still and is
silent until the window is back. Any other game plays on in a minimized window, as it always did.

Several of these at once are one absence. A game that has just started hears neither function: `Game.start` is the first
look, also where the page opened in a tab nobody saw yet.

## Order

- `onHide` comes first, `onShow` after it, each once. Both run right before `update` of the same tick, with all of `api`
  that an update has.
- The player runs one more tick for `onHide` as it stops, and writes what the game saves in it. Between that tick and the
  one of `onShow` there is no other.
- Where the game cannot run any more (the device took its drawing surface, or the player was back before the tick under way
  ended), `onHide` runs right before `onShow`, in the same tick.
- A game that is closed for good may hear nothing. Save as the game goes on, not only in `onHide`.
- A game with one of the two functions is told only that one.

An error in either follows the [error policy](player-export.md#runtime-errors) of an update. Where the game goes on after
it, the other function and the update still run.

`away` is measured by the device: by the clock that only runs forward and by the calendar, whichever says more, since the
first stands still while a phone sleeps. Whoever sets the calendar ahead gets more, so cap what it pays for.

## In recordings, tests and other hosts

What the game hears is input, so a [replay](ai-workflow.md), a [rollback checkpoint](rollback.md) and a developer session
repeat it. It is one field of an input frame, on the tick that begins with it:

```json
[{"visibility":"hide"}, {"visibility":{"show":{"away":12.5}}}]
```

A test gives it in `input_sequence`. A `show` without a `hide` before it calls both functions. A failed tick keeps it for
the retry. The world is not frozen in a recording: what it has between the two are the ticks it has.

A host of its own sends the same field, and only to a game with one of the functions (`EngineRuntime::has_visibility_hooks`,
`unone_web_visibility_hooks` in the web runtime). Any other game then ticks exactly as if nobody had left. An App that
embeds the native player calls `unone_player_rest` or `unone_player_suspend`, and `unone_player_resume`, as before. The
first of the two returns once the game has heard of it and its save is on disk; the other after it is the same absence. The
development runner (`web/runner`) and `game preview` do not send it.
