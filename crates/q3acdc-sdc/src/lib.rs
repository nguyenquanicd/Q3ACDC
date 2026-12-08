//! Tcl-subset interpreter (spec §6.1), SDC commands (§6.3) and `q3_cdc_*`
//! constraints (§7). Object queries are delegated to an [`ObjectDb`].

pub mod cons;
pub mod expr;
pub mod interp;
pub mod list;

pub use cons::*;
pub use interp::{Interp, ObjectDb, SdcMode};
