# Asset import pipeline

Some assets are made from files a game cannot ship or edit by hand: an original
game installation, a level editor's output, a vendor's binary format. An asset
can declare how its file is **imported** from such sources. Before a host reads
or packs the project's assets (`game run`, `test`, `verify`, `preview`,
`project sync`, export), the engine brings every imported asset's file up to
date. There is no separate import command.

The engine defines the importer contract and does the work around it: reading
sources, checking the wiring, caching, encoding products into engine formats,
and recording provenance. **Importers are project Luau modules**, so a game adds
a source format without any engine change.

## Importers

An importer module returns a table of nodes. Each node declares typed input and
output ports and a `run(inputs, params)` function that returns its outputs:

```luau
-- import/pop3.luau
return {
    model_atlas = {
        inputs = {blocks = "bytes", palette = "bytes"},
        outputs = {atlas = "image"},
        run = function(inputs, params)
            -- decode inputs.blocks with inputs.palette ...
            return {atlas = {width = 256, height = 1024, rgba = rgba}}
        end,
    },
}
```

| Port type | Luau value | Becomes |
|---|---|---|
| `bytes` | a buffer | the file as it is; a PCM WAV for an `audio` asset whose source ends in `.flac` becomes lossless FLAC, `.mp3` LAME VBR MP3 |
| `image` | `{width, height, rgba}`: straight RGBA8, first row at the top | Lossless PNG by default. Up to 256 distinct RGBA values use indexed colour when it produces a smaller PNG. A `.webp` output selects lossless WebP. |
| `json` | tables, strings, numbers, booleans | JSON text, without indentation |

For a WebP image product, set its source path to end in `.webp`. If the asset declares
`encoding`, set `format` to `webp`, `mime` to `image/webp`, and `decoder` to `image`.
The build host uses Python with Pillow and libwebp. Set `UNONE_PYTHON` to the interpreter
path or put it on PATH as `python` on Windows or `python3` on other platforms.
Verify the selected interpreter with `python -I -c "from PIL import features; assert features.check('webp')"`.
The importer verifies the dimensions and every decoded RGBA byte before publishing.
Python runs only while preparing a WebP image output.

For compressed audio, an importer returns a PCM WAV buffer (8, 16 or 24 bits, 1 to 8
channels) for an `audio` asset whose source ends in `.flac`. If the asset declares
`encoding`, set `format` to `flac`, `mime` to `audio/flac`, and `decoder` to `audio`. The
engine stores the samples as lossless FLAC, usually under half the WAV, with no outside
tool. Web hosts decode it with `decodeAudioData` and the native player with symphonia.
A verified file is reused while its product and declaration are unchanged.

For the smallest files, end the source in `.mp3` instead (`format` `mp3`, `mime`
`audio/mpeg`, `decoder` `audio`; mono or stereo). The engine encodes LAME VBR (quality 4)
with a LAME tag that records the encoder delay and padding, so decoders that honour it
return the WAV's exact length and loops stay seamless. LAME (LGPL-2.0) is compiled into
the import tooling only; players carry no encoder. Distributions of the CLI ship LAME's
licence.

Nodes run in the same isolated VM as [jobs](jobs.md): no world, no files, no
clock, no randomness and no output channel. Their outputs depend only on their
inputs, params and module source, which is what makes caching and provenance
sound. Register importers in `project.unone.json`, which is where a game injects
them:

```json
"import": {
  "importers": {"pop3.model_atlas": {"module": "import/pop3.luau", "node": "model_atlas"}},
  "roots": {
    "original": {
      "description": "Populous: The Beginning installation (read-only)",
      "candidates": ["${ProgramFiles(x86)}/Steam/steamapps/common/Populous 3"]
    }
  }
}
```

## Imported assets

A file that needs no conversion is copied as it is with `from`; no importer is
involved:

