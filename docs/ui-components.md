# Official shared UI package

`@unone/ui` is the official, versioned pure Luau component package bundled with
Unone Core and the portable SDK. It constructs the existing typed UI tree for
`api.ui.setRoot`; the official Web/native players render that tree. Start here
for shared components, button components, card components and theme styles.
The project owns themes, content, application state, action meanings and geometry.
For an interactive numeric slider, start with `createSlider`: the official
control owns reusable drag/value mechanics, while the project decides what that
value means. For responsive composition, use `createResponsiveLayout` to share
breakpoint selection and row/column/grid geometry from authored definitions;
see [the typed responsive guide](ui-responsive.md).

## Discover and declare

```powershell
game api search "UI package"
game api search "shared components"
game api search "button component"
game api search "card component"
game api search "官方UI套件"
game api search "共用元件"
game api search "主題樣式"
game api search "create button"
game api search "slider component"
game api search "slider drag"
game api search "slider value"
game api search "滑桿拖曳"
game api search "scroll inertia"
game api search "捲動慣性"
game api search "responsive layout"
game api search "自適應排版"
game api search "下拉選單"
game api search "virtual list"
game api search "button click"
game api search "按下瞬間"
game api describe ui.components.info
game api describe ui.components.create
game api describe ui.components.button
game api describe ui.components.createSlider
game api describe ui.components.createResponsiveLayout
game api describe input.wasPressed
game api typings
```

CLI and MCP discovery share the same index. These searches lead to actual
`ui.components.create` / `ui.components.info` entrypoints. Control queries lead
directly to callable `ui.components.button`, `createSlider`, `combobox`, `scrollView`,
`virtualList` or `virtualGrid` descriptors. `"responsive layout"`, `"breakpoints"`,
`"row column grid layout"` and `"自適應排版"` lead to
`ui.components.createResponsiveLayout`, with types and coordinates rather than a
bare viewport getter. `"button click"`, `"button pressed"`,
`"按鈕點擊"`, `"按钮点击"`, `"按一下"` and `"按下瞬間"` lead to
`input.wasPressed`; `"release"` / `"放開"` lead to `input.wasReleased`, while
`"hold"` / `"長按"` lead to `input.isDown`. `"UI types"` / `"UI 型別"`
discover the canonical type route, and `"component relative coordinates"`
explains the unchanged-coordinate contract. `"font size"`,
`"text alignment"` and `"border padding"` still lead to `ui.setRoot` and the
[style contract](ui-styling.md); `"card background"` and `"component overlap"`
explain the canonical background scope checks.

Declare the exact bundled version in `project.unone.json`:

```json
{
  "runtime_packages": {
    "@unone/ui": "0.6.0"
  }
}
```

This is a project configuration fragment; keep the project's other fields.
`api.ui.components.info()` returns `UiComponentsInfo`: the bundled manifest
metadata (`name`, `version`, `kind`, `entry`, `api`, `license`) plus `declared`.
This works before a project declares the package. The package name is `@unone/ui`
and its current version is `0.6.0`. Calling other package helpers without declaring the
package reports `UI_PACKAGE_NOT_DECLARED` with the required fix. Unknown package
names, unsupported versions and disabled declarations fail explicitly at load.
Use the version shipped with the selected Core/SDK; there is no npm installation,
`require` import, filesystem module loader or dynamic package download.

The engine 0.2.0 SDK ships `@unone/ui` 0.6.0. This package release changes ordinary
constructor outputs to recursively frozen values, including retained-content
`imageBatch` instance props. A project pinned to 0.5.0 must upgrade its exact
declaration and refresh the canonical typings. Upgrade the SDK, canonical typings and
the project's exact package declaration together. Existing game projects are
not rewritten automatically.

The SDK includes the package source, documentation and canonical Luau types in
its verified inventory. An older runtime without this package cannot satisfy
the declaration; SDK preflight rejects that mismatch. A passing authoring
`verify` / `prepare` alone does not prove the selected exported runtime supports
the package or that a player rendered the result. Refresh the SDK, regenerate
`game api typings`, prepare/export and inspect the official target player.
New `project init` entries already inline the current canonical type contract.

### What strict types do and do not prove

