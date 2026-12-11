//! S-IR: name-preserving structural graph (spec §8.1, Brainstorm §2.1 L1–L8).
//! Cells and nets are never removed or merged; constants are only annotations.

pub mod blockmodel;
pub mod checks;
pub mod elab;
pub mod index;
pub mod model;
pub mod names;
mod sdcdb;

pub use blockmodel::BlockModel;
pub use elab::{ElabInput, elaborate, elaborate_consuming, elaborate_streaming};
pub use model::*;
pub use names::{Interner, Names, Sym};
