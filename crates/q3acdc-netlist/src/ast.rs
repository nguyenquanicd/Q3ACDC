//! Netlist AST. Names are kept verbatim (P0-NET-04).

use q3acdc_text::IStr;
use q3acdc_text::Loc;

/// No name id (see `Expr::Ref`).
pub const NO_ID: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dir {
    Input,
    Output,
    Inout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub msb: i64,
    pub lsb: i64,
}

impl Range {
    pub fn width(&self) -> usize {
        (self.msb - self.lsb).unsigned_abs() as usize + 1
    }
    /// Bit indices from MSB to LSB.
    pub fn indices(&self) -> Vec<i64> {
        if self.msb >= self.lsb {
            (self.lsb..=self.msb).rev().collect()
        } else {
            (self.msb..=self.lsb).collect()
        }
    }
    pub fn contains(&self, i: i64) -> bool {
        (self.msb >= i && i >= self.lsb) || (self.lsb >= i && i >= self.msb)
    }
}

#[derive(Clone, Debug)]
pub enum Sel {
    None,
    Bit(i64),
    Part(Range),
}

#[derive(Clone, Debug)]
pub enum Expr {
    Ref {
        name: IStr,
        sel: Sel,
        loc: Loc,
        /// Name id, or [`NO_ID`]. The instances of a streamed top module
        /// ([`crate::TopStream`]) carry ids local to their batch: within one
        /// batch, equal ids mean equal names, numbered in source order of
        /// first use, so the elaborator hashes each name once per batch.
        id: u32,
    },
    /// Constant bits, MSB first.
    Const {
        bits: Vec<bool>,
        loc: Loc,
    },
    Concat(Vec<Expr>),
    Repl {
        count: usize,
        expr: Box<Expr>,
    },
}

#[derive(Clone, Debug)]
pub struct PortDecl {
    pub name: IStr,
    pub dir: Option<Dir>,
    pub range: Option<Range>,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct NetDecl {
    pub name: IStr,
    pub dir: Option<Dir>,
    pub range: Option<Range>,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct Assign {
    pub lhs: Expr,
    pub rhs: Expr,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct Conn {
    pub pin: IStr,
    pub expr: Option<Expr>,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct Instance {
    pub type_name: IStr,
    pub name: IStr,
    pub array: Option<Range>,
    pub params: Vec<(String, i64)>,
    pub conns: Vec<Conn>,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct Module {
    pub name: IStr,
    pub loc: Loc,
    /// Header port order (names).
    pub port_order: Vec<String>,
    /// Port direction/range declarations (ANSI header or body).
    pub ports: Vec<PortDecl>,
    pub nets: Vec<NetDecl>,
    pub assigns: Vec<Assign>,
    pub instances: Vec<Instance>,
}

impl Module {
    /// Release spare capacity once the module is complete (large netlists).
    pub fn shrink(&mut self) {
        self.ports.shrink_to_fit();
        self.nets.shrink_to_fit();
        self.assigns.shrink_to_fit();
        self.instances.shrink_to_fit();
    }
}

#[derive(Clone, Debug, Default)]
pub struct SourceFile {
    pub modules: Vec<Module>,
}
