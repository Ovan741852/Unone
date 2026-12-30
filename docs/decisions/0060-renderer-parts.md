# 0060: The three.js renderer is put together from parts

Status: implemented.

`web/renderer/three.js` had 792 lines, nearly all of them one function that held forty variables. Its
drawing knew how a texture is loaded, how a lost context is found and in which order each kind of
thing in the world lets go of its GPU objects. Thirteen test files cut functions out of its text and
ran them with invented surroundings.

Each part now owns its state and says at its top what that is:

| Part | Owns |
| --- | --- |
| `open-three.js` | how a canvas gets a three.js renderer: WebGPU, WebGL, what a browser that refuses one is asked next |
| `view.js` | the scene, the cameras and the size of the drawing buffer |
| `raster-state.js` | whether the canvas can be drawn on, and what is known of its pixels |
| `world-assets.js` | textures and mesh files, loaded once for everyone who draws with them |
| `world-scene.js` | one part for each kind of thing in the world, all brought to a frame, cleared and retired together |
| `world-sprites.js` | the world's sprites, whichever way their pictures are kept |
| `projected-output.js` | projected batches and a game's own ordered frame |
| `render-passes.js`, `presentation-hooks.js`, `mesh-compile.js` | the pipeline's passes; a host's hooks; programs built in the background |

`three.js` makes them, draws one frame in order, and is what a page holds. A part gets what it needs
when it is made and imports no other part's state. A new kind of thing in the world is a part in
`world-scene.js`: it has `draw`, `clear` and `contextLost(retire)`, and nothing in `three.js` changes.

What an export leaves out (particles, the overlay, Effekseer, the GPU UI) is imported by `three.js`
only, so the exporter still changes that one file.

`web/renderer/fixtures/webgl.mjs` opens the whole renderer, with the vendored three.js, on a WebGL2
context without a GPU: it tells what was called, answers the checked raster rules as a right GPU
would, and loses the context, breaks a program or raises an error when a test says so. Tests of the
renderer use it; tests of a part make that part. Nothing cuts source text any more.

Every call to the GPU is the same as before for the same frames. Two things differ:

- On dispose, what a host's hooks and passes hold is released before the world's textures and not
  after them.
- `getAssetCatalog` that is not a function is refused before the canvas is opened.
