# ADR 0056: world labels may cross one another

Status: accepted, 2026-12-04.

## Context

A component may follow an entity (`follow={entity, x, y}`): a name plate under
a person's feet, a trade over their head, a quest mark, a workstation plate.
Since 2026-11-30 strict inspection checks such a component where the hosts draw
it (`WorldSnapshot::presented_ui`), so a plate that covers a window, the HUD or
a button is found. It also made two plates that cover each other a
`UI_NODES_OVERLAP` finding, and text/text collisions cannot be waived by any
policy.

A town game showed the cost. Its people carry a name below and a trade above;
when two people stand close together, one person's name lands on the other's
trade. The only ways to pass the gate were to hide or shift labels away from
their entities, which the game's author explicitly rejected: names and head
hints are separate layers, and whether they overlap does not matter. Seven
release previews failed on nothing else.

## Decision

Strict layout inspection treats an overlap between leaves of two *different*
following components as evidence, never a finding. It is recorded in the
report's `world_label_overlaps`, one group per ordered pair of actual component
instances, with code `UI_WORLD_LABEL_OVERLAP`, both component IDs, the entities
they follow, a full `pair_count` and at most two example leaf pairs. Each leaf in
a following component carries `world_label` in report `nodes`. The groups share
the existing evidence budget (`max_layout_findings`) with declared backgrounds,
declared overlays and exact-pair records; every pair still counts toward the
comparison budget.

The rule is structural. A world label's position comes from its entity and the
camera, the way Unity's `WorldToScreenPoint` labels do, not from the screen
layout, so screen layout rules cannot be satisfied between two of them. Nothing
an author writes turns it on: there is no flag, field or policy entry.

Everything else keeps the existing rule:

- a world label against any node that does not follow an entity (windows, HUD,
  buttons, minimap, a hint placed at computed screen coordinates);
- leaves inside one world label, whose layout the author does control;
- ordinary text and controls anywhere.

An exact-pair policy entry naming two leaves of different world labels is
stale, like a pair a typed background declaration already covers.

## Alternatives and consequences

A `layer` or `world_label=true` flag on any component would let a HUD or window
claim the exemption and become a general switch for waiving text collisions.
Letting exact-pair policies approve text/text pairs between labels would need
one entry per pair of people who happen to stand together in a fixture, and
would weaken the text/button guarantee for every other node. Exempting any node
inside a following component from all checks would hide labels covering
windows, which `presented_ui` was added to find.

Games whose head hints should cross labels freely must author those hints with
`follow`; a hint republished at screen coordinates each frame is an ordinary
node. Readability of crossing labels is the game's visual judgement, checked in
the official player, not by this inspector.
