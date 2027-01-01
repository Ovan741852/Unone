//! Which neighbouring rectangles of a page are drawn with one call.
use super::{paints::{Paint, Painted}, quads::Instance};

/// The texture a run of consecutive instances reads.
#[derive(PartialEq, Debug)]
pub(super) enum Source {
    Atlas,
    Letters,
    Own(String),
    Picture(String),
}

#[derive(PartialEq, Debug)]
pub(super) struct Run {
    pub(super) source: Source,
    pub(super) paint: Paint,
    pub(super) first: u32,
    pub(super) count: u32,
}

/// A call of its own is worth it from this share of the screen on. Below, a rectangle is painted like its neighbours.
const WORTH: f64 = 0.02;

/// A page's rectangles in the order they are drawn, and the runs over them.
pub(super) struct Drawing {
    screen: [u32; 2],
    instances: Vec<Instance>,
    runs: Vec<Run>,
    /// How much of the screen the last run covers.
    share: f64,
}

impl Drawing {
    pub(super) fn new(screen: [u32; 2], room: usize) -> Self {
        Self { screen, instances: Vec::with_capacity(room), runs: Vec::new(), share: 0. }
    }

    /// `source`: what it reads. A coloured box reads nothing and goes with what is drawn before it.
    pub(super) fn push(&mut self, source: Option<Source>, instance: Instance) {
        let Painted { paint, share } = Painted::of(&instance, self.screen);
        let first = self.instances.len() as u32;
        self.instances.push(instance);
        if let Some(run) = self.runs.last_mut().filter(|run| source.as_ref().is_none_or(|source| run.source == *source))
            && let Some(both) = together((run.paint, self.share), (paint, share)) {
            (run.paint, run.count) = (both, run.count + 1);
            self.share += share;
            return;
        }
        self.runs.push(Run { source: source.unwrap_or(Source::Atlas), paint, first, count: 1 });
        self.share = share;
    }

    pub(super) fn done(self) -> (Vec<Instance>, Vec<Run>) {
        (self.instances, self.runs)
    }
}

/// What paints a run and a rectangle after it, unless one of them is large and would be painted with more than it needs.
fn together((run, covered): (Paint, f64), (paint, share): (Paint, f64)) -> Option<Paint> {
    let cheap = |paint, share| paint == Paint::Any || share < WORTH;
    if run == paint { Some(run) } else { (cheap(run, covered) && cheap(paint, share)).then_some(Paint::Any) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: [u32; 2] = [1000, 1000];

    fn runs(list: &[(Option<&str>, [f64; 4], bool)]) -> Vec<(u32, u32, Paint)> {
        let mut drawing = Drawing::new(SCREEN, list.len());
        for (source, dest, whole) in list {
            let limits = if *whole { [0., 0., 1., 1.] } else { [0.4, 0.4, 0.6, 0.6] };
            let picture = Instance::picture(SCREEN, *dest, [0.; 2], [0., 0., 1., 1.], limits, [0., 0., 1000., 1000.], 0., 1., [1.; 3]);
            drawing.push(source.map(|name| Source::Picture(name.into())), picture);
        }
        drawing.done().1.into_iter().map(|run| (run.first, run.count, run.paint)).collect()
    }

    #[test]
    fn a_large_rectangle_is_not_painted_with_more_than_it_needs_and_small_ones_share_a_call() {
        let (large, small) = ([0., 0., 1000., 500.], [0., 0., 50., 50.]);
        assert_eq!(runs(&[(Some("a"), small, true), (Some("a"), small, false), (Some("a"), small, true)]), [(0, 3, Paint::Any)]);
        assert_eq!(runs(&[(Some("a"), large, true), (Some("a"), small, false), (Some("a"), small, true)]), [(0, 1, Paint::Whole), (1, 2, Paint::Any)]);
        assert_eq!(runs(&[(Some("a"), small, false), (Some("a"), large, true), (Some("a"), large, true)]), [(0, 1, Paint::Part), (1, 2, Paint::Whole)]);
        assert_eq!(runs(&[(Some("a"), small, true), (Some("b"), small, true), (None, small, true)]), [(0, 1, Paint::Whole), (1, 2, Paint::Whole)]);
    }

    #[test]
    fn many_small_ones_that_have_grown_large_together_keep_what_paints_them() {
        let small = [0., 0., 100., 100.];
        let list: Vec<_> = (0..9).map(|at| (Some("a"), small, at != 8)).collect();
        assert_eq!(runs(&list), [(0, 8, Paint::Whole), (8, 1, Paint::Part)]);
    }
}
