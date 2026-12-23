# Make a Web game's download smaller

Also searched as: compress images, shrink assets, reduce file size, shrink web download, images too big, 壓縮圖片, 縮小下載, 打包, 資源太大.

Start with `game --project <game> --json asset inspect`. `value.images` reports the weight by
file type and which images a Web player loads late. What a player downloads is
the startup images plus what the game draws, not the whole export directory.

| To reduce | Do | Does not help |
|---|---|---|
| Download size of images | Ship WebP (below) | Bundles, gzip (PNG and WebP are already compressed) |
| Download before the first frame | Fewer or smaller images in the main scene, its particle effects and the image plan's `startup` groups | |
| GPU memory of sprites and textures | [KTX2](ktx2-textures.md): 1 byte per pixel instead of 4, and files about half the PNG size | WebP, bundles |
| Decoded memory of UI images | Smaller image dimensions: every decoded pixel costs 4 bytes whatever the file format | WebP, bundles |
| Audio | `.mp3` or `.flac` sources ([import pipeline](import-pipeline.md)) | |
| Script bytecode | Nothing: a production export stores it zlib-compressed and core inflates it ([script modules](script-modules.md#hosts)) | |

The Web player uploads [KTX2 textures](ktx2-textures.md) GPU-compressed, in the world and in the UI; the cursor does not take them. The native player takes the same files.

## Ship WebP

The Web and native players read PNG, JPEG and WebP. Three ways to get WebP:

- An importer whose output path ends in `.webp` writes **lossless** WebP and
  checks every pixel ([import pipeline](import-pipeline.md)).
- For **lossy** WebP, convert the file with your own tool, then point the
  asset's `source` at it. The engine has no lossy image setting.
- Keep PNG files for authoring and convert in a copy of the project just before
  `project prepare`. Change only `source` in the copy's asset manifest, keep every
  `id`, and write `"format": "webp"` in the image plan's `dimensions`.

Keep images that a shader reads as numbers (masks, normals, noise, lookup
tables) lossless. Compare both results: lossless is sometimes the smaller file.

## Three things called a bundle

| Name | What it is | Compressed |
|---|---|---|
| `game bundle pack` / `project sync` | Verified local content generations for tools and the native player | No |
| `game export bundles` | Archives for installing a **native** player's content; the Web player does not read them | No |
| Image groups in `player.image-assets.json` | Names for sets of images to hold together ([shared images](web-image-assets.md#game-requests)); files stay separate | No |

`node scripts/audit-web-bundle.mjs --export <export>` reports the image groups of a finished
Web export: sizes, overlaps and duplicate content.
