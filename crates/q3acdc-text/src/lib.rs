//! Text utilities: source locations, diagnostics, JSON writer/reader, glob matching.

pub mod diag;
pub mod glob;
pub mod istr;
pub mod json;

pub use diag::{Diag, FileName, Loc, LocTable, PackedLoc, Severity};
pub use istr::IStr;
