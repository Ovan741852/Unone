// One place that turns a broker lease's decoded image into a Three texture. A KTX2 image (see
// ../shared/ktx2-images.mjs) becomes a CompressedTexture of its transcoded block format, or a DataTexture when it was
// transcoded to RGBA; any other image is an ordinary Texture. Callers configure filtering and colour as before.
//
// A block-compressed upload ignores WebGL's flipY, so its file stores the bottom row first and samples exactly like
// an image uploaded with flipY. Its texture keeps the caller's flipY flag, which sprite cells and particles read to
// place their UVs; WebGL does not apply it to compressed data. A KTX2 texture cannot be premultiplied on upload or
// drawn on a 2D canvas: the GPU UI premultiplies in its shader and turns the rows over itself, and the cursor refuses it
// with refuseKtx2Image (../shared/ktx2-images.mjs).
import { isKtx2Image, ktx2SupportedTargets } from '../shared/ktx2-images.mjs';

export function imageTexture(THREE, image) {
  if (!isKtx2Image(image)) return new THREE.Texture(image);
  const { width, height, ktx2: { format, data } } = image;
  // Images can load before the renderer states its formats; one it cannot sample is refused, not drawn black.
  if (!ktx2SupportedTargets().includes(format)) throw Error(`IMAGE_ASSET_KTX2_TARGET_UNSUPPORTED: images were transcoded to ${format} before the renderer started, and this renderer cannot sample it; select the WebGL renderer (three-webgl) for this project`);
  if (format === 'rgba') return new THREE.DataTexture(data, width, height, THREE.RGBAFormat, THREE.UnsignedByteType);
  const formats = { bc7: THREE.RGBA_BPTC_Format, astc: THREE.RGBA_ASTC_4x4_Format, etc2: THREE.RGBA_ETC2_EAC_Format, bc3: THREE.RGBA_S3TC_DXT5_Format };
  return new THREE.CompressedTexture([{ data, width, height }], width, height, formats[format], THREE.UnsignedByteType);
}
