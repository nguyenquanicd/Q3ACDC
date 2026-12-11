//! RTL abstract syntax (Verilog-2005 synthesizable subset + common SV forms).
//! Names are kept verbatim.

use q3acdc_netlist::Dir;
use q3acdc_text::Loc;

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    /// Literal: bits LSB-first, 0/1/x/z as b'0' b'1' b'x' b'z'; `width` None = unsized.
    Num {
        bits: Vec<u8>,
        width: Option<u32>,
        signed: bool,
        loc: Loc,
    },
    /// SV fill literal `'0`/`'1`/`'x`/`'z`.
    Fill(u8, Loc),
    Id(String, Loc),
    /// a[i]
    Index(Box<Expr>, Box<Expr>, Loc),
    /// a[msb:lsb]
    Range(Box<Expr>, Box<Expr>, Box<Expr>, Loc),
    /// a[base +: width] (up = true) / a[base -: width]
    Part(Box<Expr>, Box<Expr>, Box<Expr>, bool, Loc),
    Unary(&'static str, Box<Expr>, Loc),
    Binary(&'static str, Box<Expr>, Box<Expr>, Loc),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>, Loc),
    Concat(Vec<Expr>, Loc),
    Repl(Box<Expr>, Vec<Expr>, Loc),
    /// Function or system call.
    Call(String, Vec<Expr>, Loc),
    Str(String, Loc),
    /// SV packed-struct member `a.b`.
    Member(Box<Expr>, String, Loc),
    /// SV size cast `N'(e)`: (width, expression).
    Cast(Box<Expr>, Box<Expr>, Loc),
    /// SV assignment pattern `'{...}` (IEEE 1800-2017 §10.9).
    Pattern(Box<Pattern>, Loc),
}

/// The key of one assignment pattern item.
#[derive(Clone, Debug, PartialEq)]
pub enum PatKey {
    /// Positional item `'{a, b}`.
    Pos,
    /// `default: x`.
    Default,
    /// A bare name: a struct member, a type name or a constant index
    /// (resolved against the target during lowering).
    Name(String),
    /// An index key `3: x` (a constant expression).
    Index(Expr),
    /// A built-in type key `int: x`, `logic [3:0]: x`.
    Type(TypeSpec),
}

/// An assignment pattern: keyed or positional items; `repl` is the count
/// of a replicated pattern `'{N{a, b}}` (its items are positional).
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub items: Vec<(PatKey, Expr)>,
    pub repl: Option<Expr>,
}

/// A SystemVerilog data type (packed only).
#[derive(Clone, Debug, PartialEq)]
pub enum TypeSpec {
    /// `logic|bit|reg [signed] [d0][d1]...` (no dims = 1 bit); `int` etc. are
    /// vectors with a fixed range.
    Vector {
        signed: bool,
        dims: Vec<(Expr, Expr)>,
    },
    /// A typedef name (possibly `pkg::name`) with extra outer packed dims.
    Named(String, Vec<(Expr, Expr)>, Loc),
    Enum {
        base: Box<TypeSpec>,
        members: Vec<(String, Option<Expr>, Loc)>,
    },
    /// `struct packed { ... }`: fields in declaration order (first = MSB).
    Struct(Vec<(String, TypeSpec)>),
}