The low-level `slider(props)` leaf's `value`/`min`/`max`/`step`/`onChange` and combobox
`value`/`options`/`selected`/`onChange` are typed as absent (`never?`). They are not
binding APIs. Put numeric configuration on `createSlider(options)`, publish
`control.view(props)` and call `control.update(api.input)` in `Game.update`;
see [the complete slider lifecycle](#interactive-sliders). The project authors
combobox option nodes and selection rules. A callback in any of these fields
fails strict analysis; no `onChange` callback is needed for slider dragging.

Luau uses structural table types, not an exact object schema. Strict analysis
alone does not reject every unknown field or prove the conditional placement
rule. Always supply `rect` or `anchor` plus `size`, then run `verify` and inspect
the actual official player. Missing/mixed placement and unknown props are
rejected by the shared constructor/runtime validation. Do not cast to `any` to
bypass a diagnostic or treat a successful type check as a runnable UI proof.

A field set to JSON null is refused everywhere in the tree with
`UI_FIELD_NULL`, which names its path; leave the field out to leave it unset.
Retained image batch content refuses a null quad field the same way. Luau
tables cannot hold `nil`, so this only reaches UI written as JSON, such as a
test's expected `ui.equals`. A key a node's kind does not read is refused
with an error that lists exactly what that kind accepts.

## Keep the official types when upgrading

Use `EngineApi` for `Game.start`/`Game.update`, `UiApi` for the publication API,
`UiComponentKit` for a created kit, and `UiNode`, `UiScreen`, `UiStyle` and the
per-constructor props for authored data. These are the canonical types returned
by `game api typings`; do not maintain a second handwritten `EngineApi` or use
`ui:any` to bypass mismatches. For example:

```luau
function Game.update(api: EngineApi, dt: number)
    local ui: UiComponentKit = api.ui.components.create()
    local action: UiButtonNode = ui.button({id="apply",text="Apply",
        action="ApplySettings",rect={x=60,y=10,width=30,height=8}})
    api.ui.setRoot(ui.screen({id="settings",node="settings",children={action}}))
end
```

New project entry scripts contain an explicitly marked canonical block. After
upgrading the SDK, safely refresh that block while preserving the surrounding
game code:

```powershell
game --project <game-root> api typings --update-script gameplay.luau
```

This command requires exactly one own-line `-- BEGIN UNONE API TYPES` /
`-- END UNONE API TYPES` pair. It rejects missing, duplicate or malformed
markers without writing. For an older unmarked script, obtain the contract
with `game api typings`, review its initial integration and add the marker pair
around only that canonical block. `--output <file>` writes a complete type
contract file; never point it at an existing game entry script. It cannot be
combined with `--update-script`. Run strict Luau analysis and the project's
normal verify/prepare gates after refreshing. A compositor must preserve these
types when it inlines game fragments.

## Construct typed leaves and components

```luau
local ui: UiComponentKit = api.ui.components.create({
    text={font_size=2.4,text_align="start",color={0.9,0.95,1,1}},
    button={font_size=2,background={0.08,0.2,0.3,1},border_radius=0.6},
    panel={background={0.025,0.045,0.07,1},border_color={0.2,0.4,0.6,1},
        border_width=0.1,border_radius=1},
})

local function actionCard(id: string, x: number, title: string, action: string): UiComponentNode
    return ui.component({
        id=id,component="game.action_card",rect={x=x,y=30,width=35,height=45},
        surface={kind="panel"},
        children={
            ui.text({id=ui.id(id,"title"),text=title,
                rect={x=x+2,y=60,width=31,height=8}}),
            ui.button({id=ui.id(id,"action"),text="Open",action=action,
                rect={x=x+2,y=35,width=31,height=8}}),
        },
    })
end

api.ui.setRoot(ui.screen({id="menu",node="menu",children={
    actionCard("menu/inventory",10,"Inventory","OpenInventory"),
    actionCard("menu/settings",55,"Settings","OpenSettings"),
}}))
```

The numbers and action names above are project choices. The package supplies no
default palette, fonts, breakpoint policy, manager or business behavior. Its
opt-in responsive model resolves authored region trees; components never arrange
their children implicitly.
A custom Luau factory such as `actionCard` composes the official kit; existing
factories that return canonical nodes directly remain valid.

`create(theme?)` returns a `UiComponentKit` with these methods:

| Kit method | Result and input contract |
| --- | --- |
| `ui.text(props)` | `UiTextNode`; canonical text fields including `id`, `text`, placement and optional `style`. |
| `ui.button(props)` | `UiButtonNode`; canonical button fields including `id`, `text`, `action`, placement and optional `style`. |
| `ui.createSlider(options)` | `UiSliderControl`; persistent numeric control with `view`, `update`, `getValue`, `setValue` and `cancel`. Preferred interactive slider. |
| `ui.createResponsiveLayout<T>(options)` | `UiResponsiveLayout<T>`; create once, then pure `resolve(viewport,bounds?)` selects authored variants and returns named rectangles/viewports and typed values. [Full contract](ui-responsive.md). |
| `ui.slider(props)` | `UiSliderNode`; low-level compatible semantic leaf with `id`, optional `text`, `action`, placement and optional `style`. It does not create a numeric controller. |
| `ui.combobox(props)` | `UiComboBoxNode`; `id`, optional `text`, semantic `action`, optional `expanded`, placement and optional `style`. The project authors the option list and selected value. |
| `ui.panel(props)` | `UiPanelNode`; canonical decorative panel fields, placement, optional box style and `background_for`. |
| `ui.image(props)` | `UiImageNode`; canonical image fields including `asset`, placement, optional `fit`/`slice`/`alt`, box style and `background_for`. |
| `ui.component(props)` | `UiComponentNode`; `id`, `component`, placement, optional `children` and `surface`. |
| `ui.screen(props)` | `UiScreen`; `id`, `node`, `children` and optional `budget`. A root has no placement or style; call `api.ui.setRoot(root)` explicitly. A screen is itself a node that holds the page, so `children` needs at least one node: `setRoot` refuses an empty screen with `UI_SCREEN_EMPTY`. |
| `ui.scrollView(options)` | `UiScrollNode`; delegates to the existing finite-content helper with unchanged `UiScrollOptions`. |
| `ui.virtualList(options)` | `UiScrollNode`; delegates to the existing registered virtual-list helper with `UiVirtualOptions<T>`. |
| `ui.virtualGrid(options)` | `UiScrollNode`; delegates to the existing registered virtual-grid helper with `UiVirtualGridOptions<T>`. |
| `ui.id(instanceId,role)` | Stable `instanceId.."/"..escapedRole` string; role escapes `%` as `%25` and `/` as `%2F`. Both inputs must be non-empty. Also available as `api.ui.components.id`. |
| `ui.composeStyle(base?,override?)` | A fresh `UiStyle`; also available as `api.ui.components.composeStyle`. |

For virtual rows, use `UiVirtualOptions<ProjectRow>` or
`UiVirtualGridOptions<ProjectRow>` to check project-specific fields in `key` and
`renderItem` callbacks. Both the kit and legacy helper methods preserve the row
type. Bare options retain the previous `any` default for compatibility; prefer an
explicit row type for new code.

Every constructor above also exists directly on `api.ui.components`, with the
same props and no theme defaults: `api.ui.components.button({...})` is valid.
Use a created kit when sharing a theme, or module constructors when no theme is
needed. `api.ui.component` does not exist. Props omit `kind`; each constructor chooses its
canonical kind. Placement is **flattened**: pass `rect={...}` or both
`anchor="top_right",size={...}` directly on props, exactly as in `UiPlacement`.
A nested `placement` table, missing placement, or both forms is invalid for a
leaf/component. Responsive geometry is an explicit model result passed to these
placement fields, never a `layout` prop on a component. `createSlider` takes control configuration, and its `view`
requires an explicit `rect` in the current coordinate space. `screen` instead uses root props, and scroll wrappers retain
their `viewport` options. All canonical leaf fields remain available; virtual
wrappers retain the existing engine-managed scroll registry and add no gameplay
state or manager.

Components do not transform child coordinates. A component at `x=40` with a
child at `x=5` still places that child at stage `x=5`, outside the component; it
does not place it at `x=45`. In stage space children keep 0..100 coordinates with
y pointing up. Scroll content instead uses local top-left coordinates with y
pointing down; its viewport belongs to the containing coordinate space. Follow
[the scroll contract](ui-scroll.md) rather than adding a component-relative
transform. Child order is retained. Call
`responsiveModel.resolve(api.ui.getViewport())` in the project's pure View, then
use `result.rect(id)` for leaves and `result.viewport(id)` for scroll helpers.
Declare semantic groups and thresholds once; the official package performs the
shared selection and region arithmetic. Stage/scroll choice is explicit on the
model and does not transform a UI node. Read [responsive layouts](ui-responsive.md)
for fixed/grow sizing, equal-cell grids, padding/gaps, typed values and diagnostics.

## Read semantic actions

Buttons and comboboxes publish their `action` through the existing input system.
The same action can come from a mapped key or a headless test. Read it in
`Game.update` rather than passing an `onClick` function:

```luau
if api.input.wasPressed("ApplySettings") then
    applySettings() -- project-owned model change
end
if api.input.isDown("MoveRight") then
    moveRight(dt) -- project-owned continuous behavior
end
if api.input.wasReleased("Charge") then
    releaseCharge() -- project-owned release behavior
end
```

`wasPressed(action)` means down now and not down in the previous successful
tick; `wasReleased(action)` means up now and down previously. `isDown(action)`
means held now. All reads are non-consuming and stable within an update, so two
readers see the same edge. Only successful ticks advance the prior snapshot;
rendering, observations and virtual-scroll requests do not. Initially actions
are released, and omitted actions are released on the next input snapshot.
These are snapshot transitions, not a queued OS-event stream: an entire pulse
between snapshots is not buffered. Keep action meanings, selected options,
application model changes and screen transitions in project Luau. The kit does
not install callbacks or automatically modify an application model. A combobox's
`expanded` flag and option nodes remain authored state.

For a large discrete command scanner, `api.input.hasPressedActions()` is an
O(1), non-consuming test of that exact `wasPressed` snapshot. It is true when
at least one semantic action has a press edge, including existing host-mapped
keys and projected UI actions. It takes no arguments or options. For example:

```luau
if api.input.hasPressedActions() then
    scanDiscreteCommands(api.input) -- project-owned wasPressed dispatch
end
```

Gate only that press scanner. Held-only and release-only frames return false;
pointer movement, raw physical events, slider changes and text edits do not
create semantic press edges themselves. Continue held/release, pointer/drag,
text and slider processing normally. Repeated reads never consume input.
Failures and reload retain the same published edge snapshot as `wasPressed`;
a fresh runtime starts with no presses. Search `"any pressed action"` or
`"是否有按下動作"` to discover this query.

## Interactive sliders

Use `api.ui.components.createSlider(options)` or the same method on a themed
kit. Its stable ID must fit 1024 UTF-8 bytes. Create a control once in `Game.start` and retain it across updates; do not
recreate it while publishing a view or rendering a virtual row. Use canonical
`UiSliderControl`, `UiSliderOptions`, `UiSliderViewProps` and `UiSliderUpdate`
from `game api typings`.

The following is a complete entry body after the canonical type block. Its
rectangles, colors and initial setting are project choices. The separate track
panel demonstrates reusing the same rectangle for art and interaction; the
package does not invent a skin or arrange the controls.

```luau
local Game = {}
local kit: UiComponentKit? = nil
local gain: UiSliderControl? = nil
local volume = 72
local track: UiRect = {x=12,y=38,width=76,height=0.6}

local function publish(api: EngineApi)
    local ui = kit
    local control = gain
    assert(ui ~= nil and control ~= nil)
    local children: {UiNode} = {
        ui.panel({id="master_gain/track",rect=track,
            style={background={0.2,0.4,0.5,1},border_width=0}}),
        control.view({rect={x=12,y=42,width=76,height=8},trackRect=track,
            text="Master level: "..tostring(volume).."%"}),
        ui.button({id="reset_gain",action="ResetGain",text="Reset",
            rect={x=12,y=20,width=25,height=8}}),
    }
    api.ui.setRoot(ui.screen({id="audio_settings",node="settings",children=children}))
end

function Game.start(api: EngineApi)
    local ui = api.ui.components.create({slider={font_size=2,text_align="start"}})
    kit = ui
    gain = ui.createSlider({id="master_gain",value=volume,min=0,max=100,step=1})
    publish(api)
end

function Game.update(api: EngineApi, _dt: number)
    local control = gain
    assert(control ~= nil)
    local result: UiSliderUpdate = control.update(api.input)
    volume = result.value -- Apply this to the project's setting/model as needed.
    if api.input.wasPressed("ResetGain") then
        control.setValue(72)
        volume = control.getValue()
    end
    publish(api)
end

return Game
```

`createSlider` requires a stable nonblank `id` and finite initial `value`.
`min=0` and `max=1` are the defaults; `max` must exceed `min` with a finite
range. `step` is optional, positive and finite. Values are clamped and rounded
to the nearest step measured from `min`; both exact endpoints remain reachable
when the range is not divisible by the step. Omit `step` for continuous values.
Use `axis="vertical"` for a vertical track and `reverse=true` to invert the
direction; defaults are `axis="horizontal"` and `reverse=false`. After host
projection, horizontal values increase to the right and vertical values increase
upward before applying `reverse`.

`view({rect=...,trackRect=...,text=...,style=...,enabled=...,action=...,hitPadding=...})`
returns a `UiSliderNode`. It copies the explicit rectangles and themed slider
style, without changing the control's value or advancing interaction. `rect`
is required and locates the semantic label/field; `trackRect` defaults to `rect`.
Supply the rectangle used by the visible track when the skin places it
elsewhere. `hitPadding` defaults to `0.65`, must be finite and non-negative,
and expands all four track edges for input only. The final hit region contains
both this padded track and the field. These distances use the current rectangle
coordinate units, not CSS pixels or style vertical units: stage rectangles are
0..100/y-up, and scroll content is local top-left/y-down. Keep field, track and
padding within that coordinate space's valid bounds.

`enabled` defaults to `true`; `action` defaults to the control ID and is semantic
metadata, not a button-press binding for value changes. The official host projects
the field, track and hit region together, applies scroll clipping and foreground
hit testing, and captures the pointer until release or cancellation. Projects
do not duplicate pointer-down bookkeeping, screen-to-local conversion or drag
mapping. Keep geometry/configuration stable during a drag: removal, disablement,
viewport/clip or interaction-geometry changes cancel capture; text, style and
value updates do not.

Call `update(api.input)` once per control in `Game.update`. It reads the host's
non-consuming `getSliderInteraction(id)` snapshot and returns `value`, `changed`,
`dragging`, `started`, `released` and `cancelled`. Phase/ratio snapshots are stable
within the successful tick and absent on a later tick without new input; absence
does not end an active drag. A cancel never applies its ratio. Multiple readers
may inspect the input snapshot; they should not call the stateful control's
`update` repeatedly. `getValue()` is safe for repeated reads.

Use `setValue(number)` for an explicit model reset or external setting change;
it applies the same clamp/step policy. `setValue` and `cancel()` stop the current
control drag and ignore its remaining held drag/end snapshots until a new start.
Do not call `setValue` every frame to echo the control's own value. Virtual-list
controls must retain stable models by item key, update them during `Game.update`,
and call only `view` from UI-pure `renderItem` callbacks. Materialization must
never advance input or mutate project state.

The old `slider(props)` remains a low-level semantic constructor. Its
`value`/`min`/`max`/`step` and callbacks are unsupported; it does not create this
controller. New numeric controls should use `createSlider`, and skins can still
compose ordinary official panels/images around its view. Verify real dragging
on the visible track, movement outside the field, release/cancel and sliders
inside clipped scroll content on the intended official host.

### Scroll wrappers

Both the module and themed kit expose the same existing helpers. For example,
`ui.scrollView({id="help",viewport={left=10,top=10,width=80,height=80},content={}})`
uses the same options as `api.ui.scrollView`. The legacy `api.ui.scrollView`,
`virtualList` and `virtualGrid` entrypoints remain compatible. Container wrappers
have no theme `style`; virtual `renderItem` callbacks remain UI-pure, use stable
keys and return local nodes. Scrolling does not run `Game.update`. Current
native/legacy DOM hosts reject scrolling explicitly; package wrappers do not
expand host support.

Scroll helpers support optional drag inertia on the official Web host:

```luau
local list = ui.scrollView({id="help",viewport={left=10,top=10,width=80,height=60},
    content=helpNodes,inertia=true,deceleration=8})
```

The default is `inertia=false`; `deceleration=8` is the default exponential
velocity decay in inverse seconds, with a finite allowed range `0 < value <= 100`.
Higher values stop sooner. The same options exist on `virtualList` and
`virtualGrid`. Offsets remain clamped: there is no elastic overscroll or bounce.
See [scroll input, inertia and lifecycle](ui-scroll.md) for cancellation,
virtualization and host limits. Search `"scroll inertia"`, `"deceleration"`,
`"捲動慣性"` or `"慣性捲動"` to discover `ui.components.scrollView`.

## Theme copying and surfaces

`theme: UiComponentsTheme` accepts only optional `text`, `button`, `panel`, `image`,
`slider` and `combobox` `UiStyle`
defaults. There is no component-level style inheritance. A kit snapshots its
defaults once; explicit leaf fields win. Padding merges by edge, while RGBA arrays
replace as a whole. Neither style input, the theme, props nor an earlier result
is mutated. An omitted theme/style leaves `style`
omitted and retains canonical legacy fitting; an explicit empty style selects
[explicit typography defaults](ui-styling.md#coordinates-and-defaults).

Ordinary constructor outputs and `composeStyle` results are recursively frozen:
node fields, rectangles, styles, padding, RGBA arrays and child arrays cannot be
edited after construction. Build a new result when its data changes. Mutable
authored props remain borrowed inputs: the package neither freezes nor retains
them. Previously owned immutable subtrees may be shared across results instead
of copied again. A caller's `table.freeze`, an authored ID or matching contents
does not grant that ownership. Private reuse metadata contains only expanded
work/depth values and uses weak keys; every occurrence still consumes the same
copy budget, even when a subtree appears more than once.

A constructor called again with the same ID and identical props returns its
previous result, the same frozen node, while that node is still referenced (the
published tree keeps it). A UI rebuilt in every update therefore copies and
allocates nothing for its unchanged parts, and Core skips converting and
validating a republished root it already built for the current viewport. A new
root costs only what changed: every frozen node `setRoot` is given again at
the same place keeps the check it passed, so one changed text converts and
checks that text and the components above it, not the rest of the screen (see
[what a republish costs](profiling.md#what-a-republish-costs)).
Results are remembered weakly: nothing the author dropped is kept.

What makes a node come back unchanged: the same constructor, the same ID, and
props equal to the last ones for that ID. Numbers compare exactly (0 and -0
differ), plain tables by their contents, and a node from the kit by identity
(the same frozen node). A live virtual handle matches only itself (rawequal),
never a table with the same contents. `virtualList` and `virtualGrid` called
again with the same ID, keys, sizes and options, whose visible rows render
the same, return the very same handle; later rows render with the latest
call's `items` and `renderItem`. So a window holding a list, and the screen
holding the window, come back unchanged too, and the game can skip `setRoot`.
Other keys, sizes, options or visible rows make a new handle, and so a new
holder. `scrollView` comes back like any other constructor.

A node that holds a live handle is frozen, but Core never takes it as
unchanged: every publication converts the path from the screen down to the
handle (the frozen subtrees beside it are reused), so what is shown is what the
handle holds now. Scrolling needs nothing from the game: when the host asks
for other rows, the helper renders them into the handle and publishes the last
root itself. Publish whenever the root you built is another table: a handle
that was built but never published does not receive scrolled rows.

When the props for that ID did change, the new node still shares every table
that did not: text that moves in every update gets a new node and rectangle,
and keeps the style, colour and padding of its previous node. Since props are
copied, one set of mutable tables can carry many such nodes; set its fields
and call the constructor again for each. Props that inherit through a
metatable are not remembered.

Use `UiRectInput`, `UiStyleInput`, `UiImageQuadInput` and
`UiImageBatchDefinitionInput` for mutable authored builders. Constructor parameters
accept these mutable values and existing readonly styles/children. For example:

```luau
local rect: UiRectInput = {x=10,y=20,width=30,height=8}
local style: UiStyleInput = {color={1,1,1,1},padding={left=1}}
local first = kit.text({id="first",rect=rect,style=style,text="First"})
rect.y = 30
style.color = {1,0.8,0.2,1}
local second = kit.text({id="second",rect=rect,style=style,text="Second"})
local children: {UiNode} = {first}
table.insert(children,second) -- the authored array is still mutable
local screen = kit.screen({id="screen",node="main",children=children})
for _,child in screen.children do -- readonly UiReadArray<UiNode>
    print(child.id)
end
```

Luau 0.734 and 0.743 accept recursive readonly record/indexer types. Their
`ipairs` builtin typing requires writable arrays in some cases; use generalized
iteration as above. Their analyzers also allow some mutating builtins, including
`table.clear`, through readonly views, and do not infer readonly types merely from
`table.freeze`. Runtime freezing is the ownership authority; type checking does
not prove that every attempted mutation was rejected statically.

Nodes returned by the official
`virtualList` and `virtualGrid` helpers are engine-managed live handles: the
composer preserves their exact registered identity so later viewport requests
update the published tree. Do not clone or manually mutate those handles. The
exception is recognized by the engine's private registry, not by a node name or
an ID pattern. Their public `UiScrollNode` type is readonly; the helper alone
owns mutation. Live handles are not recursively frozen; manual edits violate the
contract, and analyzer builtin gaps do not provide runtime protection for them.
An ordinary component/screen containing such a handle freezes
its copied envelope but is never granted pure-subtree reuse. Ordinary package
`scrollView` results are copied, frozen snapshots. Slider controllers and layout
models retain their existing mutable state/lifecycle; their ordinary `view`
nodes are frozen values. Existing
[scroll lifecycle and purity rules](ui-scroll.md) continue to apply.
The private identity probe reads the raw ID and checks the registered object;
it does not invoke authored `__index` getters while copying ordinary data.

```luau
local base: UiStyleInput = {padding={left=1,right=1},color={1,1,1,1}}
local variant = ui.composeStyle(base,{padding={right=2},color={1,0.8,0.2,1}})
-- variant padding is left=1,right=2; base stays mutable, variant is frozen.
```

A component's optional `surface` chooses `kind="panel"` or `kind="image"` and
accepts that kind's canonical `style`, `asset`, `fit`, `slice` and `alt` fields as
applicable. Image surfaces require an asset. The helper prepends one background
leaf with ID `id.."/surface"`, copies the component's explicit placement unchanged,
and adds `background_for={component=id}`. The remaining children keep their
coordinates and order. Reserve that generated ID when choosing child roles.
Omitting `surface` adds no background node.

The surface is ordinary canonical data. `setRoot` checks its ancestor, coordinate
space and bounds; strict preview exempts only later fully contained descendants.
Foreground collisions, partial coverage, unrelated siblings and later occlusion
still fail inspection. See [explicit background scopes](ui-styling.md#explicit-background-scopes).
The helper does not move, resize, clip, auto-layout or weaken overlap checks.
Canonical styles, bounds, image slicing and node budgets remain authoritative.

### Ordered image artwork

`ui.imageBatch({id,rect,quads,background_for?})` constructs an explicit drawing
layer of stretch images. Each quad has `asset`, `rect`, optional `source` pixel
crop, optional `opacity` in 0..1 and optional `tint={r,g,b}` (three values in
0..1 that multiply the texture's colour, alpha unchanged; omitted means white).
Quad rectangles use the same coordinate space as the batch and must fit its
rectangle. Array order is paint order. See
[quad tint](ui-slice-and-budget.md#retained-image-artwork) for host details.

```lua
local scenery = ui.imageBatch({id="scenery",rect={x=0,y=0,width=100,height=100},
    background_for={screen=true},quads={
        {asset="texture://grass",rect={x=10,y=20,width=8,height=4}},
        {asset="texture://cloud",rect={x=12,y=21,width=8,height=5},opacity=.8},
        {asset="texture://cloud",rect={x=30,y=22,width=8,height=5},tint={1,.6,.4}},
    }})
```

This is noninteractive artwork, not a container for text, controls, actions,
callbacks or arbitrary node payloads. Every quad is validated and consumes the
ordinary UI node budget. Strict layout inspects the composite's relationships
with other UI leaves; the explicitly ordered image array is a drawing surface,
so its internal artwork is not treated as a set of independently laid out
controls. No overlap evidence limit is raised. Keep text and controls as normal
nodes so their layout and hit testing remain inspectable.

This new node requires matching native and Web runtimes with image-batch
support; updating JavaScript alone is insufficient. The official renderers
include every quad asset in their normal image lifetime management.

### Retained artwork and camera movement

Use an immutable logical resource when many images move together. Define it in
`Game.start` or when content changes, then publish a small reference in the pure
View. The engine constructs geometry, consecutive texture runs and material
state. Games do not build GPU buffers or regroup A/B/A textures.

```luau
-- Mutation phase, once per changed resource content:
api.ui.imageBatch.define("scenery", {
    bounds={x=0,y=0,width=200,height=100},
    quads={
        {asset="texture://atlas",rect={x=10,y=20,width=8,height=4},
         source={x=32,y=16,width=64,height=32}},
    },
})

-- Pure View; retain local artwork and change only this placement:
local artwork = kit.imageBatch({
    id="world-scenery",content="scenery",rect=viewportRect,
    transform={a=zoom,b=0,c=0,d=zoom,tx=panX,ty=panY},
})
```

`bounds` and quad rectangles are local y-up coordinates. The optional transform
defaults to identity and maps to stage y-up:
`x'=a*x+c*y+tx`, `y'=b*x+d*y+ty`. The node's `rect` is an explicit stage clip and
layout bound; it is not an origin or an implicit scale. Source rectangles are
top-left image pixels. Array/node order, crop and per-quad alpha remain explicit.
Ordinary artwork uses encoded-color linear sampling and source-over compositing;
expert projected meshes remain a separate capability.

Set optional `pixel_snap=true` only when final rectangle edges must align with
physical framebuffer pixels. It rounds after the transform, with halfway values
away from zero, independently at the actual X/Y framebuffer resolution. Shared
edges stay shared; UVs/crops and the node's unsnapped clip do not change. A
rectangle collapsed by rounding draws nothing. This mode requires an
axis-aligned transform (`b=c=0`), including reflection/zero scale. Other transforms
fail `UI_IMAGE_BATCH_PIXEL_SNAP_TRANSFORM`; malformed values fail
`UI_IMAGE_BATCH_PIXEL_SNAP`. The default false retains subpixel placement.
This is a rendering choice, not a layout or simulation transform. It is also
accepted by inline `imageBatch` nodes. GPU positions/uniforms use ordinary f32
precision: arbitrary f64 values extremely close to a half-pixel threshold can
choose the adjacent pixel compared with Canvas f64 arithmetic. Camera placement
is composed in physical units before upload; no hidden rounding epsilon is added.

`define` validates and copies the complete supplied content even when equal;
do not call it per frame for unchanged artwork. The registry holds at most 256
resources, 16 MiB encoded JSON per resource and 32 MiB total; normal UI budgets
also count referenced quads and strings. A failed definition/tree replacement
leaves the current publication intact. A scene reset releases registry ownership.
Drop tree references before `api.ui.imageBatch.remove(id)`; in-use removal fails
`UI_IMAGE_BATCH_IN_USE`, and otherwise returns whether the resource existed.
Old immutable snapshots may retain their own generation until released.

The official Web player supports retained artwork and pixel snapping. Native
players draw retained artwork too, its transform included; pixel snapping they
refuse (`UI_HOST_CAPABILITY_UNSUPPORTED`). Stage coordinates are required: image batches
inside scroll content fail `UI_IMAGE_BATCH_SPACE`.

### Labels that follow an entity

A name plate over a walking person, or a mark over the player, can follow that
entity instead of being republished every frame. Give its component `follow`
and author it as if the followed point (the entity's position plus `x`, `y`
world units) were at the stage centre (50, 50); the hosts move the component and
everything in it to where that point projects through the world camera each
frame, snapped to whole device pixels so its text keeps its raster phase:

```luau
ui.component({id="name-17", component="game.name", follow={entity=entityId, y=-0.1},
    rect={x=47, y=47.5, width=6, height=2.1},
    children={paper, label}})   -- authored around (50, 50)
```

The game republishes the component only when its text, look or visibility
changes. A missing entity hides it. A following component cannot hold
interactive nodes (buttons, input regions, sliders, comboboxes, text inputs or
scroll views) or another following component: hit testing places nothing in it,
so a clickable mark stays an ordinary node. `game ui preview`, strict checks and
verification inspect a following component where it is drawn that frame
(`WorldSnapshot::presented_ui`, at the viewport shape the tree was laid out
for: the host's, else the project's `display`), so its overlaps with windows, the HUD, buttons
and every other ordinary node are found and approved like any other node's.
Following components are world labels, a layer of their own: two different ones
may cross each other freely, as the sprites of two people standing together do,
and strict checks report that as `UI_WORLD_LABEL_OVERLAP` evidence in
`world_label_overlaps`, not as a finding. Do not move or hide one label to dodge
another for the checker's sake. Leaves inside one label still follow the normal
rules; see [world labels](formal-ui-host.md#world-labels-may-cross-one-another).
A hint that should cross labels, such as a quest mark over a head, must follow
its entity too. If it is clickable, draw its art in the following component and
give the click to an ordinary `input_region`: it has no paint and is compared
only with other interactive nodes.

## Dragging from a control

A press that lands on an interactive node (`button`, `input_region`, `combobox`,
slider) belongs to that node until it is released, even if the node leaves the
tree meanwhile. The game sees its action or slider, not a pointer:
`input.isPointerDown()` stays false and `input.getScreenPointerPosition()` does
not move for that press. A full-screen `input_region` therefore hides every
press from the game.

For something the player picks up and drags (a card, a unit on a board), set
`share_pointer = true` on its `input_region`. The region still raises its action
and still keeps the press from controls below it, and the same press also moves
the game's pointer: it reads as down from the press to the release, wherever the
pointer goes and even if the region leaves the tree meanwhile.

```luau
{kind = "input_region", id = "card-3", action = "card-3", rect = rect, share_pointer = true}
-- update: if input.wasPressed("card-3") then drag = 3 end
-- while drag and input.isPointerDown() do the card follows input.getScreenPointerPosition()
```

Without the field nothing changes: the region alone sees the press.

## Verify the actual player and fonts

Keep `renderer_mode: "official"` and inspect the exported player, including
readable type, overlap and real input at the target viewport sizes. See
[font packaging and coverage](ui-styling.md#package-a-font-catalog). A loaded
font face does not prove coverage for CJK, punctuation or arrows. The existing
`scripts/verify-ui-example-browser.mjs` observer can record real Web input,
screenshots, Canvas text and semantic snapshots; its local-export path runs
`scripts/audit-ui-fonts.py` against packaged font cmap tables. Both scripts are
included in newly packed SDKs. A project's plan can require packaged glyph
coverage. Inspect the screenshots as well as reports.

A pasted `<body data-player-...>` block is a host diagnostic HTML snapshot. It
can identify the official renderer and expose timings, but Canvas pixels are
not included in that text and the renderer marker does not prove a particular
UI package version. Use a screenshot to assess appearance, the read-only runtime
snapshot for the published tree/actions, and `ui.components.info()` for package
metadata. Do not replace the renderer or reconstruct the UI with DOM to make
these diagnostics readable.

### Optional browser observation tools

These tools are optional and do not add a mandatory project `verify` gate.
External prerequisites are **Node.js 22+**, **Playwright with an installed
browser** (its Chromium or a compatible installed browser), and **Python with
`fontTools`** for the font audit invoked by `--export`. The observer currently
requires a main-thread production Web runtime and an already published UI tree.
Prepare the official Web export first. To inspect it at a stable local URL,
run the bundled Python standard-library helper from the SDK root:

```powershell
python scripts/serve-player.py --directory 'D:/Exports/my-game-web' --port 8344 --bind 127.0.0.1 --no-cache
```

Or use `python (Join-Path $sdk 'scripts/serve-player.py')` with the same
arguments from another directory after selecting `$sdk` as in the SDK README.
Open http://127.0.0.1:8344/ and keep the server running. External static hosts
must also serve `.js` and `.mjs` with a JavaScript MIME type and `.wasm` as
`application/wasm`; a `.mjs` response with `text/plain` prevents module loading.

For acceptance of this actual served URL, save `{}` as `browser-plan.json` in
the SDK root, then run in a second terminal:

```powershell
node scripts/verify-ui-example-browser.mjs --url 'http://127.0.0.1:8344/' --plan browser-plan.json --out 'D:/Evidence/my-game-served-ui'
```

Replace the URL with the actual hosted address for external-host acceptance.
Omit `--export` in this run: it starts the observer's own server and overrides
`--url`. Type checking, headless replay and a passing self-hosted observer run
cannot verify the actual host's MIME configuration or prove that URL renders.
Review its screenshots and real input outcomes.

For a separate local-export check and packaged font cmap audit, the observer
can serve the export itself. From the SDK root, use the same plan and run the
following, replacing the export/evidence paths:

```powershell
node scripts/verify-ui-example-browser.mjs --export 'D:/Exports/my-game-web' --plan browser-plan.json --out 'D:/Evidence/my-game-ui'
```

Or use the script's absolute path from any directory. Plan, export and evidence
paths are relative to the working directory unless absolute. Playwright must be
resolvable from the script: when installed elsewhere, set
`$env:UNONE_PLAYWRIGHT_MODULE = 'D:/Tools/browser-qa/node_modules/playwright'`
to that installation. To use an installed Edge browser, set
`$env:UNONE_BROWSER_CHANNEL = 'msedge'`; otherwise Playwright uses its Chromium.
If `python` does not select the environment with `fontTools`, add
`--python 'D:/Tools/python/python.exe'` with its actual interpreter path.

The minimal `{}` plan visits desktop, intermediate and portrait sizes, records
screenshots, requires the official renderer and an advancing production runtime,
checks any declared font faces load, and rejects browser/asset errors. It does
not require packaged fonts, repeated components, wrapping or ellipsis. Font cmap
coverage is reported for a local export but becomes a failing requirement only
with `"requirePackagedGlyphCoverage": true`. This does not measure shaping or
prove appearance; review the screenshots. A `--url` run does not invoke the
local-export cmap audit.

To exercise a project action, replace **every `REPLACE_...` value** below with an
actual initial label, a unique public control ID and the resulting visible label.
`click` is a semantic node matcher; `name` labels the evidence step. This example
expects the same action to be available at all three viewport sizes.

```json
{
  "title": "Project UI acceptance",
  "initialExpect": {"text": ["REPLACE_WITH_INITIAL_LABEL"]},
  "steps": [
    {
      "name": "activate-primary-action",
      "click": {"kind": "button", "id": "REPLACE_WITH_CONTROL_ID"},
      "expect": {"text": ["REPLACE_WITH_RESULT_LABEL"]}
    }
  ]
}
```

The tool sends real pointer input and reads the resulting runtime tree; a match
does not change game state itself. Keep action handling in project Luau. For a
separate rerun of the audit with a recorded browser report:

```powershell
python scripts/audit-ui-fonts.py --export 'D:/Exports/my-game-web' --report 'D:/Evidence/my-game-ui/browser-report.json' --output 'D:/Evidence/my-game-ui/font-coverage.json'
```
