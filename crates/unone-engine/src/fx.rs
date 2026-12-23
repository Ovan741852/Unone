//! Timed effects (`api.fx`): effect kinds are scene data, and the engine draws a piece of one from its age, so the
//! game writes an effect once instead of rewriting its mesh every tick. See docs/timed-fx.md.
mod compile;
mod def;
mod eval;
pub(crate) mod layout;
mod world;

pub(crate) use compile::compile;
pub use def::*;
pub use layout::{
    FX_LAYOUT, FX_RECORD, MAX_FX_CLOCKS, MAX_FX_KEYS, MAX_FX_KINDS, MAX_FX_PARAM_FLOATS, MAX_FX_PARTS, P_FIRST, PART_HEADER, POINTS, ROW_TEXELS,
    SLOTS,
};
pub(crate) use world::FxWorld;
pub use world::{FxDraw, FxDrawBytes, FxInputs, FxKindObservation, FxObservation, FxSample};

#[cfg(test)]
mod tests;
