# 0064: What happens between sounds is a rule, not a feature

Status: implemented as shared modules, `sounds` and `sound-rules`. How to use them is in [sounds.md](../sounds.md).

## The gap

The engine starts, changes, pauses and stops a sound. What makes many sounds bearable lies between them: not the same one again so
soon, no more than so many, the music steps back for a voice, all is still behind the pause menu. Every game wrote that by hand. The
shared module `sound` has some of it, built in: one gap, one budget, one song. A game that wanted a little more (a duck of its own,
a limit for one kind) could not say so and wrote its own mixer again.

## Decision

A small core knows what is asked for, what is heard and how loud it is. It does not know the word music. Everything between sounds
is a rule: a table with a name, what it is about, and what it does when a sound is asked for, is heard, is over, or is mixed.

- **`mix` works out anew every tick what goes to the speaker**, from the sound as the game has it. So a rule that is taken off
  leaves nothing to undo, and two rules cannot spoil each other's bookkeeping. This replaced a first draft in which rules
  changed a sound and had to change it back; most of its mistakes were there.
- **`ask` is decided once a tick, when all requests of the tick are known**, the heaviest first. Who makes room for a new sound goes
  only when the new one is really heard.
- **Holding down has owners.** The lowest counts, everybody lets go of his own.
- **Nobody writes down how long a sound is.** The engine keeps out of clip lengths because it cannot verify a constant in a script.
  `game project modules` reads them from the files and writes `unone/sound-lengths.luau`, so they follow the recordings.

It is Luau over `api.audio`, not a part of the engine: it runs in every player that is out there, in the browser and in the native
ones, and a game may replace any of it.

`sound` stays for the seven games that have it. Its interface is another, so it was not changed under them.

## Tried

Two other agents, Codex and Antigravity, wrote the sounds of a pretended game (ten requirements, later four changes) once over `sound`
and once over an earlier draft of this one. All passed the hidden checks. With the rules they needed 172 lines instead of 246 and
149 instead of 431, and took out 3 lines instead of 45 and 14 instead of 90 for the changes. One run each, so take it as a direction.

The first game on it is Go Down Together. 36,000 ticks of random play through its old and its new sound file ask the engine for the
same sounds.
