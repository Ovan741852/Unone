//! Vector pictures (SVG) on the GPU: one is painted as large as it is shown and is then a picture like the others, so
//! that moving, stretching or fading it costs a few numbers. One that has grown is shown as it is until it is painted
//! again, beside the frames.
use std::sync::Arc;

use resvg::{tiny_skia::{Pixmap, Transform}, usvg::Tree};

use crate::R;

/// A vector picture, and how large it is to be painted.
#[derive(Clone)]
pub(super) struct Drawing {
    tree: Arc<Tree>,
    size: [u32; 2],
}

impl Drawing {
    /// `shown`: how many pixels it covers. No side is painted longer than `most`.
    pub(super) fn new(tree: Arc<Tree>, shown: [f64; 2], most: u32) -> Self {
        // Placing a box leaves rounding dust in its size.
        Self { tree, size: shown.map(|side| ((side - 0.01).ceil() as u32).clamp(1, most)) }
    }

    pub(super) fn size(&self) -> [u32; 2] {
        self.size
    }

    /// Premultiplied pixels.
    pub(super) fn paint(&self) -> R<Vec<u8>> {
        let [width, height] = self.size;
        let mut pixels = Pixmap::new(width, height).ok_or("UI_SURFACE_SIZE_INVALID")?;
        let own = self.tree.size();
        let scale = Transform::from_scale(width as f32 / own.width(), height as f32 / own.height());
        resvg::render(&self.tree, scale, &mut pixels.as_mut());
        Ok(pixels.take())
    }
}

/// How large a drawing on the GPU was painted, and how large the page before wanted it.
pub(super) struct Painted {
    size: [u32; 2],
    asked: [u32; 2],
}

impl Painted {
    /// How many times larger than painted a drawing may be shown: while it goes on growing, and once it stands still.
    const GROWING: f64 = 1.5;
    const STANDING: f64 = 1.02;

    pub(super) fn new(size: [u32; 2]) -> Self {
        Self { size, asked: size }
    }

    fn reaches(&self, times: f64) -> bool {
        self.asked.iter().zip(self.size).all(|(&asked, painted)| f64::from(asked) <= f64::from(painted) * times)
    }

    /// Whether it is time to paint it again for a page that shows it `asked` pixels large.
    pub(super) fn is_due(&mut self, asked: [u32; 2]) -> bool {
        let stands = std::mem::replace(&mut self.asked, asked) == asked;
        !self.reaches(if stands { Self::STANDING } else { Self::GROWING })
    }

    /// Whether the page has it as sharp as it can be.
    pub(super) fn is_sharp(&self) -> bool {
        self.reaches(Self::STANDING)
    }

    /// The same drawing, painted again in `size`.
    pub(super) fn again(&self, size: [u32; 2]) -> Self {
        Self { size, asked: self.asked }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing_is_painted_again_when_it_is_far_too_small_or_stands_still() {
        let mut sweep = Painted::new([100, 700]);
        assert!(sweep.is_sharp());
        assert!(!sweep.is_due([140, 700]) && !sweep.is_sharp(), "it may still grow");
        assert!(sweep.is_due([140, 700]), "it stands still");
        assert!(sweep.is_due([151, 700]), "too coarse even for something that moves");
        let mut sweep = sweep.again([151, 700]);
        assert!(!sweep.is_due([151, 700]) && sweep.is_sharp());
        assert!(!sweep.is_due([20, 700]) && !sweep.is_due([20, 700]), "a smaller one reads its smaller steps");
        assert!(!sweep.is_due([153, 700]) && !sweep.is_due([153, 700]), "a breath more is not seen");
    }

    #[test]
    fn a_drawing_fills_the_size_it_is_shown_in() {
        let halves = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 4"><path fill="#ff0000" d="M0 0h4v4H0z"/><path fill="#0000ff" fill-opacity=".5" d="M4 0h4v4H4z"/></svg>"##;
        let tree = Arc::new(Tree::from_data(halves, &Default::default()).unwrap());
        let drawing = Drawing::new(tree.clone(), [30.000001, 90.], 4096);
        assert_eq!(drawing.size(), [30, 90]);
        let pixels = drawing.paint().unwrap();
        let pixel = |x: usize, y: usize| <[u8; 4]>::try_from(&pixels[(y * 30 + x) * 4..][..4]).unwrap();
        for y in [0, 45, 89] {
            assert_eq!((pixel(0, y), pixel(14, y)), ([255, 0, 0, 255], [255, 0, 0, 255]));
            assert!(pixel(29, y)[2].abs_diff(128) <= 1 && pixel(29, y)[3].abs_diff(128) <= 1, "premultiplied: {:?}", pixel(29, y));
        }
        assert_eq!(Drawing::new(tree, [0., 9999.5], 4096).size(), [1, 4096]);
    }
}
