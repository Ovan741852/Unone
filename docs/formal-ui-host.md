# Formal UI host contract

Ownership: Core supplies the reusable resolved UI tree, semantic input and layout diagnostics. Host adapters render and route input. Game Luau owns screens, transitions, actions, artwork and gameplay. No viewer/editor service is required. MVVM remains optional.

## Portable presentation

Since UI contract v2 (2026-09-20), all three projections (Canvas, developer DOM,
native) support one-image/one-node nine-slice. The fixed 256-node gate is replaced
by a shared configurable budget. See [authoring, diagnostics and verification](ui-slice-and-budget.md).
Native draws words letter by letter from a texture of their own
([how it is kept](decisions/0069-letters-are-kept-in-one-texture-packed-again-when-full.md)), and CPU-rasterizes each other changed leaf into its own GPU atlas tile. The atlas is as
large as what is painted into it needs, 1024 to 4096 pixels a side: most pages show pictures and
letters, which have places of their own, and paint nothing. The GPU works out no more for a part of
the page than it needs ([how](decisions/0071-a-page-is-painted-with-no-more-than-each-part-needs.md)). A larger
capacity is not a guarantee that thousands of changing panels redraw at 60 FPS.

The official Web player draws text, buttons, image skins, semantic controls,
decorative panels, image batches and nested `component` leaves with three.js in
the render pipeline's `ui` stage, inside the same WebGL frame as the world
(`web/renderer/ui-gpu.js`). One instanced quad shader draws rounded fills,
borders, images, nine-slices and image batches in painter order; a draw call
ends only where the texture changes. The browser font engine rasterizes each
text block once into an atlas page and only changed blocks are uploaded; the
geometry is rebuilt only when the composition changes. A block is known by its
text, style and size, not by its node: what a page showed before is still there
when the player comes back. A label that zooms is stretched from the pixels it
has and painted sharp when it rests. In play, a page that brings more new text
and pictures than one frame can take is prepared over the next frames while the
page before it stays on screen (at most 1.5 s; stepped and frozen frames wait
for everything). Leaf `opacity` multiplies
each of the leaf's quads rather than compositing the leaf offscreen.
`web/shared/canvas-ui.mjs` owns layout, validation, pointer routing, assets and
diagnostics for that pass, and still paints Canvas2D for tool and preview hosts
that pass it a 2D canvas. It creates no DOM game controls. Native rasterizes each
supported leaf into its own tile of a GPU atlas, only when that leaf or the
surface size changes, and wgpu draws the tiles in leaf order after the world
with one instanced call per texture; a changing label re-rasterizes one tile. Rectangles are resolved
screen coordinates, 0–100, y-up; component wrappers do not transform them again.
The [shared typography and box style contract](ui-styling.md) extends these
existing leaves; game/SDK component functions remain the composition boundary.

Portable artwork includes PNG, JPEG, WebP, [KTX2](ktx2-textures.md) and the native static SVG subset. Native accepts
`.svg` shapes, paths, gradients, internal references, masks/clips and inline
presentation attributes at the current surface resolution. Script, animation,
foreignObject, nested images, stylesheet elements and external references fail
with an asset/source-specific diagnostic. SVG is limited to 8 MiB and 10000 XML
nodes; it is not complete browser SVG/CSS. An image leaf paints its SVG once, as large as it is shown, and is
a picture like the others from then on: moving, stretching or fading it repaints nothing. One that grows is
shown as it is until it is painted again beside the frames; a game run by a tool has it sharp in every frame.
Image fit supports contain, cover and stretch. Existing buttons can now paint a
typed background/border as well as text; image skins and nine-slice still compose
beside semantic controls. The SDK checks the selected runtime's image capability
declaration before allowing native JPEG, WebP, KTX2 or SVG export.

Both hosts route pointer actions to interactive rectangles in reverse leaf order.
Text, image and decorative panel leaves pass through to a button/combobox behind
them; without an interactive hit they do not capture world input. Hit regions
are rectangular, including transparent or rounded corners, rather than
alpha-aware. Captured release/movement cannot fall through after a screen
transition. Semantic down/up edges survive taps between frames, and multiple
pointers holding one action release it only after the final release. Native
world pointer mapping follows Web Camera2D; game-specific 3D ground-plane raycasts
remain gameplay policy. Scroll content has its separate Web routing contract.