impl Expr {
    pub fn loc(&self) -> &Loc {
        match self {
            Expr::Num { loc, .. }
            | Expr::Fill(_, loc)
            | Expr::Id(_, loc)
            | Expr::Index(_, _, loc)
            | Expr::Range(_, _, _, loc)
            | Expr::Part(_, _, _, _, loc)
            | Expr::Unary(_, _, loc)
            | Expr::Binary(_, _, _, loc)
            | Expr::Ternary(_, _, _, loc)
            | Expr::Concat(_, loc)
            | Expr::Repl(_, _, loc)
            | Expr::Call(_, _, loc)
            | Expr::Str(_, loc)
            | Expr::Member(_, _, loc)
            | Expr::Cast(_, _, loc)
            | Expr::Pattern(_, loc) => loc,
        }
    }
    /// Root identifier of an lvalue-like expression.
    pub fn root(&self) -> Option<&str> {
        match self {
            Expr::Id(n, _) => Some(n),
            Expr::Index(b, _, _)
            | Expr::Range(b, _, _, _)
            | Expr::Part(b, _, _, _, _)
            | Expr::Member(b, _, _) => b.root(),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VarKind {
    Wire,
    Reg,
    Integer,
}

#[derive(Clone, Debug)]
pub struct VarDecl {
    pub name: String,
    pub kind: VarKind,
    pub dir: Option<Dir>,
    pub signed: bool,
    pub range: Option<(Expr, Expr)>,
    /// Unpacked dimensions (memories), outermost first: `[lo:hi]` each
    /// (`[N]` = `[0:N-1]`); empty for a plain variable.
    pub array: Vec<(Expr, Expr)>,
    pub init: Option<Expr>,
    /// SV data type; when set it gives the width (and `range` is unused).
    pub ty: Option<TypeSpec>,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct ParamDecl {
    pub name: String,
    pub range: Option<(Expr, Expr)>,
    /// Unpacked dimensions of a parameter array `P [lo:hi][..]` (`[N]` =
    /// `[0:N-1]`), outermost first; empty for a scalar parameter.
    pub array: Vec<(Expr, Expr)>,
    pub value: Expr,
    /// localparam: not overridable.
    pub local: bool,
    pub loc: Loc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Pos,
    Neg,
    Any,
}

#[derive(Clone, Debug)]
pub enum Sens {
    Star,
    List(Vec<(Edge, Expr)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlwaysKind {
    Always,
    Ff,
    Comb,
    Latch,
}

#[derive(Clone, Debug)]
pub struct CaseItem {
    /// Empty = default.
    pub labels: Vec<Expr>,
    pub body: Stmt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseKind {
    Case,
    Casez,
    Casex,
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Block(Option<String>, Vec<Stmt>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    Case(CaseKind, Expr, Vec<CaseItem>, Loc),
    /// blocking?, lhs, rhs
    Assign(bool, Expr, Expr, Loc),
    For(Box<Stmt>, Expr, Box<Stmt>, Box<Stmt>, Loc),
    /// Block-local variable declaration (at the start of a `begin ... end`).
    Decl(Box<VarDecl>),
    /// `return [expr];` inside a function.
    Return(Option<Expr>, Loc),
    /// `while (cond) body`
    While(Expr, Box<Stmt>, Loc),
    /// `do body while (cond);`
    DoWhile(Box<Stmt>, Expr, Loc),
    /// `repeat (count) body`
    Repeat(Expr, Box<Stmt>, Loc),
    /// `forever body`
    Forever(Box<Stmt>, Loc),
    Break(Loc),
    Continue(Loc),
    /// Task or void function call as a statement: `t(a, b);`.
    Call(String, Vec<Expr>, Loc),
    /// Statements with no hardware meaning ($display, delays, ...).
    Null,
}

#[derive(Clone, Debug)]
pub struct Always {
    pub kind: AlwaysKind,
    pub sens: Sens,
    pub body: Stmt,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct Inst {
    pub type_name: String,
    pub params: Vec<(Option<String>, Expr)>,
    pub name: String,
    pub array: Option<(Expr, Expr)>,
    /// (pin name or positional, expression or unconnected)
    pub conns: Vec<(Option<String>, Option<Expr>, Loc)>,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    /// A `task`: no result; called as a statement.
    pub is_task: bool,
    /// The body contains timing control (`#`, `@`, `wait`): simulation only.
    pub timing: bool,
    pub range: Option<(Expr, Expr)>,
    /// SV return type (`int unsigned`, a typedef name, ...); when set it gives the width.
    pub ty: Option<TypeSpec>,
    /// Arguments in order; `dir` is the direction (`ref` is `Inout`), `init`
    /// the default value.
    pub args: Vec<VarDecl>,
    pub locals: Vec<VarDecl>,
    pub body: Stmt,
    pub loc: Loc,
    /// Syntax errors found in the body: reported only when the function is
    /// called; a function that is never called is left out (HDL-W11).
    pub errors: Vec<q3acdc_text::Diag>,
    /// Uses a `string` argument, local or return type (simulation only).
    pub uses_string: bool,
}

/// One branch of a generate `case`: labels (empty = default) and its block.
#[derive(Clone, Debug)]
pub struct GenCaseItem {
    pub labels: Vec<Expr>,
    pub label: Option<String>,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug)]
pub enum Item {
    Var(VarDecl),
    Param(ParamDecl),
    Assign(Expr, Expr, Loc),
    Always(Always),
    Inst(Inst),
    /// for (genvar = init; cond; genvar = step) begin : label ... end
    GenFor {
        var: String,
        init: Expr,
        cond: Expr,
        step: Expr,
        label: Option<String>,
        items: Vec<Item>,
        loc: Loc,
    },
    GenIf {
        cond: Expr,
        then_items: Vec<Item>,
        else_items: Vec<Item>,
        label: Option<String>,
        loc: Loc,
    },
    GenBlock {
        label: Option<String>,
        items: Vec<Item>,
    },
    /// Generate `case (sel) ... endcase` (IEEE 1800-2017 §27.5).
    GenCase {
        sel: Expr,
        items: Vec<GenCaseItem>,
        loc: Loc,
    },
    /// Elaboration system task `$fatal/$error/$warning/$info(...)` (§20.11).
    ElabTask {
        name: String,
        args: Vec<Expr>,
        loc: Loc,
    },
    Function(Function),
    Typedef(String, TypeSpec, Loc),
}

#[derive(Clone, Debug)]
pub struct RtlModule {
    pub name: String,
    pub loc: Loc,
    pub params: Vec<ParamDecl>,
    pub port_order: Vec<String>,
    pub items: Vec<Item>,
    /// `(* q3acdc_... *)` attributes on declarations: (signal, attribute name, value).
    pub attrs: Vec<(String, String, String)>,
    /// `import pkg::*` (None) or `import pkg::name` (Some).
    pub imports: Vec<(String, Option<String>)>,
    /// Interfaces only: `modport name (input a, output b, ...)`.
    pub modports: Vec<(String, Vec<(Dir, String)>)>,
}

/// `package name; ... endpackage`: parameters, typedefs and functions.
#[derive(Clone, Debug)]
pub struct Package {
    pub name: String,
    pub items: Vec<Item>,
    pub loc: Loc,
}

#[derive(Clone, Debug, Default)]
pub struct RtlFile {
    pub modules: Vec<RtlModule>,
    pub packages: Vec<Package>,
    /// `interface ... endinterface`, parsed like modules.
    pub interfaces: Vec<RtlModule>,
}
