//! Structural netlist reader (Verilog subset, spec §4), built-in `q3_*`
//! primitive library (§4.3) and Liberty subset reader (§5).

pub mod ast;
pub mod lexer;
pub mod liberty;
pub mod parser;
pub mod prim;

pub use ast::*;
pub use liberty::{LExpr, LibCell, LibKind, LibPin, Library, parse_liberty};
pub use parser::{
    TopStream, parse_netlist, parse_netlist_par, parse_netlist_stream, parse_netlist_stream_file,
};
pub use prim::{PrimDef, PrimKind, primitive};