Native limits: camera3d is still required by the existing world renderer; audio/effect event presentation and whole-game/mobile UI acceptance are separate work. The native surface clamps to 8192 pixels per edge and the device texture limit. It rerasterizes/uploads only when tree or size changes, but a changing full-screen UI can be expensive: native reports `ui_raster` CPU time and upload bytes. These are not GPU timing or leak proofs.

## Fonts

Hosts use installed fonts by default; glyph availability and exact metrics can
differ. An iPhone's own Chinese font cannot be read by an app: characters that the Japanese and Korean ones lack are missing
there unless the game brings a font or the embedding app lends one (`unone_player_lend_fonts`). Declare licensed project fonts in `player.presentation.json` (exported
as `content/presentation.json`):

```json
{"ui":{"font_family":"Game UI","fonts":[{"family":"Game UI","source":"fonts/body.ttf","weight":400},{"family":"Game UI","source":"fonts/semibold.ttf","weight":600}]}}
```

Export copies declared TTF/OTF files; Web waits for FontFace loading and native
registers the same family/weight aliases in its font database. Catalog family
names can differ from internal metadata. The older `font_source` declaration
remains supported; native reports unsupported font formats explicitly. Styled
leaves have explicit font size, weight, line height, spacing, color, alignment,
wrapping and clipping/ellipsis controls. A fixed size never shrinks to fit.
Unstyled leaves retain legacy fitting behavior. Font rights belong to the
project, and glyph fallback/rasterizer differences still require target visual
acceptance. See [defaults, limits and examples](ui-styling.md).

## Intentional art overlaps without disabling strict checks

For reusable component backgrounds, declare intent inside the Luau function that
returns the existing component tree. An earlier `image` or `panel` leaf may have
`background_for={component="ancestor_id"}`; the ID must name an actual component
ancestor in the same coordinate space. `background_for={screen=true}` instead
declares a background in screen coordinates. Exactly one scope is required, and
the background rectangle must fit that scope. A component name, sibling ID,
unrelated component or cross-scroll ancestor cannot stand in for that scope.

