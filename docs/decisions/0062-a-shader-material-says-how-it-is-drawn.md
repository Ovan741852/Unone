# 0062: A shader material says how it is drawn

Status: implemented. How to write it: [shader materials](../shader-materials.md#how-a-material-is-drawn).

## The gap

A GPU program is built from the shader's stages, what it is put on (a mesh, a sprite, a timed effect), how it meets the
picture (`opaque`, `cutout`, `transparent`, `additive`), whether both sides show, and the output. A driver takes 50 to
300 ms for the first one of a shader, and on Metal another blend costs again 30 to 550 ms.

`scene.shader_materials` held the stages. `fx_kinds` holds the rest for timed effects, so both players build those
programs before anything shows. For `api.geometry3d` meshes the rest existed only in the script, in the table given to
`geometry3d.set` at the moment a mesh was made. The players knew the shaders and not how they would be drawn. So:

- the Web player guessed: from the game's first shader mesh on, every shader, for the sides seen so far;
- the native player guessed: every shader as a transparent, two-sided mesh;
- games worked around both. One kept 40 rows by hand (shader, blend, sides) and made an invisible triangle of each on
  its title page; its sister made two invisible triangles of any shader to wake the Web player's guess.

A row was missing in that list. In 220,000 frames one stood still for 107 ms, when somebody was first poisoned: that
shader is drawn `cutout`, the guess was `transparent`.

## Decision

A shader material has a blend and sides of its own, as it has uniforms of its own:

```json
"shader_materials": {
  "poisoned":   {"fragment": "...", "blend": "cutout", "double_sided": true},
  "ocean_wave": {"fragment": "...", "vertex": "...", "blend": "transparent", "double_sided": true,
                 "also_drawn": [{"blend": "cutout"}]},
  "title_sky":  {"fragment": "...", "blend": "opaque", "prepare_first": true},
  "hit_flash":  {"fragment": "...", "on_sprites": true}
}
```

- `blend`: how meshes with it meet the picture. `double_sided`: whether both sides show; `false` when left out.
- `also_drawn`: every other way meshes are drawn with it, each written as the script writes it. What an entry leaves
  out is the material's own: above, `cutout` and two-sided. The order has no meaning.
- `on_sprites: true`: entities' sprites are drawn with it (`shader_material`, `api.shader.setMaterial`). Not for a
  shader with a vertex stage or samplers, which no sprite can use. The other fields are about meshes, a sprite is always
  blended over the picture; without `blend` no mesh is drawn with it.
- `prepare_first: true`: both players build its programs before those of the others. For what the first page shows.

**A script leaves out what the material says.** `material = {shader = "poisoned", order = 11}` is `cutout` and
two-sided. `{shader = "ocean_wave", blend = "cutout"}` is `cutout` and two-sided: each field a script leaves out is
the material's own, each it gives counts. For a material without `blend`, a field left out is what it was before,
`opaque` and one-sided.

**What was not declared still draws.** It waits for its program as before; a missing line must not end a player's game.
It is told once for each shader and way, with the line to add (`SHADER_LOOK_UNDECLARED`): a warning of `game run` and
`game test`, `shader_look_undeclared` in the trace, `undeclared_shader_looks` in a native `--report`. In a scene where
no material has `blend` or `on_sprites`, nothing is.

**Both players build what is declared, beside the frames, from the first picture on.** Nobody has to make a mesh first,
and what a frame needs now goes first. Materials that declare nothing are guessed as before, after the others.
(Since 2027-01-01 the native guess is `opaque` first, and it is made where a game's page is open too. A game goes on
without what can be seen through, so the guess `transparent` built what nobody would have waited for. Of six live games
whose materials say nothing, five stood still for 140 to 660 ms in all in their first seconds, on an M4 that had never
drawn them; after 0.7 s on the game's page none does.)

- Native: two at a time, those with `prepare_first` first. While a game's page is open in the App and the game is not,
  the same list is built there. Meshes without a shader have eight looks (blend × sides); a scene that declares any
  gets these too.
- Web: a program for each shader and side of meshes; the blend is no part of a program there. It still needs a browser
  that builds programs beside the page (`KHR_parallel_shader_compile`). A sprite's program is still linked when the
  sprite is first shown, some frames before it appears.

## What games change

The game with the list: `blend` and the rest on its shaders, `prepare_first` on those of its title. The list with its
invisible triangles goes, and so does the sister's `prepareShaders`. Scripts drop `blend` and `double_sided` where they
say what the material says. Other games change nothing.

## Considered

- **A list of ways only (`drawn`, or `prewarm`), scripts keep their blend.** The same fact in two places. As a list whose
  first entry fills in for the script, its order would decide what is drawn, and `double_sided = false` in a script could
  change the blend; two readers stumbled there.
- **Named materials beside the shaders** (`{shader, blend, sides, filter, order…}`, scripts say the name). A third kind of
  material beside `shader_materials` and the surface `materials` of mesh3d; uniforms belong to the shader material, so
  two named ones of a shader would share them silently.
- **Record what a run used and ship it.** Covers what the recording happened to show; the missing row was in the fifth round.
- **Read the scripts at export.** Blends come from variables and arguments; it would be right most of the time.
- **Draw something else until the program is there.** See-through effects already come some frames late. Ground, people
  and sprites have no stand-in.
- **An error for the undeclared.** Found in tests just as well as a warning, and in a player's hands far worse.
