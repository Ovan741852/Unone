//! Nine-slice images: borders in source pixels, scaled by vertical design units.
use serde::{Deserialize, Serialize};

use super::UiRect;

/// Source borders are pixels; pixels_per_unit converts them to vertical design
/// units (one unit = 1% of viewport height). This preserves corners across DPI
/// and aspect ratios. Source is an optional atlas/trim region, in source pixels.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiSlice {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub pixels_per_unit: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<UiRect>,
}

impl UiSlice {
    pub fn validate(&self) -> Result<(), String> {
        if [self.left, self.top, self.right, self.bottom]
            .iter()
            .any(|n| !n.is_finite() || *n < 0.0)
            || !self.pixels_per_unit.is_finite()
            || self.pixels_per_unit <= 0.0
        {
            return Err("UI_SLICE_INVALID: borders must be finite non-negative source pixels; pixels_per_unit must be positive".into());
        }
        if let Some(s) = self.source
            && ([s.x, s.y, s.width, s.height].iter().any(|n| !n.is_finite())
                || s.x < 0.0
                || s.y < 0.0
                || s.width <= self.left + self.right
                || s.height <= self.top + self.bottom)
            {
                return Err("UI_SLICE_SOURCE_INVALID: source must be a positive pixel rectangle with room between its borders".into());
        }
        Ok(())
    }

    /// Returns source and destination rectangles in pixels, both y-down. Small
    /// destinations uniformly shrink all four borders; they never overlap.
    pub fn patches(
        &self,
        image_width: f64,
        image_height: f64,
        width: f64,
        height: f64,
        viewport_height: f64,
    ) -> Result<Vec<(UiRect, UiRect)>, String> {
        self.validate()?;
        if [image_width, image_height, width, height, viewport_height]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
        {
            return Err("UI_SLICE_SIZE_INVALID: image, destination and viewport dimensions must be positive finite pixels".into());
        }
        let s = self.source_within(image_width, image_height)?;
        let scale = self.border_scale(width, height, viewport_height)?;
        let sx = [
            s.x,
            s.x + self.left,
            s.x + s.width - self.right,
            s.x + s.width,
        ];
        let sy = [
            s.y,
            s.y + self.top,
            s.y + s.height - self.bottom,
            s.y + s.height,
        ];
        let dx = [0.0, self.left * scale, width - self.right * scale, width];
        let dy = [0.0, self.top * scale, height - self.bottom * scale, height];
        Ok(grid_patches(sx, sy, dx, dy))
    }

    /// The source region (the whole image when none is declared), which must
    /// fit the image and leave room between opposite borders.
    fn source_within(&self, image_width: f64, image_height: f64) -> Result<UiRect, String> {
        let s = self.source.unwrap_or(UiRect {
            x: 0.0,
            y: 0.0,
            width: image_width,
            height: image_height,
        });
        if s.x + s.width > image_width
            || s.y + s.height > image_height
            || self.left + self.right >= s.width
            || self.top + self.bottom >= s.height
        {
            return Err(format!(
                "UI_SLICE_BOUNDS: source/borders exceed image {image_width}x{image_height}; correct slice source pixels, do not stretch the whole image"
            ));
        }
        Ok(s)
    }

    /// Destination pixels per source pixel for the borders: the authored scale,
    /// shrunk until opposite borders fit the destination.
    fn border_scale(&self, width: f64, height: f64, viewport_height: f64) -> Result<f64, String> {
        let requested_scale = viewport_height / 100.0 / self.pixels_per_unit;
        if !requested_scale.is_finite() {
            return Err(
                "UI_SLICE_SIZE_INVALID: pixels_per_unit is too small for this viewport".into(),
            );
        }
        Ok(requested_scale
            .min(if self.left + self.right > 0.0 {
                width / (self.left + self.right)
            } else {
                f64::INFINITY
            })
            .min(if self.top + self.bottom > 0.0 {
                height / (self.top + self.bottom)
            } else {
                f64::INFINITY
            }))
    }
}

/// The nine patches between four source and four destination edges per axis,
/// row by row, leaving out the empty ones.
fn grid_patches(sx: [f64; 4], sy: [f64; 4], dx: [f64; 4], dy: [f64; 4]) -> Vec<(UiRect, UiRect)> {
    let mut patches = Vec::with_capacity(9);
    for y in 0..3 {
        for x in 0..3 {
            let source = UiRect {
                x: sx[x],
                y: sy[y],
                width: sx[x + 1] - sx[x],
                height: sy[y + 1] - sy[y],
            };
            let dest = UiRect {
                x: dx[x],
                y: dy[y],
                width: (dx[x + 1] - dx[x]).max(0.0),
                height: (dy[y + 1] - dy[y]).max(0.0),
            };
            if source.width > 0.0
                && source.height > 0.0
                && dest.width > 0.0
                && dest.height > 0.0
            {
                patches.push((source, dest));
            }
        }
    }
    patches
}
