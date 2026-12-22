# KTX2 textures

Also searched as: GPU texture compression, ASTC, BC7, ETC2, Basis, texture memory, 貼圖壓縮, 顯存.

A PNG or WebP texture is decoded to 4 bytes per pixel on the GPU, however small its file is.
A KTX2 texture (Basis Universal) stays compressed on the GPU: 1 byte per pixel as BC7, ASTC 4x4
or ETC2, chosen for the player's GPU at load time. The file is usually about half the PNG size too.

Only the Web player's sprites and textures take KTX2. The UI and the cursor refuse it
(`IMAGE_ASSET_KTX2_UNSUPPORTED`), and the native player refuses it when the export is checked
(`NATIVE_TEXTURE_FORMAT_UNSUPPORTED`). Keep those images as PNG or WebP.

## Convert

```sh
game asset ktx2 art/fx/*.png --output-dir art/fx
game asset ktx2 art/hero.png --output art/hero.ktx2 --mode etc1s --quality 60
```

Then change the asset's `source` to the `.ktx2` file. Nothing else in the manifest changes.

The report gives, for each image and in total:

| Field | Meaning |
|---|---|
| `input_bytes`, `output_bytes` | PNG and KTX2 file sizes: the download |
| `gpu_bytes`, `rgba_bytes` | GPU memory as KTX2 and as a PNG or WebP texture |
| `psnr_rgb_db`, `psnr_alpha_db` | How close the KTX2 decodes to the PNG; colour counts only pixels that are not fully transparent. 99 means identical |
| `notes` | Problems to fix, such as a side that is not a multiple of 4 |

Choosing:

- `--mode uastc` (default) keeps detail: usually 38 dB or more, the file about half the PNG.
  Use it for effects, characters and anything with gradients.
- `--mode etc1s` makes files about half the UASTC size with visible block artefacts
  (often 30 to 40 dB). Use it for large backgrounds where the download matters more.
- `--quality` (1 to 100, default 75) and `--effort` (0 to 10, default 2) trade size and encoding
  time; higher effort takes longer and changes little.
- Below about 35 dB, look at the image in the game before keeping it.
- `--linear` is for data that is not colour (normal maps, masks read as numbers). The default
  treats pixels as sRGB colour.

Make sides multiples of 4. A texture whose sides are not uploads uncompressed (4 bytes per
pixel), and the report's `gpu_bytes` says so.

## How the Web player loads it

1. It reads the size from the file header, so the image plan and budgets work as for PNG.
2. A Worker transcodes the file with the Basis transcoder shipped in `vendor/basis/`, to the
   first format the GPU supports: BC7, ASTC 4x4, ETC2, BC3, then uncompressed RGBA.
3. The renderer uploads it without decoding it on the CPU. Texture budgets count the bytes
   uploaded.

A KTX2 file must store its bottom row first (the `KTXorientation` key `ru`), because WebGL cannot
flip a compressed upload. `game asset ktx2` writes files that way; a file from another tool that
stores the top row first fails with `IMAGE_ASSET_KTX2_ORIENTATION`. Convert it again from the PNG.

The page loads the transcoder (about 580 KB, 260 KB compressed) the first time a KTX2 image is
shown, not before. An export contains it only when an asset source is `.ktx2`: after adding the
first one, export again rather than refreshing the content of an old export.

Under WebGPU the formats come from the device's features. If the GPU lacks one the file was
transcoded for, the texture fails with `IMAGE_ASSET_KTX2_TARGET_UNSUPPORTED`; select the
`three-webgl` renderer in `player.presentation.json`.
