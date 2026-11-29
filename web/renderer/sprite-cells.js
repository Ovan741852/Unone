import { spriteCellRect } from "../shared/webgpu-snapshot.js";

// Reused for every sprite: a cell step must not allocate in the draw loop.
const cell = {};

/**
 * World z of a sprite mesh. Three sorts transparent meshes by renderOrder (the
 * layer), then by depth, then by mesh id; `order` moves a sprite within its
 * layer's band, so lower orders draw first. The band stays inside +-0.0004 of
 * layer/1000, below half the spacing between layers (orders beyond +-400000
 * share the band's ends).
 */
export const SPRITE_ORDER_BAND = 4e-4;
export function spriteDepth(sprite) {
  const order = Math.max(-SPRITE_ORDER_BAND, Math.min(SPRITE_ORDER_BAND, (sprite?.order ?? 0) * 1e-9));
  return (sprite?.layer ?? 0) / 1000 + order;
}

/**
 * Point a sprite record's mesh at the geometry for its sheet cell.
 *
 * Sprites without a sheet share one plane. A sheet sprite owns a clone of it
 * whose uv is rewritten only when the sheet or cell changes, so an animation
 * costs one small uv upload per cell step rather than per frame, and the
 * shared texture is never offset. Three's plane uv has v=1 at the image top
 * (sprite textures use flipY), so the image-space cell is flipped here.
 * Shader materials therefore see the cell's uv, not the whole sheet's.
 */
export function syncSpriteCell(record, sprite, shared) {
  const sheet = sprite.sheet, flip = sprite.flip_x === true;
  if (!sheet && !flip) {
    record.cellGeometry?.dispose();
    record.cellGeometry = null;
    record.mesh.geometry = shared;
    return;
  }
  const frame = sheet ? (sprite.frame ?? 0) : 0, columns = sheet?.columns ?? 1, rows = sheet?.rows ?? 1;
  if (!record.cellGeometry) {
    record.cellGeometry = shared.clone();
    record.cellFrame = -1;
  }
  // A mirrored sprite samples its cell right to left; its size stays positive.
  if (record.cellColumns !== columns || record.cellRows !== rows || record.cellFrame !== frame || record.cellFlip !== flip) {
    spriteCellRect(sprite, cell);
    const base = shared.attributes.uv;
    const uv = record.cellGeometry.attributes.uv;
    for (let index = 0; index < uv.count; index += 1) {
      const x = flip ? 1 - base.getX(index) : base.getX(index);
      uv.setXY(index, cell.u + x * cell.du, 1 - cell.v - cell.dv + base.getY(index) * cell.dv);
    }
    uv.needsUpdate = true;
    record.cellColumns = columns;
    record.cellRows = rows;
    record.cellFrame = frame;
    record.cellFlip = flip;
  }
  record.mesh.geometry = record.cellGeometry;
}
