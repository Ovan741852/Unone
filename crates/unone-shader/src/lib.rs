//! Scene shader materials (docs/shader-materials.md) and timed effects for wgpu players. Games write GLSL for the
//! official Web player; this crate puts the same source in a wgpu interface and translates it with naga. The export
//! check and the native player both call it, so what an export accepts is what the player builds.
//!
//! Bind groups of every program:
//!   0  the frame: view, projection, viewport, clock
//!   1  the draw: `Draw`, then the material's uniforms (std140)
//!   2  the picture: texture, sampler, and whether its rows are stored bottom first
//!   3  effects: the table, the rows, the records and `FX_SHARED_BYTES` of clocks and settings;
//!      materials with samplers: a texture and a sampler for each, by name, then `SAMPLER_ROWS`
mod adapt;
mod fx;
mod glsl;
#[cfg(feature = "msl")]
pub mod msl;

pub use fx::{FX_SHARED_BYTES, FX_TABLE_WIDTH, FxDefines, fx_fragment, fx_vertex};
pub use glsl::{Draw, Source, check, draw_bytes, mesh_fragment, mesh_vertex, sprite_fragment, sprite_vertex};
pub use naga;

/// Texture coordinates and colour come first in every program; a mesh material's varyings follow.
pub(crate) const FIRST_VARYING: usize = 2;
/// Vertex locations: position, uv, colour, then a material's attributes. The copy's three axes, place and tint are last.
pub const FIRST_ATTRIBUTE: u32 = 3;
pub const FIRST_INSTANCE: u32 = 11;
/// Group 3 binding of two vec4s: for each of a material's samplers, whether its picture's rows are stored bottom first.
pub const SAMPLER_ROWS: u32 = 16;