```json
{"id": "data://populous/levels/levl2001.dat", "kind": "data", "source": "assets/imported/levels/levl2001.dat",
 "encoding": {"format": "binary", "mime": "application/octet-stream", "decoder": "bytes"},
 "import": {"from": "original:levels/levl2001.dat"}}
```

The game reads it with `api.assets.load(id)` (a frozen buffer for the `bytes`
decoder). Never paste such bytes into a script as a string literal: `game verify`
rejects large literals because data belongs in assets.

An asset made by an importer names it with `importer` and `product`; `source`
is where its file is written:

```json
{"id": "texture://populous/models/c", "kind": "texture2d", "source": "assets/imported/models-c.png",
 "bundle": "terrain", "encoding": {"format": "png", "mime": "image/png", "decoder": "image"},
 "import": {"importer": "pop3.model_atlas", "product": "atlas", "params": {"transparent": [0, 255]},
            "inputs": {"blocks": "original:data/BL320-C.DAT", "palette": "original:data/pal0-c.dat"}}}
```

Use `<root>:<path>` to pass a root file as bytes. Use `asset:<id>` to pass
another importer's product with its declared type, or to read a file-backed
asset. A file-backed `texture2d` with a `.png` source and PNG or unspecified
encoding can connect to an `image` input. The node receives `{width, height,
rgba}` with straight RGBA8 pixels in top-down row order. A `bytes` input to
the same asset receives the original PNG file bytes.

The image input accepts static grayscale, RGB, indexed and alpha PNGs,
including transparency and interlacing. It expands sub-byte samples and
keeps the high byte of 16-bit samples. Each side is limited to 16,384 pixels
and the decoded RGBA buffer to 64 MiB. An `image` product needs a `texture2d`
asset. Imports run in dependency order and report cycles.

## Bundled importers

The `org.unone.gltf` plugin ships a glTF 2.0 binary (`.glb`) importer and the
tools that wire it into a project: `gltf.apply` copies the importer, registers
it as `unone.gltf.mesh`, adds an import root and declares the mesh and texture
assets (see `plugins/org.unone.gltf/README.md`). `gltf.apply_moving` does the same
for a model with skins and animations, and installs the Luau module that draws many
copies of it, each playing its own clip. `game find "import gltf model"`
finds it.

## Roots

A root is a read-only directory outside the project. The engine looks for it in
this order: the machine-local `.unone/import-roots.json`
(`{"original": "D:/Games/Populous 3"}`, never committed), the environment
variable `UNONE_IMPORT_ROOT_<NAME>`, then the first existing candidate
(`${VAR}` expands environment variables). Output files never go into a root.

When a root is missing on a machine, assets whose files already exist are kept
as they are and reported as unverified; an asset without its file fails with
`IMPORT_ROOT_UNAVAILABLE`.

## Cache and provenance

Each importer run is cached in `.unone/import-cache/` under the hash of its
module source, node, params and input values; assets sharing one run reuse it,
and a project checked this way costs only hashing its sources. A file is
rewritten only when its bytes change. After a successful prepare,
`.unone/import-stamp.json` records the size and modification time of every file
it read or wrote (manifest, local roots file, importer modules, root sources,
products, provenance), where each root resolved, and a hash of what imports read
of the project file (its `import` section and `asset_manifest`), so adding a test
or a system there changes nothing. While all of them still match, the next prepare reports `up_to_date` without reading a source
(make/ninja style); a file whose time is not older than the stamp counts as
changed, so an edit within one clock tick of the stamp is never missed. Delete
the stamp to force the full content check. `.unone/import-provenance.json` records, for every
imported asset, its file hash, importer, module hash, params, and each input's
root path or source asset with hashes, so a product can be traced to the exact
source files that made it.

## Scope

The pipeline runs on development hosts (CLI, preview, MCP); shipped players read
the imported files like any other asset. Running the same importers at runtime
(for example over files a player selects) and further product types (audio,
meshes) are planned extensions of this contract.
