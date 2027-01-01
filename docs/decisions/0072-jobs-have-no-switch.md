# 0072: Jobs have no switch

Date: 2027-01-01. Status: accepted.

## Context

`api.jobs` hands coarse work to a pool of threads (docs/jobs.md). It was off unless a project said
`"systems": {"jobs": true}`, and `player.presentation.json` could say how many workers and in which mode. None of eight
released games had switched it on. The pool costs nothing until a game submits a job, so the switch only kept games
from using it.

## Decision

- The jobs system is part of every game and cannot be turned off. `job_policy` is gone; the player decides from the
  device's cores and memory.
- Old files are read as before. Every package exported until now says `"jobs": false`, and an App with a newer engine
  opens it: the word is ignored, never an error.
- A device that gives no thread is no error either. Jobs then run beside the rules, with the same result in the same
  tick. This also holds for the moment before the first Worker is open.
- A game without jobs publishes no `jobs` in its world, so its observation and digests stay what they were, and a tick
  of it that failed may be tried again. With jobs a failed tick is final, as before, unless `script_errors` lets the
  game go on.

## Consequences

A failure after a job was handed to a worker stays an explicit error, as before: its input is gone, and a job that
hangs would hang the rules as well.
