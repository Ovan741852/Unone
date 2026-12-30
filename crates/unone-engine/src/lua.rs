//! The Luau side every script shares: how a virtual machine is made, and how
//! its values become JSON and back. Knows nothing of a running game.

pub(crate) mod value;
pub(crate) mod vm;