Strict inspection exempts only later descendants of the declared scope whose
entire rectangles fit within the background. Foreground collisions, partial
coverage, siblings outside a component scope and later backgrounds occluding
earlier leaves still produce findings. Scope metadata changes neither rendering
order nor input, placement, clipping or style inheritance. See the
[reusable card example](ui-styling.md#reuse-existing-components).
Accepted scoped pairs are summarized in `declared_backgrounds`, one group per
actual authored background leaf and declared scope owner. Each group exposes
`background`, its zero-based `background_node_index` in report `nodes`, the typed
`scope`, the full `pair_count`, and at most two later leaf ID `examples`. Every
counted pair still passes the same paint-order, scope and rectangle-containment
checks; aggregation changes diagnostic output only. Reusing a component type or
retained artwork resource does not merge distinct authored backgrounds.

The declaration travels with each component instance, so ordinary card
backgrounds do not require an external policy naming every internal leaf.
Version-1 exact-pair policies remain supported for deliberately layered artwork,
including slider skins that do not meet scoped containment.
`game ui preview --strict --overlap-policy policy.json` accepts those exact ordered pairs:

```json
{"version":1,"screens":{"menu":[{"behind":"start_art","front":"start_button","reason":"PNG artwork beneath transparent input target"}]}}
```

MCP `unone_ui_preview` accepts the same object as `overlap_policy`. The screen key
is the root UI ID. Only an existing overlapping pair with an earlier image or
decorative panel behind the foreground node is waived. Missing/stale pairs,
reversed order, empty reasons and unknown fields fail. Text/button and
button/button collisions cannot be waived by this artwork policy. Approved pairs
remain in `allowed_overlaps` as `UI_INTENTIONAL_ART_OVERLAP`; remaining findings
still determine readability. A panel's background is not a reason to disable
unrelated overlap checks.

### World labels may cross one another

A world label is a component that follows an entity (`ui.component({...,
follow={entity=..., y=...}})`; see [labels that follow an
entity](ui-components.md#labels-that-follow-an-entity)): a name under a
person's feet, a trade over their head, a quest mark, a workstation plate. It is
drawn where its entity projects through the camera, like Unity's
`WorldToScreenPoint` labels, not where a screen layout puts it. Two people who
stand close together put their labels over each other just as their sprites
overlap, and moving or hiding one label to dodge the other would detach it from
its entity. Screen layout rules cannot be satisfied there, so they do not apply
between labels.

Strict inspection therefore reports an overlap between leaves of two *different*
following components as evidence, not a finding. `world_label_overlaps` holds one
group per ordered pair of actual component instances: `code`
(`UI_WORLD_LABEL_OVERLAP`), both component IDs in paint order, the entities they
follow, the full `pair_count` and at most two example leaf ID pairs. Every leaf
drawn in a following component also carries `world_label`, its component's ID,
in report `nodes`. Such overlaps never make a screen unreadable and never fail
`--strict`, `game verify` or `game project prepare`.

This is a structural rule, not a waiver: no flag, field or policy entry turns it
on, and it covers nothing else. These still fail as `UI_NODES_OVERLAP`:

- a world label against a window, HUD, button or any other node that does not
  follow an entity, in either paint order;
- two leaves inside one world label (that label's own layout);
- two ordinary texts, or text and a button, anywhere.

A hint that should cross labels freely, such as a mark over a head, counts only
if it follows its entity itself; a hint placed at computed screen coordinates is
an ordinary node. A following component cannot hold a button, so a clickable
hint draws its art in the following component and takes its click on an
ordinary `input_region`, which has no paint and is compared only with other
interactive nodes. An exact-pair policy entry that names two leaves of different
world labels is stale (`UI_OVERLAP_POLICY_STALE`): the pair is not a finding to
approve, so remove it. Each label's own paper still needs `background_for` or an
exact pair, as before. See [ADR 0056](decisions/0056-world-labels-cross.md).

### Evidence budget

Declared-background groups, decorative-overlay groups, world-label groups and
exact-pair policy records share one bounded evidence budget:
`declared_backgrounds.length + declared_overlays.length +
world_label_overlaps.length + allowed_overlaps.length` cannot exceed
`max_layout_findings` from the UI contract. A group's `pair_count` does not
consume another output record for each checked descendant. Findings retain their
independent limit, and every pair still counts toward `max_layout_comparisons`;
there is no subtree or geometry-check exemption.
Exceeding it returns `UI_LAYOUT_WORK_LIMIT`; it cannot turn an incomplete
inspection into a pass. Repeated ordered policy pairs produce one entry using
the first reason; every supplied reason must still be nonempty. A policy error
leaves the report unchanged. Remove old exact pairs that a typed declaration
already covers: they are stale rather than a second approval of the same pair.

## Build and acceptance

Use matching CLI and host templates. Missing export templates now report `PLAYER_TEMPLATE_MISSING` with the actual path. The parity wrapper runs its child from the tool repository, not the game's working directory. Long clean builds can use `verify-player-parity.mjs --timeout-ms 600000` or `build-web-live.ps1 -ParityTimeoutMs 600000`. Timeout/signal failures retain structured process evidence even when output is empty.

Verified on 2026-09-10: Canvas router/render unit tests; CLI and strict-layout tests; native input unit tests; explicit real-GPU PNG alpha/CJK/transparent-button overlay smoke. The GPU smoke is intentionally opt-in (`cargo test --manifest-path crates/unone-native-player/Cargo.toml --lib gpu_png_cjk -- --ignored --nocapture`).

YesSir reports nine strict-layout screens, three browser sizes with real pointer interaction, and 19 native/WASM logic parity cases passing. Its game-specific evidence stays in its repository (`tests/formal-layout`, `tests/formal-ui-browser.json`, `FORMAL-UI.md`). Logic parity and this renderer smoke do not certify native whole-game presentation or mobile performance.

Final Claude source review found no actionable blocker/high defects after the texture-limit, world-pointer and lifecycle fixes. Root `cargo test --workspace`, standalone native unit tests, explicit native GPU smoke, and six Node adapter/process tests passed. Windows release runtime was handed to YesSir at `target/formal-ui-native-runtime-v2`; executable SHA-256: `fe266f06d8e6a9618c41584804f83cda6187e67ee8a8ee32468699e3420456c3` (built from the working changes, not a clean released SDK).

YesSir's reported improvement: one Luau semantic UI tree now connects the official renderer, held actions and auditable strict layout, replacing separate DOM controls/hit testing. Remaining largest friction: assembling a compatible CLI/runtime/templates/plugin set. Exact-path export errors and deterministic wrapper cwd help, but an integrated source/version/hash/capability resolver and published verified combinations remain future work.

Follow-up SVG/SDK testing, including the native presentation-file packaging fix, is recorded in [the compatibility ledger](reviews/2026-09-10-svg-sdk.md). Prefer that ledger over rerunning the earlier PNG-only acceptance or treating its runtime as SVG-capable.
