//! RTL -> structural netlist lowering (Brainstorm §2.1, policy L1–L8).
//!
//! Every declared signal keeps its name (bus bits `name[i]`); every register
//! bit becomes one `q3_dff*` instance named after the register bit; generated
//! logic carries `$` in its name (`<owner>$g<k>`, nets `<owner>$n<k>`) so it is
//! recognisable as internal. Nothing declared in the RTL is removed.
//! Arithmetic is lowered to real gates (ripple adders, comparators, barrel
//! shifters, shift-add multipliers) so constants and mux selects propagate
//! exactly; only `/`, `%` by a non-power-of-two are approximated (HDL-I01).
//! Block-local variables are nets named `<block>.<name>` (an unnamed block
//! is `$blk<line>`); a variable-base `+:`/`-:` on the left-hand side is a
//! per-bit decoder; generate `case` is lowered like generate `if`.
//! A memory may have several unpacked dimensions: each word is a variable
//! `m[i][j]` and each sub-array `m[i]` an array variable; an array port is
//! one netlist port per word.
//! Simulation-only code is left out with a warning (HDL-W10, HDL-W11).

use crate::ast::*;
use crate::parse::num;
use q3acdc_netlist::{self as nl, Dir};
use q3acdc_text::{Diag, Loc};
use std::collections::{BTreeMap, HashMap, HashSet};

/// One bit during lowering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum B {
    C0,
    C1,
    N(u32),
}

/// Value of a variable bit inside a procedural block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BV {
    Hold,
    Load(B),
    Cond(B, B),
}

#[derive(Clone, Debug)]
pub struct PortInfo {
    pub name: String,
    pub dir: Dir,
    pub width: usize,
    /// Unpacked dimensions of an array port (declared bounds, outermost
    /// first); its netlist ports are the words `name[i][j]...`.
    pub dims: Vec<(i64, i64)>,
}

/// Port order of modules that are not RTL (netlist modules, Liberty cells, primitives).
/// `(* attr *)` on a declaration: (module, signal, attribute, value).
pub type Attr = (String, String, String, String);
/// Lvalue targets, LSB-first: each bit lists alternatives (var, position, condition).
type Targets = Vec<Vec<(String, usize, Option<B>)>>;
/// Range, width, signedness and (struct or packed array) type of a declaration.
type Shape = (Option<(i64, i64)>, usize, bool, Option<TypeInfo>);

pub type ExternPorts<'a> = dyn Fn(&str) -> Option<Vec<String>> + 'a;

/// A resolved packed type: width, signedness, struct fields (name, LSB
/// offset, type) and, for a multi-dimensional array, its outer dimension
/// (msb, lsb, element type).
#[derive(Clone, Debug, Default)]
struct TypeInfo {
    width: usize,
    signed: bool,
    fields: Vec<(String, usize, TypeInfo)>,
    elem: Option<(i64, i64, Box<TypeInfo>)>,
    /// Declared range of a plain vector element (for selects inside it).
    vrange: Option<(i64, i64)>,
}

pub struct Ctx<'a> {
    rtl: HashMap<String, &'a RtlModule>,
    /// Packages of every file, in file order.
    pkgs: Vec<&'a Package>,
    /// Interfaces by name.
    ifaces: HashMap<String, &'a RtlModule>,
    ext: &'a ExternPorts<'a>,
    pub out: Vec<nl::Module>,
    done: HashMap<String, (String, Vec<PortInfo>)>,
    stack: Vec<String>,
    pub diags: Vec<Diag>,
    /// `(* q3acdc_... *)` attributes collected with full hierarchical-free names: (module, signal, attr, value).
    pub attrs: Vec<(String, String, String, String)>,
    /// Functions (by name and location) called from lowered code.
    called: HashSet<(String, Loc)>,
}

#[derive(Clone, Debug)]
struct Var {
    /// (msb, lsb) of the packed dimension; None = 1 bit.
    range: Option<(i64, i64)>,
    width: usize,
    dir: Option<Dir>,
    signed: bool,
    /// For memories: word indices (lo, hi); words are separate vars `name[i]`.
    array: Option<(i64, i64)>,
    /// Allocated bit nets (LSB-first), created on first use.
    bits: Option<Vec<B>>,
    loc: Loc,
    /// Function-local variable: no net, Hold reads as 0.
    temp: bool,
}

impl Var {
    fn index_to_pos(&self, idx: i64) -> Option<usize> {
        match self.range {
            None => (idx == 0).then_some(0),
            Some((msb, lsb)) => {
                if msb >= lsb {
                    (idx >= lsb && idx <= msb).then(|| (idx - lsb) as usize)
                } else {
                    (idx <= lsb && idx >= msb).then(|| (lsb - idx) as usize)
                }
            }
        }
    }
    fn pos_to_index(&self, pos: usize) -> Option<i64> {
        self.range.map(|(msb, lsb)| {
            if msb >= lsb {
                lsb + pos as i64
            } else {
                lsb - pos as i64
            }
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Seq,
    Comb,
}

#[derive(Clone, PartialEq)]
struct Env {
    vals: BTreeMap<String, Vec<BV>>,
    blocking: HashSet<String>,
    /// A `return` was executed (on the paths where this is 1).
    done: B,
    /// A `break` left the innermost loop (on the paths where this is 1).
    brk: B,
    /// A `continue` skips the rest of the current loop pass.
    cont: B,
}

impl Default for Env {
    fn default() -> Self {
        Env {
            vals: BTreeMap::new(),
            blocking: HashSet::new(),
            done: B::C0,
            brk: B::C0,
            cont: B::C0,
        }
    }
}

/// One element of an assignment pattern's target: its index (arrays) or
/// member name (structs) and its type.
#[derive(Clone, Debug)]
struct Slot {
    idx: Option<i64>,
    name: Option<String>,
    ty: TypeInfo,
}

/// The loop being unrolled: the `break`/`return` flags it produced. On a
/// path that is still in the loop each of them is 0 (they only rise).
#[derive(Default)]
struct LoopFacts {
    left: HashSet<B>,
    /// `return` flags: they also leave every enclosing loop.
    dones: HashSet<B>,
}

/// Evaluation of a loop condition over the values of a procedural block,
/// on the paths that are still in the loop.
struct LiveEnv<'e> {
    env: &'e Env,
    mode: Mode,
    memo: HashMap<u32, Option<bool>>,
}

/// Indices from the left bound `a` to the right bound `b`.
fn bound_order(a: i64, b: i64) -> Box<dyn Iterator<Item = i64>> {
    if a >= b {
        Box::new((b..=a).rev())
    } else {
        Box::new(a..=b)
    }
}

/// Same packed type (for a pattern type key): same shape and width;
/// signedness is not compared (a parameter array keeps no signedness).
fn same_type(a: &TypeInfo, b: &TypeInfo) -> bool {
    a.width == b.width
        && a.fields.len() == b.fields.len()
        && a.fields
            .iter()
            .zip(&b.fields)
            .all(|(x, y)| x.0 == y.0 && same_type(&x.2, &y.2))
        && a.elem.is_some() == b.elem.is_some()
}

pub fn lower_design(
    files: &[RtlFile],
    top: &str,
    ext: &ExternPorts,
) -> (Vec<nl::Module>, Vec<Diag>, Vec<Attr>) {
    let mut cx = Ctx {
        rtl: HashMap::new(),
        pkgs: files.iter().flat_map(|f| f.packages.iter()).collect(),
        ifaces: files
            .iter()
            .flat_map(|f| f.interfaces.iter())
            .map(|i| (i.name.clone(), i))
            .collect(),
        ext,
        out: Vec::new(),
        done: HashMap::new(),
        stack: Vec::new(),
        diags: Vec::new(),
        attrs: Vec::new(),
        called: HashSet::new(),
    };
    let mut order = Vec::new();
    for f in files {
        for m in &f.modules {
            if cx.rtl.contains_key(&m.name) {
                cx.diags.push(
                    Diag::error(
                        "HDL-E01",
                        m.loc,
                        format!("module '{}' is defined more than once", m.name),
                    )
                    .with_objects(vec![m.name.clone()]),
                );
                continue;
            }
            cx.rtl.insert(m.name.clone(), m);
            order.push(m.name.clone());
        }
    }
    if cx.rtl.contains_key(top) {
        cx.lower_module(top, &[], &Loc::none());
    }
    // every other module with default parameters, so netlist modules may instantiate RTL ones
    for name in order {
        cx.lower_module(&name, &[], &Loc::none());
    }
    // simulation-only functions that nothing calls are left out (F10)
    for f in files {
        let items = f
            .modules
            .iter()
            .chain(f.interfaces.iter())
            .flat_map(|m| m.items.iter())
            .chain(f.packages.iter().flat_map(|p| p.items.iter()));
        for it in items {
            let Item::Function(func) = it else { continue };
            if cx.called.contains(&(func.name.clone(), func.loc)) {
                continue;
            }
            if func.is_task && func.timing {
                // only simulation code (an `initial` block) can call it
                cx.diags.push(
                    Diag::warning(
                        "HDL-W10",
                        func.loc,
                        format!(
                            "task '{}' with timing control left out: simulation only, no hardware",
                            func.name
                        ),
                    )
                    .with_objects(vec![func.name.clone()]),
                );
                continue;
            }
            let what = if func.is_task { "task" } else { "function" };
            let why = match func.errors.first() {
                Some(e) => format!("not synthesizable ({})", e.message),
                None if func.uses_string => "uses the simulation-only type 'string'".to_string(),
                None => continue,
            };
            cx.diags.push(
                Diag::warning(
                    "HDL-W11",
                    func.loc,
                    format!("{what} '{}' is never called and {why}: left out", func.name),
                )
                .with_objects(vec![func.name.clone()]),
            );
        }
    }
    (cx.out, cx.diags, cx.attrs)
}

/// A constant unpacked parameter array: declared bounds of each dimension
/// (outermost first) and the element values, row-major over ascending
/// indices, each `width` bits.
#[derive(Clone, Debug)]
struct CArray {
    dims: Vec<(i64, i64)>,
    width: usize,
    vals: Vec<i128>,
}

impl CArray {
    /// Element at one index per dimension.
    fn get(&self, idx: &[i128]) -> Option<i128> {
        if idx.len() != self.dims.len() {
            return None;
        }
        let mut p: usize = 0;
        for (&(a, b), &i) in self.dims.iter().zip(idx) {
            let (lo, hi) = (a.min(b) as i128, a.max(b) as i128);
            if i < lo || i > hi {
                return None;
            }
            p = p * (hi - lo + 1) as usize + (i - lo) as usize;
        }
        self.vals.get(p).copied()
    }
}

/// Number of elements of dimensions `dims` (saturating).
fn dims_count(dims: &[(i64, i64)]) -> u128 {
    dims.iter().fold(1u128, |n, &(a, b)| {
        n.saturating_mul((a - b).unsigned_abs() as u128 + 1)
    })
}

/// Same unpacked shape: as many dimensions, each of the same size.
fn same_shape(a: &[(i64, i64)], b: &[(i64, i64)]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| (x.0 - x.1).abs() == (y.0 - y.1).abs())
}

/// An unpacked shape as written with sizes: `[4][2]`.
fn shape_text(dims: &[(i64, i64)]) -> String {
    dims.iter()
        .map(|&(a, b)| format!("[{}]", (a - b).unsigned_abs() + 1))
        .collect()
}

/// `e` as an index chain `n[i][j]...`: the root name and its loc, and the
/// indices, leftmost first.
fn index_chain(e: &Expr) -> Option<(&str, Loc, Vec<&Expr>)> {
    let mut idx = Vec::new();
    let mut e = e;
    while let Expr::Index(b, i, _) = e {
        idx.push(&**i);
        e = b;
    }
    let Expr::Id(n, l) = e else { return None };
    idx.reverse();
    Some((n, *l, idx))
}

/// The elements of array-valued `e` of shape `dims`, each as an index
/// chain on `e`, row-major from the left bound of every dimension.
fn elem_exprs(e: &Expr, dims: &[(i64, i64)]) -> Vec<Expr> {
    let Some((&(a, b), rest)) = dims.split_first() else {
        return vec![e.clone()];
    };
    let l = *e.loc();
    bound_order(a, b)
        .flat_map(|i| {
            let w = Expr::Index(Box::new(e.clone()), Box::new(num(i, &l)), l);
            elem_exprs(&w, rest)
        })
        .collect()
}

/// Names of the elements `base[i][j]...` of shape `dims`, in the order of
/// `elem_exprs`.
fn elem_names(base: &str, dims: &[(i64, i64)]) -> Vec<String> {
    let Some((&(a, b), rest)) = dims.split_first() else {
        return vec![base.to_string()];
    };
    bound_order(a, b)
        .flat_map(|i| elem_names(&format!("{base}[{i}]"), rest))
        .collect()
}

/// The value of one index of an array access: constant or bits.
enum IdxVal {
    Const(i128),
    Bits(Vec<B>),
}

impl<'a> Ctx<'a> {
    /// Lower `name` with parameter overrides; returns (specialised module name, ports).
    fn lower_module(
        &mut self,
        name: &str,
        overrides: &[(String, i128)],
        at: &Loc,
    ) -> Option<(String, Vec<PortInfo>)> {
        let m = *self.rtl.get(name)?;
        if self.stack.iter().any(|s| s == name) {
            self.diags.push(
                Diag::error(
                    "NET-E06",
                    *at,
                    format!("recursive instantiation of module '{name}'"),
                )
                .with_objects(vec![name.to_string()]),
            );
            return None;
        }
        // evaluate parameters: header + body (non-local overridable)
        let mut ml = ML::new(self, m);
        ml.load_packages();
        let mut key_vals = Vec::new();
        let mut is_default = true;
        let mut all_params: Vec<&ParamDecl> = m.params.iter().collect();
        for it in &m.items {
            if let Item::Param(p) = it {
                all_params.push(p);
            }
        }
        // diagnostics of parameter values: given once per specialisation; a
        // body localparam is evaluated again (in order) with the items
        let mut pdiags: Vec<Diag> = Vec::new();
        let n_header = m.params.len();
        for (k, p) in all_params.iter().enumerate() {
            let again = k >= n_header && p.local;
            if !p.array.is_empty() {
                if !p.local && overrides.iter().any(|o| o.0 == p.name) {
                    ml.err(
                        "HDL-E02",
                        at,
                        format!("overriding parameter array '{}' is not supported", p.name),
                    );
                }
                let n0 = ml.cx.diags.len();
                ml.param_array(p, p.name.clone());
                let d: Vec<Diag> = ml.cx.diags.drain(n0..).collect();
                if !again {
                    pdiags.extend(d);
                }
                continue;
            }
            let ov = if p.local {
                None
            } else {
                overrides.iter().find(|o| o.0 == p.name).map(|o| o.1)
            };
            let n0 = ml.cx.diags.len();
            let def = ml.param_value(p).unwrap_or(0);
            let d: Vec<Diag> = ml.cx.diags.drain(n0..).collect();
            if !again {
                pdiags.extend(d);
            }
            let v = ov.unwrap_or(def);
            if ov.is_some() && v != def {
                is_default = false;
            }
            let w = match &p.range {
                Some((a, b)) => match (ml.const_eval(a), ml.const_eval(b)) {
                    (Some(a), Some(b)) => (a - b).unsigned_abs() as usize + 1,
                    _ => 32,
                },
                None => 32,
            };
            ml.consts.insert(p.name.clone(), (v, w));
            if !p.local {
                key_vals.push(format!("{}={}", p.name, v));
            }
        }
        for (o, _) in overrides {
            if !all_params.iter().any(|p| &p.name == o && !p.local) {
                ml.cx.diags.push(
                    Diag::error(
                        "HDL-E05",
                        *at,
                        format!("module '{name}' has no parameter '{o}'"),
                    )
                    .with_objects(vec![name.to_string(), o.clone()]),
                );
            }
        }
        let key = format!("{name}#{}", key_vals.join(","));
        if let Some(d) = ml.cx.done.get(&key) {
            return Some(d.clone());
        }
        ml.cx.diags.extend(pdiags);
        let spec = if is_default {
            name.to_string()
        } else {
            format!("{name}#({})", key_vals.join(","))
        };
        ml.cx.stack.push(name.to_string());
        ml.out.name = spec.clone().into();
        let ports = ml.run();
        let cx = ml.cx;
        cx.stack.pop();
        cx.done.insert(key, (spec.clone(), ports.clone()));
        Some((spec, ports))
    }
}

/// Per-module lowering state.
struct ML<'c, 'a> {
    cx: &'c mut Ctx<'a>,
    m: &'a RtlModule,
    consts: HashMap<String, (i128, usize)>,
    vars: HashMap<String, Var>,
    funcs: HashMap<String, &'a Function>,
    /// generate scope prefixes, innermost last ("" = module)
    scopes: Vec<String>,
    genblk: u32,
    out: nl::Module,
    /// net table for B::N
    nets: Vec<(String, Option<i64>)>,
    owner_used: HashMap<String, u32>,
    owner: String,
    ctr: u32,
    cache: HashMap<(&'static str, B, B, B), B>,
    func_depth: u32,
    /// typedefs (scoped names, and `pkg::name`)
    types: HashMap<String, TypeInfo>,
    /// variables of a struct or multi-dimensional packed type
    vtypes: HashMap<String, TypeInfo>,
    /// interface ports: port name -> expanded ports `name.sig` (modport order)
    iface_ports: HashMap<String, Vec<String>>,
    /// constant unpacked parameter arrays (scoped names)
    carrays: HashMap<String, CArray>,
    /// result variables of the functions being lowered, innermost last
    ret_stack: Vec<String>,
    /// loops being unrolled in the current function or block, innermost last
    loops: Vec<LoopFacts>,
    /// loops being unrolled anywhere (also around the current function call)
    loop_depth: u32,
    /// inputs of each gate built inside a loop (op, a, b, c), to evaluate
    /// loop conditions on the paths still in the loop
    rev: HashMap<B, (&'static str, B, B, B)>,
}

const MAX_LOOP: usize = 1 << 16;

impl<'c, 'a> ML<'c, 'a> {
    fn new(cx: &'c mut Ctx<'a>, m: &'a RtlModule) -> Self {
        ML {
            cx,
            m,
            consts: HashMap::new(),
            vars: HashMap::new(),
            funcs: HashMap::new(),
            scopes: vec![String::new()],
            genblk: 0,
            out: nl::Module {
                name: m.name.clone().into(),
                loc: m.loc,
                port_order: m.port_order.clone(),
                ports: Vec::new(),
                nets: Vec::new(),
                assigns: Vec::new(),
                instances: Vec::new(),
            },
            nets: Vec::new(),
            owner_used: HashMap::new(),
            owner: "$top".into(),
            ctr: 0,
            cache: HashMap::new(),
            func_depth: 0,
            types: HashMap::new(),
            vtypes: HashMap::new(),
            iface_ports: HashMap::new(),
            carrays: HashMap::new(),
            ret_stack: Vec::new(),
            loops: Vec::new(),
            loop_depth: 0,
            rev: HashMap::new(),
        }
    }

    // ------------------------------------------------------------ SV interfaces
    fn iface_of(&self, t: &TypeSpec) -> Option<(&'a RtlModule, Option<String>)> {
        let TypeSpec::Named(n, dims, _) = t else {
            return None;
        };
        if !dims.is_empty() {
            return None;
        }
        let (i, mp) = match n.split_once('.') {
            Some((i, mp)) => (i, Some(mp.to_string())),
            None => (n.as_str(), None),
        };
        self.cx.ifaces.get(i).map(|m| (*m, mp))
    }

    /// Evaluate an interface's parameters (with overrides) in the current scope.
    fn iface_params(&mut self, ifc: &'a RtlModule, overrides: &[(String, i128)]) {
        let mut all: Vec<&ParamDecl> = ifc.params.iter().collect();
        all.extend(ifc.items.iter().filter_map(|i| match i {
            Item::Param(p) => Some(p),
            _ => None,
        }));
        for p in all {
            if !p.array.is_empty() {
                let k = self.scoped(&p.name);
                self.param_array(p, k);
                continue;
            }
            let ov = (!p.local)
                .then(|| overrides.iter().find(|o| o.0 == p.name).map(|o| o.1))
                .flatten();
            let v = match ov {
                Some(v) => v,
                None => self.param_value(p).unwrap_or(0),
            };
            let w = self.param_width(&p.range);
            let k = self.scoped(&p.name);
            self.consts.insert(k, (v, w));
        }
    }

    /// An interface instance: its signals become `name.sig` in this module,
    /// and its own logic is lowered once, here.
    fn iface_instance(&mut self, inst: &'a Inst, ifc: &'a RtlModule, decl_pass: bool) {
        if inst.array.is_some() {
            self.err(
                "HDL-E02",
                &inst.loc,
                "arrays of interface instances are not supported",
            );
            return;
        }
        let mut ov = Vec::new();
        let header: Vec<&ParamDecl> = ifc.params.iter().filter(|p| !p.local).collect();
        for (k, (n, e)) in inst.params.iter().enumerate() {
            let Some(v) = self.const_eval(e) else {
                self.err(
                    "HDL-E05",
                    e.loc(),
                    "instance parameter values must be constant",
                );
                continue;
            };
            match n {
                Some(n) => ov.push((n.clone(), v)),
                None => match header.get(k) {
                    Some(p) => ov.push((p.name.clone(), v)),
                    None => self.err("HDL-E05", &inst.loc, "too many parameter values"),
                },
            }
        }
        let pfx = format!("{}{}.", self.scopes.last().unwrap(), inst.name);
        self.scopes.push(pfx);
        if decl_pass {
            self.iface_params(ifc, &ov);
        }
        self.items(&ifc.items, decl_pass);
        self.scopes.pop();
    }

    /// An interface port `ifc.mp name`: one port per modport signal, named
    /// `name.sig`, with the modport's direction.
    fn iface_port(&mut self, d: &VarDecl, ifc: &'a RtlModule, mp: Option<String>) {
        let generic: Vec<(Dir, String)>;
        let (mp, sigs) = match mp {
            Some(mp) => match ifc.modports.iter().find(|m| m.0 == mp) {
                Some((_, sigs)) => (mp, sigs),
                None => {
                    self.err(
                        "HDL-E01",
                        &d.loc,
                        format!("interface '{}' has no modport '{mp}'", ifc.name),
                    );
                    return;
                }
            },
            None => {
                // generic interface port: a signal this module (or a child it
                // passes the interface to) drives is an output, others inputs
                generic = ifc
                    .items
                    .iter()
                    .filter_map(|i| match i {
                        Item::Var(v) => Some(v.name.clone()),
                        _ => None,
                    })
                    .map(|sig| {
                        let dir = if iface_sig_driven(self.cx, self.m, &d.name, &sig, 0) {
                            Dir::Output
                        } else {
                            Dir::Input
                        };
                        (dir, sig)
                    })
                    .collect();
                (String::new(), &generic)
            }
        };
        let pfx = format!("{}{}.", self.scopes.last().unwrap(), d.name);
        self.scopes.push(pfx);
        self.iface_params(ifc, &[]);
        let mut names = Vec::new();
        for (dir, sig) in sigs {
            let decl = ifc.items.iter().find_map(|i| match i {
                Item::Var(v) if &v.name == sig => Some(v),
                _ => None,
            });
            let Some(v) = decl else {
                self.err(
                    "HDL-E01",
                    &d.loc,
                    format!(
                        "modport '{mp}' names '{sig}', which interface '{}' does not declare",
                        ifc.name
                    ),
                );
                continue;
            };
            let mut pv = v.clone();
            pv.dir = Some(*dir);
            pv.init = None;
            self.declare(&pv);
            names.push(format!("{}.{sig}", d.name));
        }
        self.scopes.pop();
        self.iface_ports.insert(d.name.clone(), names);
    }

    /// `b.sig` (and selects on it) for an interface signal: the flat name.
    fn iface_flat(&self, e: &Expr) -> Option<Expr> {
        match e {
            Expr::Member(b, f, l) => {
                if let Expr::Id(n, _) = &**b {
                    let flat = format!("{n}.{f}");
                    if self.resolve(&flat).is_some() {
                        return Some(Expr::Id(flat, *l));
                    }
                }
                let nb = self.iface_flat(b)?;
                Some(Expr::Member(Box::new(nb), f.clone(), *l))
            }
            Expr::Index(b, i, l) => Some(Expr::Index(Box::new(self.iface_flat(b)?), i.clone(), *l)),
            Expr::Range(b, h, lo, l) => Some(Expr::Range(
                Box::new(self.iface_flat(b)?),
                h.clone(),
                lo.clone(),
                *l,
            )),
            Expr::Part(b, x, w, up, l) => Some(Expr::Part(
                Box::new(self.iface_flat(b)?),
                x.clone(),
                w.clone(),
                *up,
                *l,
            )),
            _ => None,
        }
    }

    // ------------------------------------------------------------ SV types
    /// Bring every package's parameters, typedefs and functions in as
    /// `pkg::name`, then the imported ones under their plain names.
    fn load_packages(&mut self) {
        let pkgs = self.cx.pkgs.clone();
        let mut seen: HashSet<&str> = HashSet::new();
        for pk in pkgs {
            if !seen.insert(pk.name.as_str()) {
                let l = pk.loc;
                self.err(
                    "HDL-E01",
                    &l,
                    format!("package '{}' is defined more than once", pk.name),
                );
                continue;
            }
            let pfx = format!("{}::", pk.name);
            // names of this package are visible unqualified while it is evaluated
            let mut local: Vec<String> = Vec::new();
            for it in &pk.items {
                match it {
                    Item::Param(p) if !p.array.is_empty() => {
                        self.param_array(p, p.name.clone());
                        let a = self.carrays[&p.name].clone();
                        self.carrays.insert(format!("{pfx}{}", p.name), a);
                        local.push(p.name.clone());
                    }
                    Item::Param(p) => {
                        let v = self.param_value(p).unwrap_or(0);
                        let w = self.param_width(&p.range);
                        self.consts.insert(format!("{pfx}{}", p.name), (v, w));
                        self.consts.insert(p.name.clone(), (v, w));
                        local.push(p.name.clone());
                    }
                    Item::Typedef(n, t, l) => {
                        let before: HashSet<String> = self.consts.keys().cloned().collect();
                        let ti = self.resolve_type(t, l, &pfx);
                        // enum members were added as `pkg::M`; make them visible as `M` too
                        let new: Vec<String> = self
                            .consts
                            .keys()
                            .filter(|k| !before.contains(*k))
                            .cloned()
                            .collect();
                        for k in new {
                            if let Some(m) = k.strip_prefix(&pfx) {
                                let v = self.consts[&k];
                                self.consts.insert(m.to_string(), v);
                                local.push(m.to_string());
                            }
                        }
                        self.types.insert(format!("{pfx}{n}"), ti.clone());
                        self.types.insert(n.clone(), ti);
                        local.push(n.clone());
                    }
                    Item::Function(f) => {
                        self.funcs.insert(format!("{pfx}{}", f.name), f);
                    }
                    _ => {}
                }
            }
            for n in local {
                self.consts.remove(&n);
                self.types.remove(&n);
                self.carrays.remove(&n);
            }
        }
        let imports = self.m.imports.clone();
        for (pkg, name) in &imports {
            let pfx = format!("{pkg}::");
            if !self.cx.pkgs.iter().any(|p| &p.name == pkg) {
                let l = self.m.loc;
                self.err("HDL-E01", &l, format!("package '{pkg}' is not defined"));
                continue;
            }
            let pick = |k: &str| -> Option<String> {
                let m = k.strip_prefix(&pfx)?;
                name.as_ref().is_none_or(|n| n == m).then(|| m.to_string())
            };
            let cs: Vec<(String, (i128, usize))> = self
                .consts
                .iter()
                .filter_map(|(k, v)| pick(k).map(|m| (m, *v)))
                .collect();
            self.consts.extend(cs);
            let ca: Vec<(String, CArray)> = self
                .carrays
                .iter()
                .filter_map(|(k, v)| pick(k).map(|m| (m, v.clone())))
                .collect();
            self.carrays.extend(ca);
            let ts: Vec<(String, TypeInfo)> = self
                .types
                .iter()
                .filter_map(|(k, v)| pick(k).map(|m| (m, v.clone())))
                .collect();
            self.types.extend(ts);
            let fs: Vec<(String, &'a Function)> = self
                .funcs
                .iter()
                .filter_map(|(k, v)| pick(k).map(|m| (m, *v)))
                .collect();
            self.funcs.extend(fs);
        }
    }

    fn param_width(&mut self, r: &Option<(Expr, Expr)>) -> usize {
        match r {
            Some((a, b)) => match (self.const_eval(a), self.const_eval(b)) {
                (Some(a), Some(b)) => (a - b).unsigned_abs() as usize + 1,
                _ => 32,
            },
            None => 32,
        }
    }

    /// Evaluate an unpacked parameter array `P [lo:hi][..] = '{a, b, ...}`
    /// (nested patterns for several dimensions, or `'{default: v}`) into
    /// `carrays[key]`.
    fn param_array(&mut self, p: &ParamDecl, key: String) {
        let mut dims = Vec::new();
        for r in &p.array {
            let Some(d) = self.eval_range(&Some(r.clone()), &p.loc) else {
                return;
            };
            dims.push(d);
        }
        let width = self.param_width(&p.range);
        let n = dims_count(&dims);
        if n > 1 << 20 {
            self.err(
                "HDL-E05",
                &p.loc,
                format!("parameter array '{}' is too large", p.name),
            );
            return;
        }
        let mut vals = vec![0i128; n as usize];
        match &p.value {
            Expr::Pattern(pat, l) => {
                // the first positional item goes to the left bound of the declared range
                let vrange = p.range.as_ref().and_then(|(x, y)| {
                    Some((self.const_eval(x)? as i64, self.const_eval(y)? as i64))
                });
                let ety = TypeInfo {
                    width,
                    vrange,
                    ..TypeInfo::default()
                };
                self.carray_fill(&mut vals, &dims, 0, pat, l, &ety, &p.name);
            }
            e => self.err(
                "HDL-E02",
                e.loc(),
                format!(
                    "parameter array '{}' needs an assignment pattern '{{...}}'",
                    p.name
                ),
            ),
        }
        self.carrays.insert(key, CArray { dims, width, vals });
    }

    /// Fill the elements of a parameter array below flat offset `base` from
    /// pattern `pat` over dimensions `dims` (a nested pattern per sub-array).
    #[allow(clippy::too_many_arguments)]
    fn carray_fill(
        &mut self,
        vals: &mut [i128],
        dims: &[(i64, i64)],
        base: usize,
        pat: &Pattern,
        l: &Loc,
        ety: &TypeInfo,
        name: &str,
    ) {
        let Some((&(a, b), rest)) = dims.split_first() else {
            return;
        };
        let lo = a.min(b);
        let inner = dims_count(rest) as usize;
        let sub = !rest.is_empty();
        let (ty, pat) = if sub {
            (TypeInfo::default(), self.nest_default(pat, l))
        } else {
            (ety.clone(), pat.clone())
        };
        let slots: Vec<Slot> = bound_order(a, b)
            .map(|i| Slot {
                idx: Some(i),
                name: None,
                ty: ty.clone(),
            })
            .collect();
        let width = ety.width;
        let mask = |v: i128| {
            if width >= 127 {
                v
            } else {
                v & ((1i128 << width) - 1)
            }
        };
        let Some(items) = self.pattern_values(&pat, l, &slots) else {
            return;
        };
        for (s, it) in slots.iter().zip(items) {
            let off = base + (s.idx.unwrap_or(lo) - lo) as usize * inner;
            if sub {
                match &it {
                    Expr::Pattern(q, ql) => self.carray_fill(vals, rest, off, q, ql, ety, name),
                    _ => self.err(
                        "HDL-E05",
                        it.loc(),
                        format!(
                            "an element of parameter array '{name}' is a sub-array: it needs an assignment pattern"
                        ),
                    ),
                }
                continue;
            }
            let e = self.slot_value(&it, &s.ty);
            match self.const_eval(&e) {
                Some(v) => vals[off] = mask(v),
                None => self.err("HDL-E05", it.loc(), "parameter value must be constant"),
            }
        }
    }

    /// Pattern `p` for an array whose elements are sub-arrays: its `default`
    /// and type keys apply to the words inside every sub-array (IEEE
    /// 1800-2017 §10.9.1), so they move into a nested `'{type: v, default: x}`
    /// that becomes the default of each sub-array.
    fn nest_default(&mut self, p: &Pattern, pl: &Loc) -> Pattern {
        if p.repl.is_some() {
            return p.clone();
        }
        let mut keep = Vec::new();
        let mut inner = Vec::new();
        for (k, v) in &p.items {
            let to_inner = match k {
                // a pattern or an array is the value of a whole sub-array
                PatKey::Default => !matches!(v, Expr::Pattern(..)) && self.arr_shape(v).is_none(),
                PatKey::Type(_) => true,
                PatKey::Name(nm) => {
                    self.resolve_const(nm).is_none()
                        && self.resolve(nm).is_none()
                        && self.lookup_type(nm).is_some()
                }
                _ => false,
            };
            if to_inner {
                inner.push((k.clone(), v.clone()));
            } else {
                keep.push((k.clone(), v.clone()));
            }
        }
        if inner.is_empty() {
            return p.clone();
        }
        keep.push((
            PatKey::Default,
            Expr::Pattern(
                Box::new(Pattern {
                    items: inner,
                    repl: None,
                }),
                *pl,
            ),
        ));
        Pattern {
            items: keep,
            repl: None,
        }
    }

    /// Value of a scalar parameter; an assignment pattern is expanded
    /// against the declared range (or 32 bits).
    fn param_value(&mut self, p: &ParamDecl) -> Option<i128> {
        if let Expr::Pattern(pat, l) = &p.value {
            let width = self.param_width(&p.range);
            let vrange = p
                .range
                .as_ref()
                .and_then(|(x, y)| Some((self.const_eval(x)? as i64, self.const_eval(y)? as i64)));
            let ti = TypeInfo {
                width,
                vrange,
                ..TypeInfo::default()
            };
            let e = self.expand_pattern(pat, l, &ti)?;
            return self.const_eval(&e);
        }
        self.const_eval(&p.value)
    }

    // ------------------------------------------------------------ assignment patterns
    /// The elements of a packed type, left (most significant) first: struct
    /// members, packed-array elements, or the bits of a plain vector.
    fn type_slots(&self, ti: &TypeInfo) -> Vec<Slot> {
        if !ti.fields.is_empty() {
            return ti
                .fields
                .iter()
                .map(|(n, _, t)| Slot {
                    idx: None,
                    name: Some(n.clone()),
                    ty: t.clone(),
                })
                .collect();
        }
        if let Some((msb, lsb, et)) = &ti.elem {
            return bound_order(*msb, *lsb)
                .map(|i| Slot {
                    idx: Some(i),
                    name: None,
                    ty: (**et).clone(),
                })
                .collect();
        }
        let (msb, lsb) = ti.vrange.unwrap_or((ti.width.max(1) as i64 - 1, 0));
        bound_order(msb, lsb)
            .map(|i| Slot {
                idx: Some(i),
                name: None,
                ty: TypeInfo {
                    width: 1,
                    ..TypeInfo::default()
                },
            })
            .collect()
    }

    /// Match pattern `p` against the elements `slots` of its target and
    /// return the item of each element. Precedence (IEEE 1800-2017
    /// §10.9.1): index or member key, then type key (the last matching one),
    /// then `default`. Errors are HDL-E05 (and give None).
    fn pattern_values(&mut self, p: &Pattern, l: &Loc, slots: &[Slot]) -> Option<Vec<Expr>> {
        let n = slots.len();
        if let Some(c) = &p.repl {
            let Some(k) = self.const_eval(c) else {
                self.err("HDL-E05", l, "pattern replication count must be constant");
                return None;
            };
            let total = k.max(0) as usize * p.items.len();
            if total != n || p.items.is_empty() {
                self.err(
                    "HDL-E05",
                    l,
                    format!(
                        "replicated assignment pattern has {total} item(s) but its target has {n} element(s)"
                    ),
                );
                return None;
            }
            return Some(
                (0..n)
                    .map(|i| p.items[i % p.items.len()].1.clone())
                    .collect(),
            );
        }
        let pos = p
            .items
            .iter()
            .filter(|(k, _)| matches!(k, PatKey::Pos))
            .count();
        if pos > 0 && pos < p.items.len() {
            self.err(
                "HDL-E05",
                l,
                "assignment pattern mixes positional and keyed items",
            );
            return None;
        }
        if pos > 0 {
            if pos != n {
                self.err(
                    "HDL-E05",
                    l,
                    format!(
                        "assignment pattern has {pos} item(s) but its target has {n} element(s)"
                    ),
                );
                return None;
            }
            return Some(p.items.iter().map(|x| x.1.clone()).collect());
        }
        let is_struct = slots.first().is_some_and(|s| s.name.is_some());
        let mut by_slot: Vec<Option<Expr>> = vec![None; n];
        let mut by_type: Vec<(TypeInfo, Expr)> = Vec::new();
        let mut default: Option<Expr> = None;
        for (k, v) in &p.items {
            let vl = *v.loc();
            let idx = match k {
                PatKey::Pos => continue,
                PatKey::Default => {
                    if default.is_some() {
                        self.err(
                            "HDL-E05",
                            &vl,
                            "duplicate 'default' key in assignment pattern",
                        );
                        return None;
                    }
                    default = Some(v.clone());
                    continue;
                }
                PatKey::Type(t) => {
                    let pfx = self.scoped("");
                    let ti = self.resolve_type(t, &vl, &pfx);
                    by_type.push((ti, v.clone()));
                    continue;
                }
                PatKey::Name(nm) => {
                    if let Some(s) = slots.iter().position(|s| s.name.as_deref() == Some(nm)) {
                        Some(s)
                    } else if self.resolve_const(nm).is_none()
                        && self.resolve(nm).is_none()
                        && let Some(ti) = self.lookup_type(nm)
                    {
                        by_type.push((ti, v.clone()));
                        continue;
                    } else if is_struct {
                        self.err(
                            "HDL-E05",
                            &vl,
                            format!("assignment pattern key '{nm}' is not a member of the struct"),
                        );
                        return None;
                    } else {
                        None
                    }
                }
                PatKey::Index(_) if is_struct => {
                    self.err(
                        "HDL-E05",
                        &vl,
                        "a struct assignment pattern needs member names as keys",
                    );
                    return None;
                }
                PatKey::Index(_) => None,
            };
            let s = match idx {
                Some(s) => s,
                None => {
                    let ke = match k {
                        PatKey::Name(nm) => Expr::Id(nm.clone(), vl),
                        PatKey::Index(e) => e.clone(),
                        _ => continue,
                    };
                    let Some(i) = self.const_eval(&ke) else {
                        self.err("HDL-E05", &vl, "assignment pattern index must be constant");
                        return None;
                    };
                    match slots.iter().position(|s| s.idx.map(i128::from) == Some(i)) {
                        Some(s) => s,
                        None => {
                            self.err(
                                "HDL-E05",
                                &vl,
                                format!("assignment pattern index {i} is out of range"),
                            );
                            return None;
                        }
                    }
                }
            };
            if by_slot[s].is_some() {
                let key = match (&slots[s].name, slots[s].idx) {
                    (Some(nm), _) => nm.clone(),
                    (None, Some(i)) => i.to_string(),
                    _ => String::new(),
                };
                self.err(
                    "HDL-E05",
                    &vl,
                    format!("duplicate key '{key}' in assignment pattern"),
                );
                return None;
            }
            by_slot[s] = Some(v.clone());
        }
        let mut out = Vec::with_capacity(n);
        for (s, v) in slots.iter().zip(by_slot) {
            let v = v
                .or_else(|| {
                    by_type
                        .iter()
                        .rev()
                        .find(|(t, _)| same_type(t, &s.ty))
                        .map(|x| x.1.clone())
                })
                .or_else(|| default.clone());
            match v {
                Some(v) => out.push(v),
                None => {
                    let what = match (&s.name, s.idx) {
                        (Some(nm), _) => format!("member '{nm}'"),
                        (None, Some(i)) => format!("element {i}"),
                        _ => "an element".into(),
                    };
                    self.err(
                        "HDL-E05",
                        l,
                        format!("assignment pattern gives no value to {what} and has no 'default'"),
                    );
                    return None;
                }
            }
        }
        Some(out)
    }

    /// Item `v` of a pattern for an element of type `ty`: a nested pattern
    /// is expanded against the element, anything else takes its width.
    fn slot_value(&mut self, v: &Expr, ty: &TypeInfo) -> Expr {
        let l = *v.loc();
        let e = match v {
            Expr::Pattern(q, ql) => self.expand_pattern(q, ql, ty).unwrap_or_else(|| v.clone()),
            _ => v.clone(),
        };
        Expr::Cast(Box::new(num(ty.width.max(1) as i64, &l)), Box::new(e), l)
    }

    /// Expand pattern `p` against a packed target of type `ti`: a
    /// concatenation of one sized item per element (first = most
    /// significant). None keeps the 0.2.0 reading of a positional pattern
    /// whose item count differs from the bit count of a plain vector (equal
    /// slices of the target).
    fn expand_pattern(&mut self, p: &Pattern, l: &Loc, ti: &TypeInfo) -> Option<Expr> {
        let plain = ti.fields.is_empty() && ti.elem.is_none();
        if plain
            && p.repl.is_none()
            && p.items.iter().all(|x| matches!(x.0, PatKey::Pos))
            && p.items.len() != ti.width.max(1)
        {
            return None;
        }
        let slots = self.type_slots(ti);
        let zero = || {
            Expr::Cast(
                Box::new(num(ti.width.max(1) as i64, l)),
                Box::new(Expr::Fill(b'0', *l)),
                *l,
            )
        };
        let Some(vals) = self.pattern_values(p, l, &slots) else {
            return Some(zero());
        };
        let items: Vec<Expr> = slots
            .iter()
            .zip(&vals)
            .map(|(s, v)| self.slot_value(v, &s.ty))
            .collect();
        Some(Expr::Concat(items, *l))
    }

    /// Packed type of an assignment target (None: a memory or a
    /// concatenation, whose shape is not one packed type).
    fn target_type(&mut self, e: &Expr) -> Option<TypeInfo> {
        if matches!(e, Expr::Index(..))
            && let Some((f, idx)) = self.arr_peel(e)
        {
            if idx.len() < self.arr_dims(&f).len() {
                return None;
            }
            return Some(self.word_type(&f));
        }
        let n0 = self.cx.diags.len();
        let tp = self.typed_part(e).map(|x| x.2);
        self.cx.diags.truncate(n0);
        if tp.is_some() {
            return tp;
        }
        match e {
            Expr::Id(n, _) => {
                let f = self.resolve(n)?;
                if self.vars[&f].array.is_some() {
                    return None;
                }
                Some(self.var_type(&f))
            }
            Expr::Concat(..) => None,
            _ => Some(TypeInfo {
                width: self.self_width(e),
                ..TypeInfo::default()
            }),
        }
    }

    /// Packed type of variable `full`.
    fn var_type(&self, full: &str) -> TypeInfo {
        if let Some(t) = self.vtypes.get(full) {
            return t.clone();
        }
        let v = &self.vars[full];
        TypeInfo {
            width: v.width,
            signed: v.signed,
            vrange: v.range,
            ..TypeInfo::default()
        }
    }

    /// Type of one word of memory `full`.
    fn word_type(&self, full: &str) -> TypeInfo {
        self.var_type(full)
    }

    /// `rhs` with an assignment pattern expanded against the target `lhs`.
    fn with_target(&mut self, lhs: &Expr, rhs: &Expr) -> Option<Expr> {
        let Expr::Pattern(p, pl) = rhs else {
            return None;
        };
        let ti = self.target_type(lhs)?;
        self.expand_pattern(p, pl, &ti)
    }

    /// A whole-memory or sub-array assignment `mem = '{...}`, `mem =
    /// other_mem`, `m[i] = '{...}`: one (element, value) pair per element of
    /// the outermost remaining dimension, left bound first (a sub-array
    /// element is split again when its pair is assigned). None when `lhs` is
    /// not an array.
    fn memory_words(&mut self, lhs: &Expr, rhs: &Expr) -> Option<Vec<(Expr, Expr)>> {
        let (full, idx) = self.arr_peel(lhs)?;
        let dims = self.arr_dims(&full);
        let rest = dims[idx.len()..].to_vec();
        let &(a, b) = rest.first()?;
        let l = *lhs.loc();
        let word = |i: i64| Expr::Index(Box::new(lhs.clone()), Box::new(num(i, &l)), l);
        let sub = rest.len() > 1;
        if let Expr::Pattern(p, pl) = rhs {
            let (ty, p) = if sub {
                (TypeInfo::default(), self.nest_default(p, pl))
            } else {
                (self.word_type(&full), (**p).clone())
            };
            let slots: Vec<Slot> = bound_order(a, b)
                .map(|i| Slot {
                    idx: Some(i),
                    name: None,
                    ty: ty.clone(),
                })
                .collect();
            let vals = self.pattern_values(&p, pl, &slots).unwrap_or_default();
            return Some(
                slots
                    .iter()
                    .zip(vals)
                    .map(|(s, v)| (word(s.idx.unwrap_or(a)), v))
                    .collect(),
            );
        }
        let Some(rs) = self.arr_shape(rhs) else {
            if idx.is_empty() {
                return None;
            }
            self.err(
                "HDL-E05",
                rhs.loc(),
                format!(
                    "a partly indexed memory '{}' is a sub-array {}: assign it an array of that shape or an assignment pattern",
                    lhs.root().unwrap_or(""),
                    shape_text(&rest),
                ),
            );
            return Some(Vec::new());
        };
        let rl = *rhs.loc();
        if !same_shape(&rest, &rs) {
            let (n, m) = (lhs.root().unwrap_or(""), rhs.root().unwrap_or(""));
            self.err(
                "HDL-E05",
                &rl,
                format!("memories '{n}' and '{m}' have different sizes"),
            );
            return Some(Vec::new());
        }
        let (c, d) = rs[0];
        Some(
            bound_order(a, b)
                .zip(bound_order(c, d))
                .map(|(i, j)| {
                    let src = Expr::Index(Box::new(rhs.clone()), Box::new(num(j, &rl)), rl);
                    (word(i), src)
                })
                .collect(),
        )
    }

    /// Unpacked dimensions of array variable `full` (declared bounds,
    /// outermost first); empty for a word or a plain variable.
    fn arr_dims(&self, full: &str) -> Vec<(i64, i64)> {
        let mut out = Vec::new();
        let mut cur = full.to_string();
        while let Some((a, b)) = self.vars.get(&cur).and_then(|v| v.array) {
            out.push((a, b));
            cur = format!("{cur}[{}]", a.min(b));
        }
        out
    }

    /// `e` as an access to an array variable `m`, `m[i]`, `m[i][j]`: the
    /// variable and the indices (at most one per dimension).
    fn arr_peel<'e>(&self, e: &'e Expr) -> Option<(String, Vec<&'e Expr>)> {
        let (n, _, idx) = index_chain(e)?;
        let full = self.resolve(n)?;
        self.vars[&full].array?;
        (idx.len() <= self.arr_dims(&full).len()).then_some((full, idx))
    }

    /// `e` as an element access `P[i][j]` of a constant parameter array (an
    /// index for every dimension): the array's name and the indices.
    fn carray_peel<'e>(&self, e: &'e Expr) -> Option<(&'e str, Vec<&'e Expr>)> {
        let (n, _, idx) = index_chain(e)?;
        let a = self.resolve_carray(n)?;
        (idx.len() == a.dims.len() && !idx.is_empty()).then_some((n, idx))
    }

    /// `e` is a partly indexed parameter array `P[i]` (a sub-array).
    fn carray_partial(&self, e: &Expr) -> bool {
        index_chain(e).is_some_and(|(n, _, idx)| {
            self.resolve_carray(n)
                .is_some_and(|a| !idx.is_empty() && idx.len() < a.dims.len())
        })
    }

    /// Remaining unpacked dimensions of an array-valued expression: a
    /// memory or a parameter array, whole or partly indexed (`m`, `m[i]`).
    /// None for anything that is not an array.
    fn arr_shape(&self, e: &Expr) -> Option<Vec<(i64, i64)>> {
        let (n, _, idx) = index_chain(e)?;
        let dims = match self.resolve(n) {
            Some(full) => {
                self.vars[&full].array?;
                self.arr_dims(&full)
            }
            None => self.resolve_carray(n)?.dims.clone(),
        };
        (idx.len() < dims.len()).then(|| dims[idx.len()..].to_vec())
    }

    /// Words of array variable `full`, row-major from the left bound of
    /// every dimension.
    fn arr_leaves(&self, full: &str) -> Vec<String> {
        let Some((a, b)) = self.vars.get(full).and_then(|v| v.array) else {
            return vec![full.to_string()];
        };
        bound_order(a, b)
            .flat_map(|i| self.arr_leaves(&format!("{full}[{i}]")))
            .collect()
    }

    /// Every element variable below array `full` (sub-arrays and words).
    fn arr_names(&self, full: &str, out: &mut Vec<String>) {
        let Some((a, b)) = self.vars.get(full).and_then(|v| v.array) else {
            return;
        };
        for i in a.min(b)..=a.max(b) {
            let w = format!("{full}[{i}]");
            out.push(w.clone());
            self.arr_names(&w, out);
        }
    }

    /// Create the element variables of array `full` over `dims`: a
    /// sub-array is itself an array variable, a word a copy of `proto`.
    fn make_words(&mut self, full: &str, dims: &[(i64, i64)], proto: &Var) {
        let Some((&(a, b), rest)) = dims.split_first() else {
            return;
        };
        for w in a.min(b)..=a.max(b) {
            let name = format!("{full}[{w}]");
            let mut v = proto.clone();
            if let Some(&d) = rest.first() {
                self.make_words(&name, rest, proto);
                v.array = Some(d);
            }
            self.vars.insert(name, v);
        }
    }

    /// The index values of an array access, left to right: constants, or
    /// the bits of a variable index.
    fn index_values(&mut self, idx: &[&Expr], env: &mut Option<(&mut Env, Mode)>) -> Vec<IdxVal> {
        let mut out = Vec::with_capacity(idx.len());
        for i in idx {
            match self.const_eval(i) {
                Some(k) => out.push(IdxVal::Const(k)),
                None => {
                    let iw = self.self_width(i).max(1);
                    out.push(IdxVal::Bits(self.ex(i, iw, env)));
                }
            }
        }
        out
    }

    /// Read word `full[i][j]...` (an index per remaining dimension): a
    /// constant index picks the element, a variable one builds a
    /// compare-and-mux chain over that dimension only. An index out of
    /// range reads 0.
    fn arr_read(
        &mut self,
        full: &str,
        iv: &[IdxVal],
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
    ) -> Vec<B> {
        let width = self.vars[full].width;
        let Some((first, rest)) = iv.split_first() else {
            return self.read_var(full, env);
        };
        let (lo, hi) = self.vars[full].array.unwrap_or((0, 0));
        match first {
            IdxVal::Const(k) => {
                let word = format!("{full}[{k}]");
                if !self.vars.contains_key(&word) {
                    return vec![B::C0; width];
                }
                self.arr_read(&word, rest, env, l)
            }
            IdxVal::Bits(ib) => {
                let iw = ib.len();
                let mut out = vec![B::C0; width];
                for k in lo.min(hi)..=lo.max(hi) {
                    let kv: Vec<B> = (0..iw)
                        .map(|i| if (k >> i) & 1 == 1 { B::C1 } else { B::C0 })
                        .collect();
                    let hit = self.eq(ib, &kv, l);
                    let word = format!("{full}[{k}]");
                    let wv = self.arr_read(&word, rest, env, l);
                    out = (0..width)
                        .map(|i| self.mux(hit, out[i], wv[i], l))
                        .collect();
                }
                out
            }
        }
    }

    /// Read a word access `m[i][j]...` (an index per dimension): the word
    /// it names when every index is constant (empty: out of range), else
    /// the first word of the array (for its declared range), and the bits.
    fn arr_word_read(
        &mut self,
        full: &str,
        idx: &[&Expr],
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
    ) -> (String, Vec<B>) {
        let iv = self.index_values(idx, env);
        if iv.iter().all(|v| matches!(v, IdxVal::Const(_))) {
            let mut w = full.to_string();
            for v in &iv {
                if let IdxVal::Const(k) = v {
                    w.push_str(&format!("[{k}]"));
                }
            }
            if self.vars.contains_key(&w) {
                let v = self.read_var(&w, env);
                return (w, v);
            }
            return (String::new(), vec![B::C0; self.vars[full].width]);
        }
        let v = self.arr_read(full, &iv, env, l);
        let mut first = full.to_string();
        for (a, _) in self.arr_dims(full) {
            first.push_str(&format!("[{a}]"));
        }
        (first, v)
    }

    /// HDL-E05 for a sub-array (a partly indexed memory or parameter array)
    /// where a value is expected.
    fn sub_array_value(&mut self, e: &Expr, l: &Loc) {
        let n = e.root().unwrap_or("");
        let shape = self.arr_shape(e).unwrap_or_default();
        self.err(
            "HDL-E05",
            l,
            format!(
                "a partly indexed '{n}' is a sub-array {}: it is valid only where an array is expected (index every dimension to read a word)",
                shape_text(&shape)
            ),
        );
    }

    /// HDL-E05 for a sub-array written where only a word or a vector can be.
    fn sub_array_target(&mut self, e: &Expr, l: &Loc) {
        let n = e.root().unwrap_or("");
        let shape = self.arr_shape(e).unwrap_or_default();
        self.err(
            "HDL-E05",
            l,
            format!(
                "a partly indexed '{n}' is a sub-array {}: assign it whole (an array or an assignment pattern) or index every dimension",
                shape_text(&shape)
            ),
        );
    }

    /// The words an access `full[i][j]...` (an index per dimension) may
    /// write, each under the conjunction of `index == k` of its variable
    /// indices (one guard per dimension). None, after HDL-W06, when a
    /// constant index is out of range.
    fn arr_word_alts(
        &mut self,
        full: &str,
        idx: &[&Expr],
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
    ) -> Option<Vec<(String, Option<B>)>> {
        let iv = self.index_values(idx, env);
        let dims = self.arr_dims(full);
        let mut name = full.to_string();
        for (&(a, b), v) in dims.iter().zip(&iv) {
            match v {
                IdxVal::Const(k) => {
                    name.push_str(&format!("[{k}]"));
                    if *k < a.min(b) as i128 || *k > a.max(b) as i128 {
                        self.warn(
                            "HDL-W06",
                            l,
                            format!("write to '{name}' is out of range"),
                            vec![name.clone()],
                        );
                        return None;
                    }
                }
                IdxVal::Bits(_) => name.push_str("[*]"),
            }
        }
        // the compare of each variable index with every index of its dimension
        let mut hits: Vec<Vec<B>> = Vec::with_capacity(dims.len());
        for (&(a, b), v) in dims.iter().zip(&iv) {
            let mut h = Vec::new();
            if let IdxVal::Bits(ib) = v {
                let iw = ib.len();
                for k in a.min(b)..=a.max(b) {
                    let kv: Vec<B> = (0..iw)
                        .map(|j| if (k >> j) & 1 == 1 { B::C1 } else { B::C0 })
                        .collect();
                    h.push(self.eq(ib, &kv, l));
                }
            }
            hits.push(h);
        }
        let mut out = Vec::new();
        let mut stack: Vec<(String, usize, Option<B>)> = vec![(full.to_string(), 0, None)];
        // depth-first, lowest index first
        while let Some((name, level, cond)) = stack.pop() {
            if level == dims.len() {
                out.push((name, cond));
                continue;
            }
            match &iv[level] {
                IdxVal::Const(k) => stack.push((format!("{name}[{k}]"), level + 1, cond)),
                IdxVal::Bits(_) => {
                    let (a, b) = dims[level];
                    let mut next = Vec::new();
                    for (j, k) in (a.min(b)..=a.max(b)).enumerate() {
                        let h = hits[level][j];
                        let c = match cond {
                            None => h,
                            Some(c) => self.and(c, h, l),
                        };
                        next.push((format!("{name}[{k}]"), level + 1, Some(c)));
                    }
                    stack.extend(next.into_iter().rev());
                }
            }
        }
        Some(out)
    }

    /// Targets of a word write `full[i][j]...` (an index per dimension).
    fn arr_targets(
        &mut self,
        full: &str,
        idx: &[&Expr],
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
    ) -> Option<Targets> {
        let width = self.vars[full].width;
        let Some(words) = self.arr_word_alts(full, idx, env, l) else {
            return Some(vec![vec![]; width]);
        };
        let mut alts = vec![Vec::new(); width];
        for (w, c) in words {
            for (p, alt) in alts.iter_mut().enumerate() {
                alt.push((w.clone(), p, c));
            }
        }
        Some(alts)
    }

    /// A select `w[b]`, `w[h:l]`, `w[b +: n]` of a memory word `w` whose
    /// address is not constant: the select on every word the address may
    /// name, each under its address guard. None when `e` is not such a
    /// select.
    fn word_select_targets(
        &mut self,
        e: &Expr,
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
    ) -> Option<Option<Targets>> {
        let b = match e {
            Expr::Index(b, _, _) | Expr::Range(b, _, _, _) | Expr::Part(b, _, _, _, _) => b,
            _ => return None,
        };
        let (full, idx) = self.arr_peel(b)?;
        let dims = self.arr_dims(&full);
        if idx.len() != dims.len() || idx.iter().all(|i| self.const_eval(i).is_some()) {
            return None;
        }
        let (n, nl_, _) = index_chain(b)?;
        let words = self.arr_word_alts(&full, &idx, env, l);
        // the same select on the first word of the array
        let mut first = Expr::Id(n.to_string(), nl_);
        let mut fname = full.clone();
        for &(a, _) in &dims {
            first = Expr::Index(Box::new(first), Box::new(num(a, &nl_)), nl_);
            fname.push_str(&format!("[{a}]"));
        }
        let rep = match e {
            Expr::Index(_, i, el) => Expr::Index(Box::new(first), i.clone(), *el),
            Expr::Range(_, h, lo, el) => Expr::Range(Box::new(first), h.clone(), lo.clone(), *el),
            Expr::Part(_, x, w, up, el) => {
                Expr::Part(Box::new(first), x.clone(), w.clone(), *up, *el)
            }
            _ => return None,
        };
        let Some(tg) = self.targets(&rep, env) else {
            return Some(None);
        };
        let Some(words) = words else {
            return Some(Some(vec![vec![]; tg.len()]));
        };
        let mut out: Targets = Vec::with_capacity(tg.len());
        for alts in tg {
            let mut v = Vec::new();
            for (var, pos, c2) in alts {
                if var != fname {
                    continue;
                }
                for (w, c1) in &words {
                    let c = match (*c1, c2) {
                        (Some(x), Some(y)) => Some(self.and(x, y, l)),
                        (x, y) => x.or(y),
                    };
                    v.push((w.clone(), pos, c));
                }
            }
            out.push(v);
        }
        Some(Some(out))
    }

    fn resolve_carray(&self, n: &str) -> Option<&CArray> {
        if self.resolve(n).is_some() {
            return None;
        }
        self.scopes
            .iter()
            .rev()
            .find_map(|s| self.carrays.get(&format!("{s}{n}")))
    }

    /// Element `T[i][j]...` of a constant parameter array (an index per
    /// dimension): bits (LSB-first), a mux over the elements of each
    /// dimension whose index is not constant.
    fn carray_read(
        &mut self,
        a: &CArray,
        idx: &[&Expr],
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
    ) -> Vec<B> {
        let iv = self.index_values(idx, env);
        self.carray_rec(a, &iv, 0, 0, l)
    }

    fn carray_rec(
        &mut self,
        a: &CArray,
        iv: &[IdxVal],
        level: usize,
        base: usize,
        l: &Loc,
    ) -> Vec<B> {
        let bits = |v: i128| -> Vec<B> {
            (0..a.width.max(1))
                .map(|k| {
                    if k < 127 && (v >> k) & 1 == 1 {
                        B::C1
                    } else {
                        B::C0
                    }
                })
                .collect()
        };
        let Some(&(x, y)) = a.dims.get(level) else {
            return bits(a.vals.get(base).copied().unwrap_or(0));
        };
        let lo = x.min(y);
        let n = (x - y).unsigned_abs() as usize + 1;
        let inner = dims_count(&a.dims[level + 1..]) as usize;
        match iv.get(level) {
            Some(IdxVal::Const(k)) => {
                let k = *k;
                if k < lo as i128 || k >= lo as i128 + n as i128 {
                    return bits(0);
                }
                let off = base + (k - lo as i128) as usize * inner;
                self.carray_rec(a, iv, level + 1, off, l)
            }
            Some(IdxVal::Bits(ib)) => {
                let iw = ib.len();
                let mut out = vec![B::C0; a.width.max(1)];
                for k in 0..n {
                    let idx = lo + k as i64;
                    if idx < 0 || (iw < 63 && idx >= 1i64 << iw) {
                        continue;
                    }
                    let kv: Vec<B> = (0..iw)
                        .map(|j| if (idx >> j) & 1 == 1 { B::C1 } else { B::C0 })
                        .collect();
                    let hit = self.eq(ib, &kv, l);
                    let wv = self.carray_rec(a, iv, level + 1, base + k * inner, l);
                    out = (0..out.len())
                        .map(|b| self.mux(hit, out[b], wv[b], l))
                        .collect();
                }
                out
            }
            None => bits(0),
        }
    }

    /// Width of a function result, and its struct or packed-array type.
    fn func_width(&mut self, func: &Function) -> Shape {
        if let Some(t) = &func.ty {
            let pfx = self.scoped("");
            let ti = self.resolve_type(t, &func.loc, &pfx);
            let r = (ti.width > 1).then(|| (ti.width as i64 - 1, 0));
            let agg = (!ti.fields.is_empty() || ti.elem.is_some()).then(|| ti.clone());
            return (r, ti.width.max(1), ti.signed, agg);
        }
        let r = self.eval_range(&func.range, &func.loc);
        let w = r
            .map(|(x, y)| (x - y).unsigned_abs() as usize + 1)
            .unwrap_or(1);
        (r, w, false, None)
    }

    /// Range, width and signedness of a function argument or local, and its
    /// struct or packed-array type.
    fn decl_shape(&mut self, d: &VarDecl) -> Shape {
        if let Some(t) = &d.ty {
            let pfx = self.scoped("");
            let ti = self.resolve_type(t, &d.loc, &pfx);
            let r = (ti.width > 1).then(|| (ti.width as i64 - 1, 0));
            let agg = (!ti.fields.is_empty() || ti.elem.is_some()).then(|| ti.clone());
            return (r, ti.width.max(1), d.signed || ti.signed, agg);
        }
        let r = self.eval_range(&d.range, &d.loc);
        let w = r
            .map(|(x, y)| (x - y).unsigned_abs() as usize + 1)
            .unwrap_or(1);
        (r, w, d.signed, None)
    }

    /// Text of an elaboration task `$error("fmt %0d", x)` (§20.11).
    fn elab_message(&mut self, name: &str, args: &[Expr]) -> String {
        let mut args: Vec<&Expr> = args.iter().collect();
        if name == "$fatal" && args.first().is_some_and(|a| !matches!(a, Expr::Str(..))) {
            args.remove(0); // finish number
        }
        let Some(Expr::Str(fmt, _)) = args.first().copied() else {
            return format!("{name} in a generate block");
        };
        let fmt = fmt.clone();
        let mut rest = args[1..].iter();
        let mut out = String::new();
        let mut ch = fmt.chars().peekable();
        while let Some(c) = ch.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            let mut spec = String::new();
            while let Some(&d) = ch.peek() {
                ch.next();
                if d.is_ascii_digit() {
                    continue;
                }
                spec.push(d.to_ascii_lowercase());
                break;
            }
            match spec.as_str() {
                "%" => out.push('%'),
                "m" => out.push_str(self.m.name.as_str()),
                _ => {
                    let v = rest.next().map(|e| match e {
                        Expr::Str(s, _) => Some(s.clone()),
                        e => self.const_eval(e).map(|v| match spec.as_str() {
                            "h" | "x" => format!("{v:x}"),
                            "b" => format!("{v:b}"),
                            "o" => format!("{v:o}"),
                            _ => v.to_string(),
                        }),
                    });
                    out.push_str(&v.flatten().unwrap_or_else(|| "?".into()));
                }
            }
        }
        out
    }

    fn lookup_type(&self, n: &str) -> Option<TypeInfo> {
        for s in self.scopes.iter().rev() {
            if let Some(t) = self.types.get(&format!("{s}{n}")) {
                return Some(t.clone());
            }
        }
        None
    }

    /// Resolve a type; enum members become constants named `{pfx}{member}`.
    fn resolve_type(&mut self, t: &TypeSpec, l: &Loc, pfx: &str) -> TypeInfo {
        match t {
            TypeSpec::Vector { signed, dims } => self.array_type(
                dims,
                TypeInfo {
                    width: 1,
                    signed: *signed,
                    ..TypeInfo::default()
                },
                l,
            ),
            TypeSpec::Named(n, dims, nl_) => {
                let base = match self.lookup_type(n) {
                    Some(b) => b,
                    // simulation-only `string`: a byte placeholder
                    None if n == "string" => TypeInfo {
                        width: 8,
                        ..TypeInfo::default()
                    },
                    None => {
                        self.err("HDL-E01", nl_, format!("unknown type '{n}'"));
                        TypeInfo {
                            width: 1,
                            ..TypeInfo::default()
                        }
                    }
                };
                self.array_type(dims, base, l)
            }
            TypeSpec::Enum { base, members } => {
                let bt = self.resolve_type(base, l, pfx);
                let mut next: i128 = 0;
                for (m, v, ml) in members {
                    let val = match v {
                        Some(e) => match self.const_eval(e) {
                            Some(x) => x,
                            None => {
                                self.err("HDL-E05", ml, "enum value must be constant");
                                next
                            }
                        },
                        None => next,
                    };
                    self.consts.insert(format!("{pfx}{m}"), (val, bt.width));
                    next = val + 1;
                }
                TypeInfo {
                    width: bt.width,
                    signed: bt.signed,
                    ..TypeInfo::default()
                }
            }
            TypeSpec::Struct(fields) => {
                let tis: Vec<(String, TypeInfo)> = fields
                    .iter()
                    .map(|(n, ft)| (n.clone(), self.resolve_type(ft, l, pfx)))
                    .collect();
                let width: usize = tis.iter().map(|f| f.1.width).sum();
                // the first field is the most significant
                let mut off = width;
                let mut out = Vec::new();
                for (n, ti) in tis {
                    off -= ti.width;
                    out.push((n, off, ti));
                }
                TypeInfo {
                    width,
                    signed: false,
                    fields: out,
                    elem: None,
                    vrange: None,
                }
            }
        }
    }

    /// `elem` repeated over packed dimensions `dims` (outermost first).
    fn array_type(&mut self, dims: &[(Expr, Expr)], elem: TypeInfo, l: &Loc) -> TypeInfo {
        let Some((d0, rest)) = dims.split_first() else {
            return elem;
        };
        let inner = self.array_type(rest, elem, l);
        let (msb, lsb) = self.eval_range(&Some(d0.clone()), l).unwrap_or((0, 0));
        let n = (msb - lsb).unsigned_abs() as usize + 1;
        let plain = inner.fields.is_empty() && inner.elem.is_none() && inner.width == 1;
        TypeInfo {
            width: n * inner.width,
            signed: inner.signed && plain,
            fields: Vec::new(),
            // a plain vector `[msb:lsb]` needs no element table
            elem: (!plain).then(|| (msb, lsb, Box::new(inner))),
            vrange: plain.then_some((msb, lsb)),
        }
    }

    /// Root variable, LSB offset (an expression) and type of a typed
    /// sub-object `r.f`, `m[i]`, `r.f[i].g` ...
    fn typed_part(&mut self, e: &Expr) -> Option<(Expr, Expr, TypeInfo)> {
        match e {
            Expr::Id(n, l) => {
                let f = self.resolve(n)?;
                let ti = self.vtypes.get(&f)?.clone();
                Some((Expr::Id(n.clone(), *l), num(0, l), ti))
            }
            Expr::Member(b, f, l) => {
                let (r, off, ti) = self.typed_part(b)?;
                let Some((_, fo, ft)) = ti.fields.iter().find(|x| &x.0 == f) else {
                    self.err("HDL-E01", l, format!("no member '{f}' in this struct"));
                    return None;
                };
                let off = add_e(off, num(*fo as i64, l), l);
                Some((r, off, ft.clone()))
            }
            Expr::Index(b, i, l) => {
                let (r, off, ti) = self.typed_part(b)?;
                let (msb, lsb, et) = ti.elem.clone()?;
                // position of element i inside the dimension, from its LSB side
                let pos = if msb >= lsb {
                    sub_e((**i).clone(), num(lsb, l), l)
                } else {
                    sub_e(num(lsb, l), (**i).clone(), l)
                };
                let step = Expr::Binary("*", Box::new(pos), Box::new(num(et.width as i64, l)), *l);
                Some((r, add_e(off, step, l), *et))
            }
            _ => None,
        }
    }

    /// Rewrite a struct member or packed-array element as a part select of
    /// its (flattened) root variable; None when `e` is not such an access.
    fn sv_rewrite(&mut self, e: &Expr) -> Option<Expr> {
        if let Some(r) = self.iface_flat(e) {
            return Some(self.sv_rewrite(&r).unwrap_or(r));
        }
        match e {
            Expr::Member(_, _, l) => {
                let Some((r, off, ti)) = self.typed_part(e) else {
                    if self.typed_part_root(e) {
                        return Some(num(0, l));
                    }
                    self.err(
                        "HDL-E02",
                        l,
                        "hierarchical reference or member of a non-struct is not supported",
                    );
                    return Some(num(0, l));
                };
                Some(self.part_of(r, off, ti.width, l))
            }
            Expr::Index(b, i, l) => {
                let (r, off, bt) = self.typed_part(b)?;
                if bt.elem.is_some() {
                    let (r, off, ti) = self.typed_part(e)?;
                    return Some(self.part_of(r, off, ti.width, l));
                }
                // a bit of a member / element
                if matches!(**b, Expr::Id(..)) {
                    return None;
                }
                let pos = self.pos_in(&bt, i, l);
                Some(self.part_of(r, add_e(off, pos, l), 1, l))
            }
            Expr::Range(b, hi, lo, l) if !matches!(**b, Expr::Id(..)) => {
                let (r, off, bt) = self.typed_part(b)?;
                let (ph, pl) = (self.pos_in(&bt, hi, l), self.pos_in(&bt, lo, l));
                let (ph, pl) = (self.const_eval(&ph)?, self.const_eval(&pl)?);
                let w = (ph - pl).unsigned_abs() as usize + 1;
                let low = num(ph.min(pl) as i64, l);
                Some(self.part_of(r, add_e(off, low, l), w, l))
            }
            _ => None,
        }
    }

    /// Bit position of index `i` inside a typed sub-object, from its LSB.
    fn pos_in(&self, t: &TypeInfo, i: &Expr, l: &Loc) -> Expr {
        match t.vrange {
            Some((msb, lsb)) if msb < lsb => sub_e(num(lsb, l), i.clone(), l),
            Some((_, lsb)) => sub_e(i.clone(), num(lsb, l), l),
            None => i.clone(),
        }
    }

    /// The member access failed for a known struct variable (error already given).
    fn typed_part_root(&self, e: &Expr) -> bool {
        e.root()
            .and_then(|n| self.resolve(n))
            .is_some_and(|f| self.vtypes.contains_key(&f))
            && !self.cx.diags.is_empty()
    }

    fn part_of(&mut self, r: Expr, off: Expr, w: usize, l: &Loc) -> Expr {
        match self.const_eval(&off) {
            Some(o) => Expr::Range(
                Box::new(r),
                Box::new(num(o as i64 + w as i64 - 1, l)),
                Box::new(num(o as i64, l)),
                *l,
            ),
            None => Expr::Part(
                Box::new(r),
                Box::new(off),
                Box::new(num(w as i64, l)),
                true,
                *l,
            ),
        }
    }

    fn err(&mut self, rule: &'static str, loc: &Loc, msg: impl Into<String>) {
        self.cx.diags.push(Diag::error(rule, *loc, msg));
    }
    fn warn(&mut self, rule: &'static str, loc: &Loc, msg: impl Into<String>, objs: Vec<String>) {
        self.cx
            .diags
            .push(Diag::warning(rule, *loc, msg).with_objects(objs));
    }

    // ------------------------------------------------------------ module body
    fn run(&mut self) -> Vec<PortInfo> {
        let m = self.m;
        for (sig, k, v) in &m.attrs {
            self.cx.attrs.push((
                self.out.name.clone().to_string(),
                sig.clone(),
                k.clone(),
                v.clone(),
            ));
        }
        // declarations first (in all generate scopes they are handled during items)
        self.items(&m.items, true);
        self.items(&m.items, false);
        // ports
        let mut ports = Vec::new();
        let mut order = Vec::new();
        for pn in &m.port_order {
            match self.iface_ports.get(pn) {
                Some(v) => order.extend(v.iter().cloned()),
                None => order.push(pn.clone()),
            }
        }
        // an array port is one netlist port per word
        let mut nl_order = Vec::with_capacity(order.len());
        for pn in &order {
            match self.vars.get(pn) {
                Some(v) if v.dir.is_some() => {
                    let words = if v.array.is_some() {
                        self.arr_leaves(pn)
                    } else {
                        vec![pn.clone()]
                    };
                    let v = v.clone();
                    for w in words {
                        let r = v.range.map(|(a, b)| nl::Range { msb: a, lsb: b });
                        self.out.ports.push(nl::PortDecl {
                            name: w.clone().into(),
                            dir: v.dir,
                            range: r,
                            loc: v.loc,
                        });
                        nl_order.push(w);
                    }
                    ports.push(PortInfo {
                        name: pn.clone(),
                        dir: v.dir.unwrap(),
                        width: v.width,
                        dims: self.arr_dims(pn),
                    });
                }
                _ => {
                    let l = m.loc;
                    self.err(
                        "HDL-E01",
                        &l,
                        format!(
                            "port '{pn}' of module '{}' has no direction declaration",
                            m.name
                        ),
                    );
                    nl_order.push(pn.clone());
                }
            }
        }
        self.out.port_order = nl_order;
        // net declarations for every non-port variable that was used
        let mut names: Vec<&String> = self.vars.keys().collect();
        names.sort();
        let mut decls = Vec::new();
        for n in names {
            let v = &self.vars[n];
            if v.dir.is_some() || v.temp || v.array.is_some() || v.bits.is_none() {
                continue;
            }
            decls.push(nl::NetDecl {
                name: n.clone().into(),
                dir: None,
                range: v.range.map(|(a, b)| nl::Range { msb: a, lsb: b }),
                loc: v.loc,
            });
        }
        self.out.nets.extend(decls);
        let module = std::mem::replace(
            &mut self.out,
            nl::Module {
                name: (String::new()).into(),
                loc: Loc::none(),
                port_order: vec![],
                ports: vec![],
                nets: vec![],
                assigns: vec![],
                instances: vec![],
            },
        );
        self.cx.out.push(module);
        ports
    }

    fn scoped(&self, n: &str) -> String {
        format!("{}{}", self.scopes.last().unwrap(), n)
    }

    /// Resolve a name through the generate scopes (innermost first).
    fn resolve(&self, n: &str) -> Option<String> {
        for s in self.scopes.iter().rev() {
            let full = format!("{s}{n}");
            if self.vars.contains_key(&full) {
                return Some(full);
            }
        }
        None
    }
    fn resolve_const(&self, n: &str) -> Option<(i128, usize)> {
        for s in self.scopes.iter().rev() {
            if let Some(v) = self.consts.get(&format!("{s}{n}")) {
                return Some(*v);
            }
        }
        None
    }

    fn items(&mut self, items: &'a [Item], decl_pass: bool) {
        for it in items {
            match it {
                Item::Inst(i) if self.cx.ifaces.contains_key(&i.type_name) => {
                    let ifc = self.cx.ifaces[&i.type_name];
                    self.iface_instance(i, ifc, decl_pass);
                }
                Item::Var(v) if decl_pass => self.declare(v),
                Item::Param(p) if decl_pass && !p.array.is_empty() => {
                    if p.local || self.scopes.len() > 1 {
                        let k = self.scoped(&p.name);
                        self.param_array(p, k);
                    }
                }
                Item::Param(p) if decl_pass => {
                    // body localparams that depend on others: evaluate in order (module params were pre-evaluated)
                    if p.local || self.scopes.len() > 1 {
                        let v = self.param_value(p).unwrap_or(0);
                        let k = self.scoped(&p.name);
                        self.consts.insert(k, (v, 32));
                    }
                }
                Item::Function(f) if decl_pass => {
                    self.funcs.insert(f.name.clone(), f);
                }
                Item::Typedef(n, t, l) if decl_pass => {
                    let pfx = self.scoped("");
                    let ti = self.resolve_type(t, l, &pfx);
                    let k = self.scoped(n);
                    self.types.insert(k, ti);
                }
                Item::Var(v) if !decl_pass => {
                    if let Some(init) = &v.init
                        && v.kind == VarKind::Wire
                    {
                        let l = v.loc;
                        let lhs = Expr::Id(v.name.clone(), l);
                        self.cont_assign(&lhs, init, &l);
                    }
                }
                Item::Assign(l, r, loc) if !decl_pass => self.cont_assign(l, r, loc),
                Item::Always(a) if !decl_pass => self.always(a),
                Item::Inst(i) if !decl_pass => self.instance(i),
                Item::GenFor {
                    var,
                    init,
                    cond,
                    step,
                    label,
                    items,
                    loc,
                } if !decl_pass => {
                    let Some(mut i) = self.const_eval(init) else {
                        self.err("HDL-E05", loc, "generate loop bounds must be constant");
                        continue;
                    };
                    let label = label.clone().unwrap_or_else(|| {
                        self.genblk += 1;
                        format!("genblk{}", self.genblk)
                    });
                    let gv = self.scoped(var);
                    let mut n = 0;
                    loop {
                        self.consts.insert(gv.clone(), (i, 32));
                        if self.const_eval(cond).unwrap_or(0) == 0 {
                            break;
                        }
                        n += 1;
                        if n > MAX_LOOP {
                            self.err("HDL-E05", loc, "generate loop does not terminate");
                            break;
                        }
                        let pfx = format!("{}{label}[{i}].", self.scopes.last().unwrap());
                        self.scopes.push(pfx.clone());
                        self.consts.insert(format!("{pfx}{var}"), (i, 32));
                        self.items(items, true);
                        self.items(items, false);
                        self.scopes.pop();
                        self.consts.insert(gv.clone(), (i, 32));
                        i = match self.const_eval(step) {
                            Some(v) => v,
                            None => break,
                        };
                    }
                    self.consts.remove(&gv);
                }
                Item::GenIf {
                    cond,
                    then_items,
                    else_items,
                    label,
                    loc,
                } if !decl_pass => {
                    let Some(c) = self.const_eval(cond) else {
                        self.err("HDL-E05", loc, "generate if condition must be constant");
                        continue;
                    };
                    if c != 0 {
                        self.gen_scope(label.clone(), then_items);
                    } else {
                        self.items(else_items, true);
                        self.items(else_items, false);
                    }
                }
                Item::GenBlock { label, items } if !decl_pass => {
                    self.gen_scope(label.clone(), items)
                }
                Item::GenCase { sel, items, loc } if !decl_pass => {
                    let Some(v) = self.const_eval(sel) else {
                        self.err("HDL-E05", loc, "generate case expression must be constant");
                        continue;
                    };
                    // the first item with a matching label, else the default
                    let mut pick = None;
                    'find: for it in items {
                        for lab in &it.labels {
                            match self.const_eval(lab) {
                                Some(x) if x == v => {
                                    pick = Some(it);
                                    break 'find;
                                }
                                Some(_) => {}
                                None => {
                                    self.err(
                                        "HDL-E05",
                                        lab.loc(),
                                        "generate case item must be constant",
                                    );
                                }
                            }
                        }
                    }
                    let pick = pick.or_else(|| items.iter().find(|i| i.labels.is_empty()));
                    if let Some(it) = pick {
                        self.gen_scope(it.label.clone(), &it.items);
                    }
                }
                Item::ElabTask { name, args, loc } if !decl_pass => {
                    let msg = self.elab_message(name, args);
                    match name.as_str() {
                        "$fatal" | "$error" => self.err("HDL-E05", loc, format!("{name}: {msg}")),
                        "$warning" => self.warn("HDL-W09", loc, msg, vec![]),
                        _ => self.cx.diags.push(Diag::info("HDL-I02", *loc, msg)),
                    }
                }
                _ => {}
            }
        }
    }

    fn gen_scope(&mut self, label: Option<String>, items: &'a [Item]) {
        match label {
            Some(l) => {
                let pfx = format!("{}{l}.", self.scopes.last().unwrap());
                self.scopes.push(pfx);
                self.items(items, true);
                self.items(items, false);
                self.scopes.pop();
            }
            None => {
                self.items(items, true);
                self.items(items, false);
            }
        }
    }

    fn eval_range(&mut self, r: &Option<(Expr, Expr)>, loc: &Loc) -> Option<(i64, i64)> {
        match r {
            None => None,
            Some((a, b)) => match (self.const_eval(a), self.const_eval(b)) {
                (Some(a), Some(b)) => Some((a as i64, b as i64)),
                _ => {
                    self.err("HDL-E05", loc, "range bounds must be constant");
                    Some((0, 0))
                }
            },
        }
    }

    fn declare(&mut self, d: &VarDecl) {
        if d.dir.is_some()
            && let Some(TypeSpec::Named(n, dims, l)) = &d.ty
            && dims.is_empty()
            && let Some((i, _)) = n.split_once('.')
            && !self.cx.ifaces.contains_key(i)
        {
            self.err(
                "HDL-E01",
                l,
                format!("unknown interface '{i}' for port '{}'", d.name),
            );
            return;
        }
        if let Some(t) = &d.ty
            && let Some((ifc, mp)) = self.iface_of(t)
        {
            if d.dir.is_some() {
                self.iface_port(d, ifc, mp);
            } else {
                self.err(
                    "HDL-E02",
                    &d.loc,
                    format!(
                        "declare interface '{}' with an instance: `{} {}();`",
                        ifc.name, ifc.name, d.name
                    ),
                );
            }
            return;
        }
        let mut range = self.eval_range(&d.range, &d.loc);
        let mut signed = d.signed;
        let full = self.scoped(&d.name);
        if let Some(t) = &d.ty {
            // SV type: the variable is its flattened vector [W-1:0]
            let pfx = self.scoped("");
            let ti = self.resolve_type(t, &d.loc, &pfx);
            signed |= ti.signed;
            range = match (&ti.elem, ti.fields.is_empty(), t) {
                (None, true, TypeSpec::Vector { dims, .. }) if dims.len() == 1 => {
                    self.eval_range(&Some(dims[0].clone()), &d.loc)
                }
                _ if ti.width > 1 => Some((ti.width as i64 - 1, 0)),
                _ => None,
            };
            if ti.elem.is_some() || !ti.fields.is_empty() {
                self.vtypes.insert(full.clone(), ti);
            }
        }
        let width = range
            .map(|(a, b)| (a - b).unsigned_abs() as usize + 1)
            .unwrap_or(1);
        if let Some(prev) = self.vars.get_mut(&full) {
            // `output q; reg q;` style: merge
            if prev.dir.is_none() {
                prev.dir = d.dir;
            }
            if d.range.is_some() || d.ty.is_some() {
                prev.range = range;
                prev.width = width;
                prev.signed |= signed;
            }
            return;
        }
        let mut dims = Vec::with_capacity(d.array.len());
        for r in &d.array {
            dims.push(self.eval_range(&Some(r.clone()), &d.loc).unwrap_or((0, 0)));
        }
        let array = dims.first().copied();
        if !dims.is_empty() {
            // the word cap applies to the product of all dimensions
            if dims_count(&dims) > 1 << 20 {
                self.err(
                    "HDL-E05",
                    &d.loc,
                    format!("memory '{}' is too large", d.name),
                );
                return;
            }
            // the words of an array port are its netlist ports
            let proto = Var {
                range,
                width,
                dir: d.dir,
                signed,
                array: None,
                bits: None,
                loc: d.loc,
                temp: false,
            };
            self.make_words(&full, &dims, &proto);
        }
        self.vars.insert(
            full,
            Var {
                range,
                width,
                dir: d.dir,
                signed,
                array,
                bits: None,
                loc: d.loc,
                temp: false,
            },
        );
    }

    // ------------------------------------------------------------ nets and gates
    fn var_bits(&mut self, full: &str) -> Vec<B> {
        let v = self.vars.get_mut(full).unwrap();
        if v.temp {
            return vec![B::C0; v.width];
        }
        if let Some(b) = &v.bits {
            return b.clone();
        }
        let mut bits = Vec::with_capacity(v.width);
        for pos in 0..v.width {
            let idx = v.pos_to_index(pos);
            let id = self.nets.len() as u32;
            self.nets.push((full.to_string(), idx));
            bits.push(B::N(id));
        }
        self.vars.get_mut(full).unwrap().bits = Some(bits.clone());
        bits
    }

    fn bit_expr(&self, b: B) -> nl::Expr {
        match b {
            B::C0 => nl::Expr::Const {
                bits: vec![false],
                loc: Loc::none(),
            },
            B::C1 => nl::Expr::Const {
                bits: vec![true],
                loc: Loc::none(),
            },
            B::N(i) => {
                let (n, idx) = &self.nets[i as usize];
                nl::Expr::Ref {
                    name: n.clone().into(),
                    sel: idx.map(nl::Sel::Bit).unwrap_or(nl::Sel::None),
                    loc: Loc::none(),
                    id: nl::NO_ID,
                }
            }
        }
    }
    fn bits_expr(&self, bits: &[B]) -> nl::Expr {
        if bits.len() == 1 {
            return self.bit_expr(bits[0]);
        }
        nl::Expr::Concat(bits.iter().rev().map(|&b| self.bit_expr(b)).collect())
    }

    fn fresh_net(&mut self) -> B {
        self.ctr += 1;
        let name = format!("{}$n{}", self.owner, self.ctr);
        self.out.nets.push(nl::NetDecl {
            name: name.clone().into(),
            dir: None,
            range: None,
            loc: Loc::none(),
        });
        let id = self.nets.len() as u32;
        self.nets.push((name, None));
        B::N(id)
    }

    fn set_owner(&mut self, base: &str) {
        let base = if base.is_empty() { "$blk" } else { base };
        let n = self.owner_used.entry(base.to_string()).or_insert(0);
        *n += 1;
        self.owner = if *n == 1 {
            base.to_string()
        } else {
            format!("{base}#{n}")
        };
        self.ctr = 0;
    }

    fn gate(&mut self, ty: &'static str, ins: &[(&'static str, B)], loc: &Loc) -> B {
        let y = self.fresh_net();
        self.ctr += 1;
        let name = format!("{}$g{}", self.owner, self.ctr);
        let mut conns: Vec<nl::Conn> = ins
            .iter()
            .map(|(p, b)| nl::Conn {
                pin: p.to_string().into(),
                expr: Some(self.bit_expr(*b)),
                loc: *loc,
            })
            .collect();
        let out_pin = if ty == "q3_icg" { "GCK" } else { "Y" };
        conns.push(nl::Conn {
            pin: out_pin.into(),
            expr: Some(self.bit_expr(y)),
            loc: *loc,
        });
        self.out.instances.push(nl::Instance {
            type_name: ty.into(),
            name: name.into(),
            array: None,
            params: vec![],
            conns,
            loc: *loc,
        });
        y
    }

    fn not(&mut self, a: B, l: &Loc) -> B {
        match a {
            B::C0 => B::C1,
            B::C1 => B::C0,
            _ => self.cached("inv", a, B::C0, B::C0, |s| s.gate("q3_inv", &[("A", a)], l)),
        }
    }
    fn cached(&mut self, op: &'static str, a: B, b: B, c: B, f: impl FnOnce(&mut Self) -> B) -> B {
        if let Some(&r) = self.cache.get(&(op, a, b, c)) {
            if self.loop_depth > 0 {
                self.rev.entry(r).or_insert((op, a, b, c));
            }
            return r;
        }
        let r = f(self);
        self.cache.insert((op, a, b, c), r);
        if self.loop_depth > 0 {
            self.rev.insert(r, (op, a, b, c));
        }
        r
    }
    fn and(&mut self, a: B, b: B, l: &Loc) -> B {
        match (a, b) {
            (B::C0, _) | (_, B::C0) => B::C0,
            (B::C1, x) | (x, B::C1) => x,
            _ if a == b => a,
            _ => {
                let (a, b) = if format!("{a:?}") <= format!("{b:?}") {
                    (a, b)
                } else {
                    (b, a)
                };
                self.cached("and", a, b, B::C0, |s| {
                    s.gate("q3_and2", &[("A", a), ("B", b)], l)
                })
            }
        }
    }
    fn or(&mut self, a: B, b: B, l: &Loc) -> B {
        match (a, b) {
            (B::C1, _) | (_, B::C1) => B::C1,
            (B::C0, x) | (x, B::C0) => x,
            _ if a == b => a,
            _ => {
                let (a, b) = if format!("{a:?}") <= format!("{b:?}") {
                    (a, b)
                } else {
                    (b, a)
                };
                self.cached("or", a, b, B::C0, |s| {
                    s.gate("q3_or2", &[("A", a), ("B", b)], l)
                })
            }
        }
    }
    fn xor(&mut self, a: B, b: B, l: &Loc) -> B {
        match (a, b) {
            (B::C0, x) | (x, B::C0) => x,
            (B::C1, x) | (x, B::C1) => self.not(x, l),
            _ if a == b => B::C0,
            _ => {
                let (a, b) = if format!("{a:?}") <= format!("{b:?}") {
                    (a, b)
                } else {
                    (b, a)
                };
                self.cached("xor", a, b, B::C0, |s| {
                    s.gate("q3_xor2", &[("A", a), ("B", b)], l)
                })
            }
        }
    }
    /// Y = s ? b : a
    fn mux(&mut self, s: B, a: B, b: B, l: &Loc) -> B {
        match s {
            B::C0 => a,
            B::C1 => b,
            _ if a == b => a,
            _ => match (a, b) {
                (B::C0, B::C1) => s,
                (B::C1, B::C0) => self.not(s, l),
                (B::C0, x) => self.and(s, x, l),
                (x, B::C1) => self.or(s, x, l),
                _ => self.cached("mux", s, a, b, |st| {
                    st.gate("q3_mux2", &[("A", a), ("B", b), ("S", s)], l)
                }),
            },
        }
    }
    fn reduce(&mut self, op: &str, v: &[B], l: &Loc) -> B {
        if v.is_empty() {
            return if op == "&" { B::C1 } else { B::C0 };
        }
        // balanced tree
        let mut cur = v.to_vec();
        while cur.len() > 1 {
            let mut nx = Vec::with_capacity(cur.len().div_ceil(2));
            for ch in cur.chunks(2) {
                nx.push(if ch.len() == 1 {
                    ch[0]
                } else {
                    match op {
                        "&" => self.and(ch[0], ch[1], l),
                        "|" => self.or(ch[0], ch[1], l),
                        _ => self.xor(ch[0], ch[1], l),
                    }
                });
            }
            cur = nx;
        }
        cur[0]
    }
    fn any(&mut self, v: &[B], l: &Loc) -> B {
        self.reduce("|", v, l)
    }

    fn add(&mut self, a: &[B], b: &[B], cin: B, w: usize, l: &Loc) -> (Vec<B>, B) {
        let mut c = cin;
        let mut s = Vec::with_capacity(w);
        for i in 0..w {
            let x = a.get(i).copied().unwrap_or(B::C0);
            let y = b.get(i).copied().unwrap_or(B::C0);
            let p = self.xor(x, y, l);
            s.push(self.xor(p, c, l));
            let g = self.and(x, y, l);
            let pc = self.and(p, c, l);
            c = self.or(g, pc, l);
        }
        (s, c)
    }
    fn sub(&mut self, a: &[B], b: &[B], w: usize, l: &Loc) -> (Vec<B>, B) {
        let nb: Vec<B> = (0..w)
            .map(|i| b.get(i).copied().unwrap_or(B::C0))
            .collect::<Vec<_>>();
        let nb: Vec<B> = nb.into_iter().map(|x| self.not(x, l)).collect();
        self.add(a, &nb, B::C1, w, l)
    }
    fn eq(&mut self, a: &[B], b: &[B], l: &Loc) -> B {
        let w = a.len().max(b.len());
        let mut v = Vec::with_capacity(w);
        for i in 0..w {
            let x = a.get(i).copied().unwrap_or(B::C0);
            let y = b.get(i).copied().unwrap_or(B::C0);
            let d = self.xor(x, y, l);
            v.push(d);
        }
        let any = self.any(&v, l);
        self.not(any, l)
    }
    fn shift(&mut self, a: &[B], amt: &[B], left: bool, fill: B, l: &Loc) -> Vec<B> {
        let w = a.len();
        let mut cur = a.to_vec();
        let mut overflow = Vec::new();
        for (s, &bit) in amt.iter().enumerate() {
            let k = 1usize.checked_shl(s as u32).unwrap_or(usize::MAX);
            if k >= w.max(1) {
                overflow.push(bit);
                continue;
            }
            let shifted: Vec<B> = (0..w)
                .map(|i| {
                    if left {
                        if i >= k { cur[i - k] } else { B::C0 }
                    } else if i + k < w {
                        cur[i + k]
                    } else {
                        fill
                    }
                })
                .collect();
            cur = (0..w)
                .map(|i| self.mux(bit, cur[i], shifted[i], l))
                .collect();
        }
        if !overflow.is_empty() {
            let o = self.any(&overflow, l);
            cur = cur
                .into_iter()
                .map(|b| self.mux(o, b, if left { B::C0 } else { fill }, l))
                .collect();
        }
        cur
    }

    // ------------------------------------------------------------ constants
    fn const_eval(&mut self, e: &Expr) -> Option<i128> {
        self.const_eval_in(e, &mut None)
    }

    /// Value of bit `root` on the paths still in the innermost loop (every
    /// `break`/`return` flag of that loop is 0 there), or None when it
    /// depends on a signal. Walks the gates built inside loops without
    /// building any.
    fn eval_live(&self, root: B, memo: &mut HashMap<u32, Option<bool>>) -> Option<bool> {
        let facts = self.loops.last();
        let mut stack = vec![(root, false)];
        while let Some((b, expanded)) = stack.pop() {
            let B::N(id) = b else { continue };
            if memo.contains_key(&id) {
                continue;
            }
            if facts.is_some_and(|f| f.left.contains(&b) || f.dones.contains(&b)) {
                memo.insert(id, Some(false));
                continue;
            }
            let Some(&(op, x, y, z)) = self.rev.get(&b) else {
                memo.insert(id, None);
                continue;
            };
            if !expanded {
                stack.push((b, true));
                for c in [x, y, z] {
                    if let B::N(cid) = c
                        && !memo.contains_key(&cid)
                    {
                        stack.push((c, false));
                    }
                }
                continue;
            }
            let v = |c: B| match c {
                B::C0 => Some(false),
                B::C1 => Some(true),
                B::N(i) => memo.get(&i).copied().flatten(),
            };
            let (p, q, r) = (v(x), v(y), v(z));
            let out = match op {
                "inv" => p.map(|a| !a),
                "and" => match (p, q) {
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    (Some(true), Some(true)) => Some(true),
                    _ => None,
                },
                "or" => match (p, q) {
                    (Some(true), _) | (_, Some(true)) => Some(true),
                    (Some(false), Some(false)) => Some(false),
                    _ => None,
                },
                "xor" => match (p, q) {
                    (Some(a), Some(c)) => Some(a ^ c),
                    _ => None,
                },
                // Y = s ? b : a, cached as (s, a, b)
                "mux" => match p {
                    Some(true) => r,
                    Some(false) => q,
                    None if q.is_some() && q == r => q,
                    None => None,
                },
                _ => None,
            };
            memo.insert(id, out);
        }
        match root {
            B::C0 => Some(false),
            B::C1 => Some(true),
            B::N(i) => memo.get(&i).copied().flatten(),
        }
    }

    /// Current value of variable `full` in a procedural block, on the paths
    /// still in the innermost loop (None: not a constant there).
    fn live_value(&mut self, full: &str, le: &mut LiveEnv<'_>) -> Option<i128> {
        let var = self.vars.get(full)?;
        if var.array.is_some() || var.width > 127 {
            return None;
        }
        let (signed, width) = (var.signed, var.width);
        if !(le.env.vals.contains_key(full)
            && (le.mode == Mode::Comb || le.env.blocking.contains(full)))
        {
            return None;
        }
        let bits = le.env.vals[full].clone();
        let mut v: i128 = 0;
        for (i, bv) in bits.iter().enumerate().take(width) {
            let bit = match *bv {
                BV::Hold => return None,
                BV::Load(b) => self.eval_live(b, &mut le.memo)?,
                BV::Cond(en, d) => match self.eval_live(en, &mut le.memo)? {
                    true => self.eval_live(d, &mut le.memo)?,
                    false => return None,
                },
            };
            if bit {
                v |= 1 << i;
            }
        }
        if signed && width > 0 && (v >> (width - 1)) & 1 == 1 {
            v -= 1 << width;
        }
        Some(v)
    }

    /// Is the loop test `c` true? Constant, or constant on every path still
    /// in the loop; otherwise HDL-E05 naming the loop (`what`) and None.
    fn loop_test(&mut self, what: &str, c: &Expr, env: &Env, mode: Mode, l: &Loc) -> Option<bool> {
        let mut le = Some(LiveEnv {
            env,
            mode,
            memo: HashMap::new(),
        });
        match self.const_eval_in(c, &mut le) {
            Some(v) => Some(v != 0),
            None => {
                self.cx.diags.push(
                    Diag::error(
                        "HDL-E05",
                        *l,
                        format!(
                            "{what} condition depends on a signal: it must be constant on every pass to be unrolled"
                        ),
                    )
                    .with_objects(vec![what.to_string()]),
                );
                None
            }
        }
    }

    /// Like `const_eval`, but variables take their current value in a
    /// procedural block on the paths that are still in the innermost loop
    /// (a loop condition).
    fn const_eval_in(&mut self, e: &Expr, ee: &mut Option<LiveEnv<'_>>) -> Option<i128> {
        Some(match e {
            Expr::Num {
                bits,
                signed,
                width,
                ..
            } => {
                let mut v: i128 = 0;
                for (i, b) in bits.iter().enumerate().take(127) {
                    if *b == b'1' {
                        v |= 1 << i;
                    }
                }
                let n = bits.len().min(127);
                if *signed && width.is_none() && n > 0 && bits[n - 1] == b'1' {
                    v -= 1 << n;
                }
                v
            }
            Expr::Fill(c, _) => i128::from(*c == b'1'),
            Expr::Id(n, _) => match self.resolve_const(n) {
                Some(c) => c.0,
                None => {
                    let le = ee.as_mut()?;
                    let full = self.resolve(n)?;
                    self.live_value(&full, le)?
                }
            },
            Expr::Unary(op, a, _) => {
                let a = self.const_eval_in(a, ee)?;
                match *op {
                    "-" => -a,
                    "+" => a,
                    "!" => i128::from(a == 0),
                    "~" => !a,
                    "|" => i128::from(a != 0),
                    "&" => i128::from(a == -1),
                    _ => return None,
                }
            }
            Expr::Binary(op, a, b, _) => {
                let (a, b) = (self.const_eval_in(a, ee)?, self.const_eval_in(b, ee)?);
                match *op {
                    "+" => a.wrapping_add(b),
                    "-" => a.wrapping_sub(b),
                    "*" => a.wrapping_mul(b),
                    "/" => a.checked_div(b)?,
                    "%" => a.checked_rem(b)?,
                    "**" => a.checked_pow(u32::try_from(b).ok()?)?,
                    "<<" | "<<<" => a.checked_shl(u32::try_from(b).ok()?)?,
                    ">>" | ">>>" => a.checked_shr(u32::try_from(b).ok()?)?,
                    "&" => a & b,
                    "|" => a | b,
                    "^" => a ^ b,
                    "~^" => !(a ^ b),
                    "==" | "===" => i128::from(a == b),
                    "!=" | "!==" => i128::from(a != b),
                    "<" => i128::from(a < b),
                    "<=" => i128::from(a <= b),
                    ">" => i128::from(a > b),
                    ">=" => i128::from(a >= b),
                    "&&" => i128::from(a != 0 && b != 0),
                    "||" => i128::from(a != 0 || b != 0),
                    _ => return None,
                }
            }
            Expr::Ternary(c, a, b, _) => {
                if self.const_eval_in(c, ee)? != 0 {
                    self.const_eval_in(a, ee)?
                } else {
                    self.const_eval_in(b, ee)?
                }
            }
            Expr::Call(f, args, _) if f == "$clog2" => {
                let v = self.const_eval_in(args.first()?, ee)?;
                if v <= 1 {
                    0
                } else {
                    128 - (v - 1).leading_zeros() as i128
                }
            }
            Expr::Call(f, args, _) if f == "$signed" || f == "$unsigned" => {
                self.const_eval_in(args.first()?, ee)?
            }
            Expr::Call(f, args, _) if f == "$bits" => {
                let a = args.first()?;
                if let Expr::Id(n, _) = a
                    && self.resolve(n).is_none()
                    && self.resolve_const(n).is_none()
                    && let Some(t) = self.lookup_type(n)
                {
                    return Some(t.width as i128);
                }
                self.self_width(a) as i128
            }
            Expr::Index(..) if self.carray_peel(e).is_some() => {
                let (n, idx) = self.carray_peel(e)?;
                let mut ks = Vec::with_capacity(idx.len());
                for i in idx {
                    ks.push(self.const_eval_in(i, ee)?);
                }
                self.resolve_carray(n)?.get(&ks)?
            }
            Expr::Index(..)
                if ee.is_some()
                    && self.arr_peel(e).is_some_and(|(f, idx)| {
                        idx.len() >= 2 && idx.len() == self.arr_dims(&f).len()
                    }) =>
            {
                // a word of a multi-dimensional memory, by its declared indices
                let (full, idx) = self.arr_peel(e)?;
                let mut word = full;
                for i in idx {
                    let k = self.const_eval_in(i, ee)?;
                    word.push_str(&format!("[{k}]"));
                }
                return self.live_value(&word, ee.as_mut()?);
            }
            Expr::Concat(v, _) => {
                let mut acc: i128 = 0;
                for e in v {
                    let w = self.self_width(e);
                    let x = self.const_eval_in(e, ee)?;
                    acc = (acc << w) | (x & ((1i128 << w.min(126)) - 1));
                }
                acc
            }
            Expr::Index(b, i, _)
                if ee.is_some()
                    && matches!(&**b, Expr::Id(n, _)
                        if self.resolve_const(n).is_none() && self.resolve(n).is_some()) =>
            {
                // a bit or a memory word of a variable, by its declared index
                let Expr::Id(n, _) = &**b else { return None };
                let full = self.resolve(n)?;
                let i = self.const_eval_in(i, ee)?;
                if self.vars[&full].array.is_some() {
                    let word = format!("{full}[{i}]");
                    return self.live_value(&word, ee.as_mut()?);
                }
                let pos = self.vars[&full].index_to_pos(i64::try_from(i).ok()?)?;
                (self.live_value(&full, ee.as_mut()?)? >> pos.min(126)) & 1
            }
            Expr::Index(b, i, _) => {
                let v = self.const_eval_in(b, ee)?;
                let i = self.const_eval_in(i, ee)?;
                (v >> i.clamp(0, 126)) & 1
            }
            Expr::Range(b, hi, lo, _) => {
                let v = self.const_eval_in(b, ee)?;
                let (hi, lo) = (self.const_eval_in(hi, ee)?, self.const_eval_in(lo, ee)?);
                let w = (hi - lo).unsigned_abs().min(126) as u32 + 1;
                (v >> lo.clamp(0, 126)) & ((1i128 << w) - 1)
            }
            Expr::Cast(n, e, _) => {
                let n = self.const_eval_in(n, ee)?.clamp(1, 126) as u32;
                self.const_eval_in(e, ee)? & ((1i128 << n) - 1)
            }
            _ => return None,
        })
    }

    // ------------------------------------------------------------ widths
    fn self_width(&mut self, e: &Expr) -> usize {
        if matches!(
            e,
            Expr::Member(..) | Expr::Index(..) | Expr::Range(..) | Expr::Part(..)
        ) && let Some(r) = self.sv_rewrite(e)
        {
            return self.self_width(&r);
        }
        match e {
            Expr::Num { width, bits, .. } => {
                width.map(|w| w as usize).unwrap_or(bits.len().max(32))
            }
            Expr::Fill(..) => 1,
            Expr::Id(n, _) => {
                if let Some(f) = self.resolve(n) {
                    return self.vars[&f].width;
                }
                self.resolve_const(n).map(|c| c.1).unwrap_or(1)
            }
            Expr::Index(..) => {
                // memory word (or sub-array), parameter array element, or single bit
                if let Some((f, _)) = self.arr_peel(e) {
                    return self.vars[&f].width;
                }
                if let Some((n, _, idx)) = index_chain(e)
                    && let Some(a) = self.resolve_carray(n)
                    && idx.len() <= a.dims.len()
                {
                    return a.width;
                }
                1
            }
            Expr::Range(_, a, b, _) => match (self.const_eval(a), self.const_eval(b)) {
                (Some(a), Some(b)) => (a - b).unsigned_abs() as usize + 1,
                _ => 1,
            },
            Expr::Part(_, _, w, _, _) => self.const_eval(w).unwrap_or(1).max(1) as usize,
            Expr::Unary(op, a, _) => match *op {
                "~" | "-" | "+" => self.self_width(a),
                _ => 1,
            },
            Expr::Binary(op, a, b, _) => match *op {
                "==" | "!=" | "===" | "!==" | "<" | "<=" | ">" | ">=" | "&&" | "||" => 1,
                "<<" | ">>" | "<<<" | ">>>" | "**" => self.self_width(a),
                _ => self.self_width(a).max(self.self_width(b)),
            },
            Expr::Ternary(_, a, b, _) => self.self_width(a).max(self.self_width(b)),
            Expr::Concat(v, _) => v.iter().map(|x| self.self_width(x)).sum(),
            Expr::Repl(n, v, _) => {
                let n = self.const_eval(n).unwrap_or(1).max(0) as usize;
                n * v.iter().map(|x| self.self_width(x)).sum::<usize>()
            }
            Expr::Call(f, args, _) => match f.as_str() {
                "$signed" | "$unsigned" => args.first().map(|a| self.self_width(a)).unwrap_or(1),
                "$clog2" | "$bits" => 32,
                _ => match self.funcs.get(f).copied() {
                    Some(func) if !func.is_task => self.func_width(func).1,
                    Some(_) => 1,
                    None => 1,
                },
            },
            Expr::Str(s, _) => s.len() * 8,
            Expr::Cast(n, _, _) => self.const_eval(n).unwrap_or(1).max(1) as usize,
            Expr::Member(..) => 1,
            Expr::Pattern(p, _) => match p.items.as_slice() {
                [(PatKey::Default, d)] => self.self_width(d),
                v => {
                    let one: usize = v.iter().map(|x| self.self_width(&x.1)).sum();
                    match &p.repl {
                        Some(c) => self.const_eval(c).unwrap_or(1).clamp(0, 1 << 20) as usize * one,
                        None => one,
                    }
                }
            },
        }
    }

    fn is_signed(&self, e: &Expr) -> bool {
        match e {
            Expr::Num { signed, .. } => *signed,
            Expr::Id(n, _) => self
                .resolve(n)
                .map(|f| self.vars[&f].signed)
                .unwrap_or(false),
            Expr::Call(f, _, _) => f == "$signed",
            Expr::Unary("-", a, _) => self.is_signed(a),
            Expr::Binary(op, a, b, _) if matches!(*op, "+" | "-" | "*" | "&" | "|" | "^") => {
                self.is_signed(a) && self.is_signed(b)
            }
            _ => false,
        }
    }

    fn extend(&self, mut v: Vec<B>, w: usize, signed: bool) -> Vec<B> {
        let fill = if signed {
            v.last().copied().unwrap_or(B::C0)
        } else {
            B::C0
        };
        v.resize(w, fill);
        v
    }

    // ------------------------------------------------------------ expressions
    /// Lower `e` to exactly `w` bits (context-determined width semantics).
    fn ex(&mut self, e: &Expr, w: usize, env: &mut Option<(&mut Env, Mode)>) -> Vec<B> {
        let l = *e.loc();
        let w = w.max(1);
        if matches!(
            e,
            Expr::Member(..) | Expr::Index(..) | Expr::Range(..) | Expr::Part(..)
        ) && let Some(r) = self.sv_rewrite(e)
        {
            return self.ex(&r, w, env);
        }
        if let Expr::Cast(n, x, _) = e {
            let n = self.const_eval(n).unwrap_or(1).max(1) as usize;
            let sw = self.self_width(x).max(n);
            let mut v = self.ex(x, sw, env);
            v.truncate(n);
            let s = self.is_signed(x);
            return self.extend(v, w, s);
        }
        match e {
            Expr::Num {
                bits,
                width,
                signed,
                ..
            } => {
                let v: Vec<B> = bits
                    .iter()
                    .map(|b| if *b == b'1' { B::C1 } else { B::C0 })
                    .collect();
                let s = *signed && width.is_none();
                let mut v = self.extend(v, bits.len(), false);
                if v.len() > w {
                    v.truncate(w);
                }
                self.extend(v, w, s)
            }
            Expr::Fill(c, _) => vec![if *c == b'1' { B::C1 } else { B::C0 }; w],
            Expr::Str(..) | Expr::Member(..) | Expr::Cast(..) => vec![B::C0; w],
            Expr::Pattern(p, pl) => {
                // no known target type: the elements are the bits of a w-bit vector
                let ti = TypeInfo {
                    width: w,
                    ..TypeInfo::default()
                };
                if let Some(e) = self.expand_pattern(p, pl, &ti) {
                    return self.ex(&e, w, env);
                }
                // 0.2.0 reading: positional items, equal slices, the first most significant
                let v: Vec<&Expr> = p.items.iter().map(|x| &x.1).collect();
                let ew = if w.is_multiple_of(v.len()) {
                    Some(w / v.len())
                } else {
                    None
                };
                let mut out = Vec::new();
                for x in v.iter().rev() {
                    let xw = ew.unwrap_or_else(|| self.self_width(x));
                    out.extend(self.ex(x, xw, env));
                }
                out.truncate(w);
                self.extend(out, w, false)
            }
            Expr::Id(n, _) => {
                if let Some(full) = self.resolve(n) {
                    if self.vars[&full].array.is_some() {
                        self.err("HDL-E05", &l, format!("memory '{n}' must be indexed"));
                        return vec![B::C0; w];
                    }
                    let signed = self.vars[&full].signed;
                    let v = self.read_var(&full, env);
                    let mut v = v;
                    v.truncate(w);
                    return self.extend(v, w, signed);
                }
                if let Some((c, cw)) = self.resolve_const(n) {
                    let v: Vec<B> = (0..cw.max(1))
                        .map(|i| {
                            if i < 127 && (c >> i) & 1 == 1 {
                                B::C1
                            } else {
                                B::C0
                            }
                        })
                        .collect();
                    let mut v = v;
                    v.truncate(w);
                    return self.extend(v, w, c < 0);
                }
                // implicit 1-bit net
                self.warn(
                    "HDL-W05",
                    &l,
                    format!("'{n}' is not declared; treated as an implicit 1-bit wire"),
                    vec![n.clone()],
                );
                let full = self.scoped(n);
                self.vars.insert(
                    full.clone(),
                    Var {
                        range: None,
                        width: 1,
                        dir: None,
                        signed: false,
                        array: None,
                        bits: None,
                        loc: l,
                        temp: false,
                    },
                );
                let v = self.read_var(&full, env);
                self.extend(v, w, false)
            }
            Expr::Index(b, i, _) => {
                let v = self.index_read(e, b, i, env, &l);
                let mut v = v;
                v.truncate(w);
                self.extend(v, w, false)
            }
            Expr::Range(b, hi, lo, _) => {
                let (Some(hi), Some(lo)) = (self.const_eval(hi), self.const_eval(lo)) else {
                    self.err(
                        "HDL-E05",
                        &l,
                        "part-select bounds must be constant (use +: / -:)",
                    );
                    return vec![B::C0; w];
                };
                let v = self.slice(b, hi as i64, lo as i64, env, &l);
                self.extend(v, w, false)
            }
            Expr::Part(b, base, width, up, _) => {
                let Some(pw) = self.const_eval(width) else {
                    self.err("HDL-E05", &l, "indexed part-select width must be constant");
                    return vec![B::C0; w];
                };
                let pw = pw.max(1) as usize;
                let v = if let Some(bv) = self.const_eval(base) {
                    let (hi, lo) = if *up {
                        (bv as i64 + pw as i64 - 1, bv as i64)
                    } else {
                        (bv as i64, bv as i64 - pw as i64 + 1)
                    };
                    self.slice(b, hi, lo, env, &l)
                } else {
                    // variable base: shift the whole vector right by (base - lsb)
                    let bw = self.self_width(b);
                    let all = self.ex(b, bw, env);
                    let (lsb, desc) = self.lsb_of(b);
                    let base_w = self.self_width(base);
                    let mut base_bits = self.ex(base, base_w.max(32), env);
                    if lsb != 0 || !desc {
                        let lsbv: Vec<B> = (0..base_bits.len())
                            .map(|i| if (lsb >> i) & 1 == 1 { B::C1 } else { B::C0 })
                            .collect();
                        base_bits = self.sub(&base_bits, &lsbv, base_bits.len(), &l).0;
                    }
                    if !*up {
                        let k: Vec<B> = (0..base_bits.len())
                            .map(|i| {
                                if ((pw as i64 - 1) >> i) & 1 == 1 {
                                    B::C1
                                } else {
                                    B::C0
                                }
                            })
                            .collect();
                        base_bits = self.sub(&base_bits, &k, base_bits.len(), &l).0;
                    }
                    let sh = self.shift(&all, &base_bits, false, B::C0, &l);
                    sh.into_iter().take(pw).collect()
                };
                self.extend(v, w, false)
            }
            Expr::Unary(op, a, _) => match *op {
                "~" => {
                    let v = self.ex(a, w, env);
                    v.into_iter().map(|b| self.not(b, &l)).collect()
                }
                "+" => self.ex(a, w, env),
                "-" => {
                    let v = self.ex(a, w, env);
                    let z = vec![B::C0; w];
                    self.sub(&z, &v, w, &l).0
                }
                "!" => {
                    let aw = self.self_width(a);
                    let v = self.ex(a, aw, env);
                    let any = self.any(&v, &l);
                    let r = self.not(any, &l);
                    self.extend(vec![r], w, false)
                }
                op => {
                    let aw = self.self_width(a);
                    let v = self.ex(a, aw, env);
                    let (base, inv) = match op {
                        "&" => ("&", false),
                        "~&" => ("&", true),
                        "|" => ("|", false),
                        "~|" => ("|", true),
                        "^" => ("^", false),
                        _ => ("^", true),
                    };
                    let r = self.reduce(base, &v, &l);
                    let r = if inv { self.not(r, &l) } else { r };
                    self.extend(vec![r], w, false)
                }
            },
            Expr::Binary(op, a, b, _) => self.binary(op, a, b, w, env, &l),
            Expr::Ternary(c, a, b, _) => {
                let cw = self.self_width(c);
                let cv = self.ex(c, cw, env);
                let s = self.any(&cv, &l);
                let x = self.ex(a, w, env);
                let y = self.ex(b, w, env);
                (0..w).map(|i| self.mux(s, y[i], x[i], &l)).collect()
            }
            Expr::Concat(v, _) => {
                let mut out = Vec::new();
                for x in v.iter().rev() {
                    let xw = self.self_width(x);
                    out.extend(self.ex(x, xw, env));
                }
                out.truncate(w);
                self.extend(out, w, false)
            }
            Expr::Repl(n, v, _) => {
                let Some(n) = self.const_eval(n) else {
                    self.err("HDL-E05", &l, "replication count must be constant");
                    return vec![B::C0; w];
                };
                let mut one = Vec::new();
                for x in v.iter().rev() {
                    let xw = self.self_width(x);
                    one.extend(self.ex(x, xw, env));
                }
                let mut out = Vec::new();
                for _ in 0..n.max(0) {
                    out.extend(one.iter().copied());
                }
                out.truncate(w);
                self.extend(out, w, false)
            }
            Expr::Call(f, args, _) => self.call(f, args, w, env, &l),
        }
    }

    fn lsb_of(&self, b: &Expr) -> (i64, bool) {
        if let Expr::Id(n, _) = b
            && let Some(f) = self.resolve(n)
            && let Some((msb, lsb)) = self.vars[&f].range
        {
            return (lsb, msb >= lsb);
        }
        (0, true)
    }

    fn binary(
        &mut self,
        op: &str,
        a: &Expr,
        b: &Expr,
        w: usize,
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
    ) -> Vec<B> {
        match op {
            "&" | "|" | "^" | "~^" => {
                let x = self.ex(a, w, env);
                let y = self.ex(b, w, env);
                (0..w)
                    .map(|i| match op {
                        "&" => self.and(x[i], y[i], l),
                        "|" => self.or(x[i], y[i], l),
                        "^" => self.xor(x[i], y[i], l),
                        _ => {
                            let t = self.xor(x[i], y[i], l);
                            self.not(t, l)
                        }
                    })
                    .collect()
            }
            "+" | "-" => {
                let x = self.ex(a, w, env);
                let y = self.ex(b, w, env);
                if op == "+" {
                    self.add(&x, &y, B::C0, w, l).0
                } else {
                    self.sub(&x, &y, w, l).0
                }
            }
            "*" => {
                let x = self.ex(a, w, env);
                let y = self.ex(b, w, env);
                let mut acc = vec![B::C0; w];
                for (j, &yb) in y.iter().enumerate() {
                    if yb == B::C0 {
                        continue;
                    }
                    let pp: Vec<B> = (0..w)
                        .map(|i| {
                            if i >= j {
                                self.and(x[i - j], yb, l)
                            } else {
                                B::C0
                            }
                        })
                        .collect();
                    acc = self.add(&acc, &pp, B::C0, w, l).0;
                }
                acc
            }
            "/" | "%" => {
                let x = self.ex(a, w, env);
                if let Some(d) = self.const_eval(b)
                    && d > 0
                    && d & (d - 1) == 0
                {
                    let k = d.trailing_zeros() as usize;
                    return if op == "/" {
                        (0..w)
                            .map(|i| x.get(i + k).copied().unwrap_or(B::C0))
                            .collect()
                    } else {
                        (0..w).map(|i| if i < k { x[i] } else { B::C0 }).collect()
                    };
                }
                self.cx.diags.push(Diag::info(
                    "HDL-I01",
                    *l,
                    format!(
                        "operator '{op}' approximated: each result bit depends on all operand bits"
                    ),
                ));
                let bw = self.self_width(b);
                let y = self.ex(b, bw, env);
                let mut all = x.clone();
                all.extend(y);
                let r = self.reduce("^", &all, l);
                vec![r; w]
            }
            "**" => match (self.const_eval(a), self.const_eval(b)) {
                (Some(2), _) => {
                    let bw = self.self_width(b);
                    let y = self.ex(b, bw, env);
                    let mut one = vec![B::C0; w];
                    one[0] = B::C1;
                    self.shift(&one, &y, true, B::C0, l)
                }
                _ => {
                    self.err(
                        "HDL-E02",
                        l,
                        "'**' is supported only with constant operands or base 2",
                    );
                    vec![B::C0; w]
                }
            },
            "<<" | ">>" | "<<<" | ">>>" => {
                let x = self.ex(a, w, env);
                let arith = op == ">>>" && self.is_signed(a);
                let fill = if arith {
                    x.last().copied().unwrap_or(B::C0)
                } else {
                    B::C0
                };
                if let Some(k) = self.const_eval(b) {
                    let k = k.max(0) as usize;
                    return (0..w)
                        .map(|i| {
                            if op.starts_with('<') {
                                if i >= k { x[i - k] } else { B::C0 }
                            } else {
                                x.get(i + k).copied().unwrap_or(fill)
                            }
                        })
                        .collect();
                }
                let bw = self.self_width(b);
                let y = self.ex(b, bw, env);
                self.shift(&x, &y, op.starts_with('<'), fill, l)
            }
            "==" | "!=" | "===" | "!==" => {
                let ow = self.self_width(a).max(self.self_width(b));
                let x = self.ex(a, ow, env);
                let y = self.ex(b, ow, env);
                let e = self.eq(&x, &y, l);
                let r = if op.starts_with('!') {
                    self.not(e, l)
                } else {
                    e
                };
                self.extend(vec![r], w, false)
            }
            "<" | "<=" | ">" | ">=" => {
                let ow = self.self_width(a).max(self.self_width(b));
                let x = self.ex(a, ow, env);
                let y = self.ex(b, ow, env);
                // a < b  <=>  borrow of a - b  <=> !carry
                let (p, q) = if op.starts_with('<') {
                    (&x, &y)
                } else {
                    (&y, &x)
                };
                let (_, carry) = self.sub(p, q, ow, l);
                let lt = self.not(carry, l);
                let r = if op.ends_with('=') {
                    let e = self.eq(&x, &y, l);
                    self.or(lt, e, l)
                } else {
                    lt
                };
                self.extend(vec![r], w, false)
            }
            "&&" | "||" => {
                let aw = self.self_width(a);
                let bw = self.self_width(b);
                let x = self.ex(a, aw, env);
                let y = self.ex(b, bw, env);
                let xa = self.any(&x, l);
                let ya = self.any(&y, l);
                let r = if op == "&&" {
                    self.and(xa, ya, l)
                } else {
                    self.or(xa, ya, l)
                };
                self.extend(vec![r], w, false)
            }
            _ => {
                self.err("HDL-E02", l, format!("operator '{op}' is not supported"));
                vec![B::C0; w]
            }
        }
    }

    fn call(
        &mut self,
        f: &str,
        args: &[Expr],
        w: usize,
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
    ) -> Vec<B> {
        match f {
            "$signed" | "$unsigned" => {
                let Some(a) = args.first() else {
                    return vec![B::C0; w];
                };
                let aw = self.self_width(a);
                let v = self.ex(a, aw.min(w), env);
                self.extend(v, w, f == "$signed")
            }
            "$clog2" | "$bits" => {
                let v = if f == "$bits" {
                    args.first().map(|a| self.self_width(a) as i128)
                } else {
                    args.first()
                        .and_then(|a| self.const_eval(&Expr::Call(f.into(), vec![a.clone()], *l)))
                };
                match v {
                    Some(v) => (0..w)
                        .map(|i| {
                            if i < 127 && (v >> i) & 1 == 1 {
                                B::C1
                            } else {
                                B::C0
                            }
                        })
                        .collect(),
                    None => {
                        self.err("HDL-E05", l, format!("{f} needs a constant argument"));
                        vec![B::C0; w]
                    }
                }
            }
            _ if f.starts_with('$') => {
                self.err(
                    "HDL-E02",
                    l,
                    format!("system function '{f}' is not supported"),
                );
                vec![B::C0; w]
            }
            _ => self.user_call(f, args, w, env, l, false),
        }
    }

    /// Call of a user function or task, expanded inline at the call site
    /// (`as_stmt`: a call statement). Arguments are evaluated in the caller;
    /// after the body, `output`/`inout`/`ref` arguments are assigned to
    /// their actuals from left to right (IEEE 1800-2017 §13.5). A function
    /// runs in a private environment; a task runs in the caller's, so its
    /// writes to module variables take effect.
    fn user_call(
        &mut self,
        f: &str,
        args: &[Expr],
        w: usize,
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
        as_stmt: bool,
    ) -> Vec<B> {
        let Some(func) = self.funcs.get(f).copied() else {
            self.err("HDL-E05", l, format!("function '{f}' is not defined"));
            return vec![B::C0; w];
        };
        let what = if func.is_task { "task" } else { "function" };
        let first_call = self.cx.called.insert((func.name.clone(), func.loc));
        if func.is_task && func.timing {
            if first_call {
                self.cx.diags.push(
                    Diag::error(
                        "HDL-E02",
                        *l,
                        format!(
                            "task '{f}' has timing control (#, @, wait) and is not synthesizable"
                        ),
                    )
                    .with_objects(vec![f.to_string()]),
                );
            }
            return vec![B::C0; w];
        }
        if !func.errors.is_empty() {
            // syntax errors of a function are reported once it is used
            if first_call {
                self.cx.diags.extend(func.errors.iter().cloned());
            }
            return vec![B::C0; w];
        }
        if func.uses_string {
            self.err(
                "HDL-E02",
                l,
                format!("{what} '{f}' uses the simulation-only type 'string'"),
            );
            return vec![B::C0; w];
        }
        if func.is_task && !as_stmt {
            self.err(
                "HDL-E05",
                l,
                format!("task '{f}' is called in an expression: call it as a statement"),
            );
            return vec![B::C0; w];
        }
        if self.func_depth > 16 {
            self.err(
                "HDL-E05",
                l,
                format!("{what} '{f}' recursion is not supported"),
            );
            return vec![B::C0; w];
        }
        let required = func
            .args
            .iter()
            .rposition(|a| a.init.is_none())
            .map_or(0, |k| k + 1);
        if args.len() > func.args.len() || args.len() < required {
            self.err(
                "HDL-E05",
                l,
                format!("{what} '{f}' expects {} argument(s)", func.args.len()),
            );
            return vec![B::C0; w];
        }
        // output, inout and ref arguments need an assignable actual
        let mut bad = false;
        for (k, (a, fa)) in args.iter().zip(&func.args).enumerate() {
            let dir = fa.dir.unwrap_or(Dir::Input);
            if dir == Dir::Input {
                continue;
            }
            let dname = if dir == Dir::Output {
                "output"
            } else {
                "inout"
            };
            if !self.is_assignable(a) {
                self.cx.diags.push(
                    Diag::error(
                        "HDL-E05",
                        *a.loc(),
                        format!(
                            "argument {} ('{}') of {what} '{f}' is an {dname}: its actual must be a variable",
                            k + 1,
                            fa.name
                        ),
                    )
                    .with_objects(vec![f.to_string(), fa.name.clone()]),
                );
                bad = true;
            } else if env.is_none() {
                self.err(
                    "HDL-E05",
                    l,
                    format!(
                        "{what} '{f}' has an {dname} argument and cannot be called in a continuous assignment"
                    ),
                );
                bad = true;
                break;
            }
        }
        // an unpacked array argument takes an array of the same shape
        let mut fdims: Vec<Vec<(i64, i64)>> = Vec::with_capacity(func.args.len());
        for fa in &func.args {
            let mut d = Vec::with_capacity(fa.array.len());
            for r in &fa.array {
                d.push(self.eval_range(&Some(r.clone()), &fa.loc).unwrap_or((0, 0)));
            }
            fdims.push(d);
        }
        for (k, fa) in func.args.iter().enumerate() {
            if fdims[k].is_empty() {
                continue;
            }
            let Some(a) = args.get(k) else {
                self.err(
                    "HDL-E02",
                    l,
                    format!(
                        "default value of unpacked array argument '{}' of {what} '{f}'",
                        fa.name
                    ),
                );
                bad = true;
                continue;
            };
            if self.arr_shape(a).is_none_or(|s| !same_shape(&s, &fdims[k])) {
                self.cx.diags.push(
                    Diag::error(
                        "HDL-E05",
                        *a.loc(),
                        format!(
                            "argument {} ('{}') of {what} '{f}' is an unpacked array {}: its actual must be an array of the same shape",
                            k + 1,
                            fa.name,
                            shape_text(&fdims[k])
                        ),
                    )
                    .with_objects(vec![f.to_string(), fa.name.clone()]),
                );
                bad = true;
            }
        }
        if bad {
            return vec![B::C0; w];
        }
        // evaluate arguments in the caller context (defaults for missing
        // ones); an array argument word by word
        let mut argv = Vec::new();
        for (k, fa) in func.args.iter().enumerate() {
            let shape = self.decl_shape(fa);
            let dir = fa.dir.unwrap_or(Dir::Input);
            let actual = args.get(k).or(fa.init.as_ref());
            let bits: Option<Vec<Vec<B>>> = match (dir, actual) {
                (Dir::Output, _) | (_, None) => None,
                (_, Some(a)) if !fdims[k].is_empty() => {
                    let ad = self.arr_shape(a).unwrap_or_default();
                    let mut ws = Vec::new();
                    for x in elem_exprs(a, &ad) {
                        ws.push(self.ex(&x, shape.1, env));
                    }
                    Some(ws)
                }
                (_, Some(a)) => Some(vec![self.ex(a, shape.1, env)]),
            };
            argv.push((fa, shape, bits));
        }
        // function scope: temporaries named `<f>$f<depth>.<var>`
        self.func_depth += 1;
        let pfx = format!("{}{}$f{}.", self.scopes.last().unwrap(), f, self.func_depth);
        self.scopes.push(pfx.clone());
        let temp = |s: &mut Self, k: String, shape: Shape, dims: &[(i64, i64)], loc: Loc| {
            let (r, tw, sg, agg) = shape;
            let v = Var {
                range: r,
                width: tw,
                dir: None,
                signed: sg,
                array: None,
                bits: None,
                loc,
                temp: true,
            };
            if !dims.is_empty() && dims_count(dims) <= 1 << 20 {
                s.make_words(&k, dims, &v);
                s.vars.insert(
                    k.clone(),
                    Var {
                        array: dims.first().copied(),
                        ..v
                    },
                );
            } else {
                s.vars.insert(k.clone(), v);
            }
            if let Some(t) = agg {
                s.vtypes.insert(k, t);
            }
        };
        let rshape = if func.is_task {
            (None, 1, false, None)
        } else {
            self.func_width(func)
        };
        let rk = format!("{pfx}{f}");
        temp(self, rk.clone(), rshape, &[], func.loc);
        let mut init: Vec<(String, Vec<B>)> = Vec::new();
        for (k, (fa, shape, bits)) in argv.iter().enumerate() {
            let key = format!("{pfx}{}", fa.name);
            temp(self, key.clone(), shape.clone(), &fdims[k], fa.loc);
            if let Some(b) = bits {
                let names = if fdims[k].is_empty() {
                    vec![key]
                } else {
                    self.arr_leaves(&key)
                };
                init.extend(names.into_iter().zip(b.iter().cloned()));
            }
        }
        for lv in &func.locals {
            let shape = self.decl_shape(lv);
            let mut d = Vec::with_capacity(lv.array.len());
            for r in &lv.array {
                d.push(self.eval_range(&Some(r.clone()), &lv.loc).unwrap_or((0, 0)));
            }
            temp(self, format!("{pfx}{}", lv.name), shape, &d, lv.loc);
        }
        let saved_owner = self.owner.clone();
        let saved_loops = std::mem::take(&mut self.loops);
        self.ret_stack.push(rk.clone());
        let mut fenv = Env::default();
        // a task runs in the caller's environment (and mode)
        let (benv, mode): (&mut Env, Mode) = match env {
            Some((ce, m)) if func.is_task => (&mut **ce, *m),
            _ => (&mut fenv, Mode::Comb),
        };
        let saved_flags = (benv.done, benv.brk, benv.cont);
        (benv.done, benv.brk, benv.cont) = (B::C0, B::C0, B::C0);
        for (k, b) in init {
            benv.vals
                .insert(k.clone(), b.into_iter().map(BV::Load).collect());
            benv.blocking.insert(k);
        }
        self.exec(&func.body, benv, mode);
        (benv.done, benv.brk, benv.cont) = saved_flags;
        self.ret_stack.pop();
        self.loops = saved_loops;
        let res = self.materialize(&rk, benv);
        let mut outs: Vec<(Expr, Vec<B>, bool)> = Vec::new();
        for (k, (a, fa)) in args.iter().zip(&func.args).enumerate() {
            if fa.dir.unwrap_or(Dir::Input) == Dir::Input {
                continue;
            }
            let key = format!("{pfx}{}", fa.name);
            if fdims[k].is_empty() {
                let v = self.materialize(&key, benv);
                outs.push((a.clone(), v, argv[k].1.2));
                continue;
            }
            let ad = self.arr_shape(a).unwrap_or_default();
            for (wn, x) in self.arr_leaves(&key).into_iter().zip(elem_exprs(a, &ad)) {
                let v = self.materialize(&wn, benv);
                outs.push((x, v, argv[k].1.2));
            }
        }
        // drop function temporaries
        benv.vals.retain(|k, _| !k.starts_with(&pfx));
        benv.blocking.retain(|k| !k.starts_with(&pfx));
        self.vars.retain(|k, _| !k.starts_with(&pfx));
        self.vtypes.retain(|k, _| !k.starts_with(&pfx));
        self.scopes.pop();
        self.func_depth -= 1;
        self.owner = saved_owner;
        // outputs back to their actuals, left to right
        if let Some((ce, m)) = env {
            for (a, v, signed) in outs {
                self.assign_bits(true, &a, v, signed, ce, *m, l);
            }
        }
        let mut res = res;
        res.truncate(w);
        self.extend(res, w, false)
    }

    /// Can `e` be written (an output argument's actual)?
    fn is_assignable(&self, e: &Expr) -> bool {
        match e {
            Expr::Member(..) => e.root().is_some_and(|r| self.resolve(r).is_some()),
            Expr::Index(b, _, _) | Expr::Range(b, _, _, _) | Expr::Part(b, _, _, _, _)
                if matches!(**b, Expr::Member(..)) =>
            {
                self.is_assignable(b)
            }
            Expr::Concat(v, _) => v.iter().all(|x| self.is_assignable(x)),
            _ => self.is_lvalue_like(e),
        }
    }

    /// Assign `v` (LSB-first; `signed` for the extension) to lvalue `lhs`.
    #[allow(clippy::too_many_arguments)]
    fn assign_bits(
        &mut self,
        blocking: bool,
        lhs: &Expr,
        mut v: Vec<B>,
        signed: bool,
        env: &mut Env,
        mode: Mode,
        loc: &Loc,
    ) {
        let tg = {
            let mut e = Some((&mut *env, mode));
            self.targets(lhs, &mut e)
        };
        let Some(tg) = tg else { return };
        v.truncate(tg.len());
        let v = self.extend(v, tg.len(), signed);
        self.write_targets(tg, v, blocking, env, loc);
    }

    /// Write bits `v` to targets `tg` in `env`.
    fn write_targets(&mut self, tg: Targets, v: Vec<B>, blocking: bool, env: &mut Env, loc: &Loc) {
        for (alts, b) in tg.into_iter().zip(v) {
            for (var, pos, cond) in alts {
                let width = self.vars[&var].width;
                let entry = env
                    .vals
                    .entry(var.clone())
                    .or_insert_with(|| vec![BV::Hold; width]);
                entry[pos] = match cond {
                    None => BV::Load(b),
                    Some(c) => {
                        let old = entry[pos];
                        self.merge(c, BV::Load(b), old, loc)
                    }
                };
                if blocking {
                    env.blocking.insert(var.clone());
                }
            }
        }
    }

    /// Current value of variable `full` as seen inside a procedural block.
    fn read_var(&mut self, full: &str, env: &mut Option<(&mut Env, Mode)>) -> Vec<B> {
        if let Some((e, mode)) = env
            && e.vals.contains_key(full)
            && (*mode == Mode::Comb || e.blocking.contains(full))
        {
            let snapshot = (**e).clone();
            return self.materialize(full, &snapshot);
        }
        self.var_bits(full)
    }

    fn materialize(&mut self, full: &str, env: &Env) -> Vec<B> {
        let own = self.var_bits(full);
        let l = self.vars.get(full).map(|v| v.loc).unwrap_or_else(Loc::none);
        match env.vals.get(full) {
            None => own,
            Some(v) => v
                .iter()
                .enumerate()
                .map(|(i, bv)| match *bv {
                    BV::Hold => own[i],
                    BV::Load(b) => b,
                    BV::Cond(en, d) => self.mux(en, own[i], d, &l),
                })
                .collect(),
        }
    }

    fn slice(
        &mut self,
        b: &Expr,
        hi: i64,
        lo: i64,
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
    ) -> Vec<B> {
        // base is a variable, a memory word, or a constant
        let (full, bits) = match self.base_bits(b, env, l) {
            Some(x) => x,
            None => return vec![B::C0; (hi - lo).unsigned_abs() as usize + 1],
        };
        let var = self.vars.get(&full).cloned();
        let (a, z) = (hi.min(lo), hi.max(lo));
        let mut out = Vec::new();
        for idx in a..=z {
            let pos = var
                .as_ref()
                .and_then(|v| v.index_to_pos(idx))
                .or(if var.is_none() {
                    Some(idx as usize)
                } else {
                    None
                });
            out.push(pos.and_then(|p| bits.get(p).copied()).unwrap_or(B::C0));
        }
        let descending_decl = var
            .as_ref()
            .and_then(|v| v.range)
            .map(|(m, ls)| m >= ls)
            .unwrap_or(true);
        if hi < lo || !descending_decl {
            out.reverse();
        }
        out
    }

    /// Bits of a select base: (variable full name, bits). Handles memory words `mem[i]` with constant i.
    fn base_bits(
        &mut self,
        b: &Expr,
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
    ) -> Option<(String, Vec<B>)> {
        match b {
            Expr::Id(n, _) => {
                if let Some(full) = self.resolve(n) {
                    if self.vars[&full].array.is_some() {
                        self.err(
                            "HDL-E05",
                            l,
                            format!("memory '{n}' must be indexed by a word first"),
                        );
                        return None;
                    }
                    let v = self.read_var(&full, env);
                    return Some((full, v));
                }
                if let Some((c, cw)) = self.resolve_const(n) {
                    let v = (0..cw.max(1))
                        .map(|i| {
                            if i < 127 && (c >> i) & 1 == 1 {
                                B::C1
                            } else {
                                B::C0
                            }
                        })
                        .collect();
                    return Some((String::new(), v));
                }
                self.err("HDL-E05", l, format!("'{n}' is not declared"));
                None
            }
            Expr::Index(..) => {
                if let Some((n, idx)) = self.carray_peel(b)
                    && let Some(a) = self.resolve_carray(n).cloned()
                {
                    return Some((String::new(), self.carray_read(&a, &idx, env, l)));
                }
                if self.carray_partial(b) {
                    self.sub_array_value(b, l);
                    return None;
                }
                if let Some((full, idx)) = self.arr_peel(b) {
                    if idx.len() < self.arr_dims(&full).len() {
                        self.sub_array_value(b, l);
                        return None;
                    }
                    return Some(self.arr_word_read(&full, &idx, env, l));
                }
                self.err("HDL-E02", l, "nested select of a non-memory");
                None
            }
            _ => {
                let w = self.self_width(b);
                Some((String::new(), self.ex(b, w, env)))
            }
        }
    }

    fn index_read(
        &mut self,
        e: &Expr,
        b: &Expr,
        i: &Expr,
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
    ) -> Vec<B> {
        // element of a constant parameter array?
        if let Some((n, idx)) = self.carray_peel(e)
            && let Some(a) = self.resolve_carray(n).cloned()
        {
            return self.carray_read(&a, &idx, env, l);
        }
        if self.carray_partial(e) {
            self.sub_array_value(e, l);
            return vec![B::C0];
        }
        // memory word?
        if let Some((full, idx)) = self.arr_peel(e) {
            if idx.len() < self.arr_dims(&full).len() {
                self.sub_array_value(e, l);
                return vec![B::C0; self.vars[&full].width];
            }
            return self.arr_word_read(&full, &idx, env, l).1;
        }
        let Some((full, bits)) = self.base_bits(b, env, l) else {
            return vec![B::C0];
        };
        let var = self.vars.get(&full).cloned();
        if let Some(k) = self.const_eval(i) {
            let pos = match &var {
                Some(v) => v.index_to_pos(k as i64),
                None => Some(k as usize),
            };
            return vec![pos.and_then(|p| bits.get(p).copied()).unwrap_or(B::C0)];
        }
        // variable bit select: mux over positions
        let iw = self.self_width(i).max(1);
        let iv = self.ex(i, iw, env);
        let mut out = B::C0;
        for (p, &bit) in bits.iter().enumerate() {
            let idx = var
                .as_ref()
                .and_then(|v| v.pos_to_index(p))
                .unwrap_or(p as i64);
            if idx < 0 {
                continue;
            }
            let kv: Vec<B> = (0..iw)
                .map(|j| if (idx >> j) & 1 == 1 { B::C1 } else { B::C0 })
                .collect();
            let hit = self.eq(&iv, &kv, l);
            out = self.mux(hit, out, bit, l);
        }
        vec![out]
    }

    // ------------------------------------------------------------ lvalues
    /// Targets of an lvalue, LSB-first: each RHS bit maps to alternatives (var, pos, condition).
    fn targets(&mut self, e: &Expr, env: &mut Option<(&mut Env, Mode)>) -> Option<Targets> {
        let l = *e.loc();
        if matches!(
            e,
            Expr::Member(..) | Expr::Index(..) | Expr::Range(..) | Expr::Part(..)
        ) && let Some(r) = self.sv_rewrite(e)
        {
            return self.targets(&r, env);
        }
        match e {
            Expr::Id(n, _) => {
                let full = match self.resolve(n) {
                    Some(f) => f,
                    None => {
                        self.warn(
                            "HDL-W05",
                            &l,
                            format!("'{n}' is not declared; treated as an implicit 1-bit wire"),
                            vec![n.clone()],
                        );
                        let full = self.scoped(n);
                        self.vars.insert(
                            full.clone(),
                            Var {
                                range: None,
                                width: 1,
                                dir: None,
                                signed: false,
                                array: None,
                                bits: None,
                                loc: l,
                                temp: false,
                            },
                        );
                        full
                    }
                };
                if self.vars[&full].array.is_some() {
                    self.err("HDL-E05", &l, format!("memory '{n}' must be indexed"));
                    return None;
                }
                let w = self.vars[&full].width;
                Some((0..w).map(|p| vec![(full.clone(), p, None)]).collect())
            }
            Expr::Concat(v, _) => {
                let mut out = Vec::new();
                for x in v.iter().rev() {
                    out.extend(self.targets(x, env)?);
                }
                Some(out)
            }
            Expr::Index(b, i, _) => {
                // memory word write? (one guard per dimension)
                if let Some((full, idx)) = self.arr_peel(e) {
                    if idx.len() < self.arr_dims(&full).len() {
                        self.sub_array_target(e, &l);
                        return None;
                    }
                    return self.arr_targets(&full, &idx, env, &l);
                }
                // a bit of a word whose address is not constant
                if let Some(t) = self.word_select_targets(e, env, &l) {
                    return t;
                }
                // word-then-bit: mem[k][j]
                let (full, _) = self.lv_base(b, &l)?;
                let var = self.vars[&full].clone();
                if let Some(k) = self.const_eval(i) {
                    return match var.index_to_pos(k as i64) {
                        Some(p) => Some(vec![vec![(full, p, None)]]),
                        None => {
                            self.warn(
                                "HDL-W06",
                                &l,
                                format!("bit {k} of '{full}' is out of range"),
                                vec![full.clone()],
                            );
                            Some(vec![vec![]])
                        }
                    };
                }
                let iw = self.self_width(i).max(1);
                let iv = self.ex(i, iw, env);
                let mut alts = Vec::new();
                for p in 0..var.width {
                    let idx = var.pos_to_index(p).unwrap_or(0);
                    if idx < 0 {
                        continue;
                    }
                    let kv: Vec<B> = (0..iw)
                        .map(|j| if (idx >> j) & 1 == 1 { B::C1 } else { B::C0 })
                        .collect();
                    let hit = self.eq(&iv, &kv, &l);
                    alts.push((full.clone(), p, Some(hit)));
                }
                Some(vec![alts])
            }
            Expr::Range(b, hi, lo, _) => {
                let (Some(hi), Some(lo)) = (self.const_eval(hi), self.const_eval(lo)) else {
                    self.err("HDL-E05", &l, "part-select bounds must be constant");
                    return None;
                };
                if let Some(t) = self.word_select_targets(e, env, &l) {
                    return t;
                }
                self.range_targets(b, hi as i64, lo as i64, &l)
            }
            Expr::Part(b, base, width, up, _) => {
                let Some(pw) = self.const_eval(width) else {
                    self.err("HDL-E05", &l, "indexed part-select width must be constant");
                    return None;
                };
                if let Some(t) = self.word_select_targets(e, env, &l) {
                    return t;
                }
                let Some(bv) = self.const_eval(base) else {
                    return self.part_decoder(b, base, pw.max(1) as usize, *up, env, &l);
                };
                let (hi, lo) = if *up {
                    (bv as i64 + pw as i64 - 1, bv as i64)
                } else {
                    (bv as i64, bv as i64 - pw as i64 + 1)
                };
                self.range_targets(b, hi, lo, &l)
            }
            _ => {
                self.err("HDL-E05", &l, "invalid left-hand side");
                None
            }
        }
    }

    /// `v[base +: pw]` / `v[base -: pw]` with a variable base on the left
    /// side: each select bit may land on several bits of `v`, each under
    /// `base == k` (a decoder, as synthesis builds it).
    fn part_decoder(
        &mut self,
        b: &Expr,
        base: &Expr,
        pw: usize,
        up: bool,
        env: &mut Option<(&mut Env, Mode)>,
        l: &Loc,
    ) -> Option<Targets> {
        let (full, _) = self.lv_base(b, l)?;
        let var = self.vars[&full].clone();
        let desc = var.range.map(|(m, ls)| m >= ls).unwrap_or(true);
        let bw = self.self_width(base).clamp(1, 62);
        let bvv = self.ex(base, bw, env);
        let mut out: Targets = vec![Vec::new(); pw];
        for p in 0..var.width {
            let idx = var.pos_to_index(p).unwrap_or(p as i64);
            for (j, alts) in out.iter_mut().enumerate() {
                let j = j as i64;
                let n = pw as i64;
                // base value that puts select bit j (LSB-first) on index idx
                let want = match (up, desc) {
                    (true, true) => idx - j,
                    (true, false) => idx - n + 1 + j,
                    (false, true) => idx + n - 1 - j,
                    (false, false) => idx + j,
                };
                if want < 0 || want >= 1i64 << bw {
                    continue;
                }
                let kv: Vec<B> = (0..bw)
                    .map(|k| if (want >> k) & 1 == 1 { B::C1 } else { B::C0 })
                    .collect();
                let hit = self.eq(&bvv, &kv, l);
                alts.push((full.clone(), p, Some(hit)));
            }
        }
        Some(out)
    }

    fn lv_base(&mut self, b: &Expr, l: &Loc) -> Option<(String, ())> {
        match b {
            Expr::Id(n, _) => match self.resolve(n) {
                Some(f) => Some((f, ())),
                None => {
                    self.err("HDL-E05", l, format!("'{n}' is not declared"));
                    None
                }
            },
            Expr::Index(..) => {
                if let Some((full, idx)) = self.arr_peel(b)
                    && idx.len() == self.arr_dims(&full).len()
                {
                    let mut word = full;
                    let mut all = true;
                    for i in idx {
                        match self.const_eval(i) {
                            Some(k) => word.push_str(&format!("[{k}]")),
                            None => {
                                all = false;
                                break;
                            }
                        }
                    }
                    if all && self.vars.contains_key(&word) {
                        return Some((word, ()));
                    }
                }
                self.err(
                    "HDL-E02",
                    l,
                    "this left-hand side select form is not supported",
                );
                None
            }
            _ => {
                self.err("HDL-E05", l, "invalid left-hand side");
                None
            }
        }
    }

    fn range_targets(&mut self, b: &Expr, hi: i64, lo: i64, l: &Loc) -> Option<Targets> {
        let (full, _) = self.lv_base(b, l)?;
        let var = self.vars[&full].clone();
        let (a, z) = (hi.min(lo), hi.max(lo));
        let mut out = Vec::new();
        for idx in a..=z {
            match var.index_to_pos(idx) {
                Some(p) => out.push(vec![(full.clone(), p, None)]),
                None => out.push(vec![]),
            }
        }
        let descending_decl = var.range.map(|(m, ls)| m >= ls).unwrap_or(true);
        if hi < lo || !descending_decl {
            out.reverse();
        }
        Some(out)
    }

    // ------------------------------------------------------------ continuous assign
    fn cont_assign(&mut self, lhs: &Expr, rhs: &Expr, loc: &Loc) {
        if let Some(words) = self.memory_words(lhs, rhs) {
            for (wl, wr) in words {
                self.cont_assign(&wl, &wr, loc);
            }
            return;
        }
        let expanded = self.with_target(lhs, rhs);
        let rhs = expanded.as_ref().unwrap_or(rhs);
        let owner = lhs.root().map(|r| self.scoped(r)).unwrap_or_default();
        self.set_owner(&owner);
        let mut none: Option<(&mut Env, Mode)> = None;
        let Some(tg) = self.targets(lhs, &mut none) else {
            return;
        };
        let w = tg.len().max(self.self_width(rhs));
        let mut v = self.ex(rhs, w, &mut none);
        v.truncate(tg.len());
        for (alts, b) in tg.into_iter().zip(v) {
            for (var, pos, cond) in alts {
                if cond.is_some() {
                    self.err(
                        "HDL-E02",
                        loc,
                        "variable index on the left side of a continuous assignment",
                    );
                    return;
                }
                let own = self.var_bits(&var)[pos];
                self.alias(own, b, loc);
            }
        }
    }

    fn alias(&mut self, target: B, src: B, loc: &Loc) {
        let lhs = self.bit_expr(target);
        let rhs = self.bit_expr(src);
        self.out.assigns.push(nl::Assign {
            lhs,
            rhs,
            loc: *loc,
        });
    }

    // ------------------------------------------------------------ procedural blocks
    /// Execute `x` unless a `return`, `break` or `continue` already left:
    /// under a conditional one, its effect is kept only where none happened.
    fn exec_guarded(&mut self, x: &Stmt, env: &mut Env, mode: Mode) {
        if let Some(f) = self.loops.last_mut() {
            if let B::N(_) = env.brk {
                f.left.insert(env.brk);
            }
            if let B::N(_) = env.done {
                f.dones.insert(env.done);
            }
        }
        let l = Loc::none();
        let skip = if env.brk == B::C0 && env.cont == B::C0 {
            env.done
        } else {
            let bc = self.or(env.brk, env.cont, &l);
            self.or(env.done, bc, &l)
        };
        match skip {
            B::C1 => {}
            B::C0 => self.exec(x, env, mode),
            c => {
                let before = env.clone();
                self.exec(x, env, mode);
                let after = std::mem::take(env);
                let mut out = before.clone();
                self.join(c, before, after, &mut out, &l);
                *env = out;
            }
        }
    }

    /// Unroll a loop (IEEE 1800-2017 §12.7). Before each pass `next` says
    /// whether to run it (None: stop, an error was given); `fixed`: a pass
    /// that changes nothing would repeat forever (no loop variable outside
    /// the environment). `break` and `continue` are flags beside the `done`
    /// flag of `return`.
    #[allow(clippy::too_many_arguments)]
    fn unroll(
        &mut self,
        what: &str,
        loc: &Loc,
        body: &Stmt,
        env: &mut Env,
        mode: Mode,
        fixed: bool,
        next: &mut dyn FnMut(&mut Self, &Env, usize) -> Option<bool>,
    ) {
        let saved = (env.brk, env.cont);
        (env.brk, env.cont) = (B::C0, B::C0);
        self.loops.push(LoopFacts::default());
        self.loop_depth += 1;
        let mut n = 0;
        loop {
            if env.brk == B::C1 || env.done == B::C1 {
                break;
            }
            if next(self, env, n) != Some(true) {
                break;
            }
            n += 1;
            if n > MAX_LOOP {
                self.cx.diags.push(
                    Diag::error("HDL-E05", *loc, format!("{what} does not terminate"))
                        .with_objects(vec![what.to_string()]),
                );
                break;
            }
            let before = fixed.then(|| env.clone());
            self.exec_guarded(body, env, mode);
            env.cont = B::C0;
            if before.is_some_and(|b| b == *env) {
                self.cx.diags.push(
                    Diag::error(
                        "HDL-E05",
                        *loc,
                        format!("{what} does not terminate: a pass changes nothing"),
                    )
                    .with_objects(vec![what.to_string()]),
                );
                break;
            }
        }
        self.loop_depth -= 1;
        if let Some(f) = self.loops.pop()
            && let Some(outer) = self.loops.last_mut()
        {
            // a `return` also leaves the enclosing loops
            outer.dones.extend(f.dones);
        }
        if self.loop_depth == 0 {
            self.rev.clear();
        }
        (env.brk, env.cont) = saved;
    }

    fn exec(&mut self, s: &Stmt, env: &mut Env, mode: Mode) {
        match s {
            Stmt::Null => {}
            Stmt::Block(label, v) => {
                // a block with declarations is a scope `<label>.` (`$blk<line>.`)
                let scope = v.iter().find_map(|x| match x {
                    Stmt::Decl(d) => Some(match label {
                        Some(l) => l.clone(),
                        None => format!("$blk{}", d.loc.line),
                    }),
                    _ => None,
                });
                if let Some(sc) = &scope {
                    let pfx = format!("{}{sc}.", self.scopes.last().unwrap());
                    self.scopes.push(pfx);
                }
                for x in v {
                    self.exec_guarded(x, env, mode);
                }
                if scope.is_some() {
                    self.scopes.pop();
                }
            }
            Stmt::Decl(d) => {
                let full = self.scoped(&d.name);
                if !self.vars.contains_key(&full) {
                    self.declare(d);
                }
                if self.func_depth > 0 {
                    let mut all = vec![full.clone()];
                    self.arr_names(&full, &mut all);
                    for n in all {
                        if let Some(v) = self.vars.get_mut(&n) {
                            v.temp = true;
                        }
                    }
                }
                if let Some(init) = &d.init {
                    let a =
                        Stmt::Assign(true, Expr::Id(d.name.clone(), d.loc), init.clone(), d.loc);
                    self.exec(&a, env, mode);
                }
            }
            Stmt::Return(e, loc) => {
                let Some(rv) = self.ret_stack.last().cloned() else {
                    self.err("HDL-E02", loc, "'return' outside a function");
                    return;
                };
                if let Some(e) = e {
                    let w = self.vars[&rv].width;
                    let expanded = match e {
                        Expr::Pattern(p, pl) => {
                            let ti = self.var_type(&rv);
                            self.expand_pattern(p, pl, &ti)
                        }
                        _ => None,
                    };
                    let e = expanded.as_ref().unwrap_or(e);
                    let v = {
                        let mut en = Some((&mut *env, mode));
                        self.ex(e, w, &mut en)
                    };
                    let width = v.len();
                    let entry = env
                        .vals
                        .entry(rv.clone())
                        .or_insert_with(|| vec![BV::Hold; width]);
                    for (i, b) in v.into_iter().enumerate() {
                        entry[i] = BV::Load(b);
                    }
                    env.blocking.insert(rv);
                }
                env.done = B::C1;
            }
            Stmt::Break(loc) | Stmt::Continue(loc) => {
                let kw = if matches!(s, Stmt::Break(_)) {
                    "break"
                } else {
                    "continue"
                };
                if self.loops.is_empty() {
                    self.cx.diags.push(
                        Diag::error("HDL-E05", *loc, format!("'{kw}' outside a loop"))
                            .with_objects(vec![kw.to_string()]),
                    );
                    return;
                }
                if kw == "break" {
                    env.brk = B::C1;
                } else {
                    env.cont = B::C1;
                }
            }
            Stmt::Call(f, args, loc) => {
                let mut en = Some((&mut *env, mode));
                self.user_call(f, args, 1, &mut en, loc, true);
            }
            Stmt::While(c, body, loc) => {
                let what = "'while' loop";
                self.unroll(what, loc, body, env, mode, true, &mut |s, e, _| {
                    s.loop_test(what, c, e, mode, loc)
                });
            }
            Stmt::DoWhile(body, c, loc) => {
                let what = "'do-while' loop";
                self.unroll(what, loc, body, env, mode, true, &mut |s, e, n| {
                    if n == 0 {
                        Some(true)
                    } else {
                        s.loop_test(what, c, e, mode, loc)
                    }
                });
            }
            Stmt::Repeat(c, body, loc) => {
                let what = "'repeat' loop";
                // the count is evaluated once, before the first pass
                let count = {
                    let mut le = Some(LiveEnv {
                        env: &*env,
                        mode,
                        memo: HashMap::new(),
                    });
                    self.const_eval_in(c, &mut le)
                };
                let Some(count) = count else {
                    self.cx.diags.push(
                        Diag::error(
                            "HDL-E05",
                            *loc,
                            "'repeat' loop count depends on a signal: it must be constant",
                        )
                        .with_objects(vec!["repeat".to_string()]),
                    );
                    return;
                };
                self.unroll(what, loc, body, env, mode, false, &mut |_, _, n| {
                    Some((n as i128) < count)
                });
            }
            Stmt::Forever(body, loc) => {
                let what = "'forever' loop";
                self.unroll(what, loc, body, env, mode, true, &mut |s, e, n| {
                    if n == 0 || (e.brk == B::C0 && e.done == B::C0) {
                        return Some(true);
                    }
                    s.cx.diags.push(
                        Diag::error(
                            "HDL-E05",
                            *loc,
                            "'forever' loop must leave by 'break' or 'return' on every path (its exit depends on a signal)",
                        )
                        .with_objects(vec!["forever".to_string()]),
                    );
                    None
                });
            }
            Stmt::Assign(blocking, lhs, rhs, loc) => {
                if let Some(words) = self.memory_words(lhs, rhs) {
                    // whole-memory assignment: one assignment per word
                    for (wl, wr) in words {
                        self.exec(&Stmt::Assign(*blocking, wl, wr, *loc), env, mode);
                    }
                    return;
                }
                let expanded = self.with_target(lhs, rhs);
                let rhs = expanded.as_ref().unwrap_or(rhs);
                let tg = {
                    let mut e = Some((&mut *env, mode));
                    self.targets(lhs, &mut e)
                };
                let Some(tg) = tg else { return };
                if tg
                    .iter()
                    .flatten()
                    .any(|(v, _, _)| self.consts.contains_key(v))
                {
                    self.err(
                        "HDL-E05",
                        loc,
                        "assignment to a loop variable inside the loop body",
                    );
                    return;
                }
                let w = tg.len().max(self.self_width(rhs));
                let v = {
                    let mut e = Some((&mut *env, mode));
                    self.ex(rhs, w, &mut e)
                };
                self.write_targets(tg, v, *blocking, env, loc);
            }
            Stmt::If(c, t, e) => {
                let l = *c.loc();
                let cw = self.self_width(c);
                let cv = {
                    let mut en = Some((&mut *env, mode));
                    self.ex(c, cw, &mut en)
                };
                let cb = self.any(&cv, &l);
                match cb {
                    B::C1 => self.exec(t, env, mode),
                    B::C0 => {
                        if let Some(e) = e {
                            self.exec(e, env, mode)
                        }
                    }
                    _ => {
                        let mut te = env.clone();
                        self.exec(t, &mut te, mode);
                        let mut ee = env.clone();
                        if let Some(e) = e {
                            self.exec(e, &mut ee, mode);
                        }
                        self.join(cb, te, ee, env, &l);
                    }
                }
            }
            Stmt::Case(kind, sel, items, loc) => {
                let sw = self.self_width(sel).max(
                    items
                        .iter()
                        .flat_map(|i| i.labels.iter())
                        .map(|x| self.self_width(x))
                        .max()
                        .unwrap_or(1),
                );
                let sv = {
                    let mut en = Some((&mut *env, mode));
                    self.ex(sel, sw, &mut en)
                };
                // conditions in order; build the if-else chain from the end
                let mut conds = Vec::new();
                let mut default: Option<&Stmt> = None;
                for it in items {
                    if it.labels.is_empty() {
                        default = Some(&it.body);
                        continue;
                    }
                    let mut hits = Vec::new();
                    for lab in &it.labels {
                        let h = self.case_match(*kind, &sv, lab, sw, env, mode);
                        hits.push(h);
                    }
                    let c = self.any(&hits, loc);
                    conds.push((c, &it.body));
                }
                // fold: first matching item wins
                let mut acc = env.clone();
                if let Some(d) = default {
                    self.exec(d, &mut acc, mode);
                }
                for (c, body) in conds.into_iter().rev() {
                    match c {
                        B::C0 => {}
                        B::C1 => {
                            let mut te = env.clone();
                            self.exec(body, &mut te, mode);
                            acc = te;
                        }
                        _ => {
                            let mut te = env.clone();
                            self.exec(body, &mut te, mode);
                            let mut out = env.clone();
                            self.join(c, te, acc, &mut out, loc);
                            acc = out;
                        }
                    }
                }
                *env = acc;
            }
            Stmt::For(init, cond, step, body, loc) => {
                let (Stmt::Assign(_, Expr::Id(var, _), iv, _), Stmt::Assign(_, _, sv, _)) =
                    (&**init, &**step)
                else {
                    self.err(
                        "HDL-E02",
                        loc,
                        "for loop must initialise and step one variable",
                    );
                    return;
                };
                let Some(mut i) = self.const_eval(iv) else {
                    self.err("HDL-E05", loc, "for loop start must be constant");
                    return;
                };
                let key = self.scoped(var);
                let saved = self.consts.get(&key).copied();
                self.unroll("for loop", loc, body, env, mode, false, &mut |s, e, n| {
                    if n > 0 {
                        s.consts.insert(key.clone(), (i, 32));
                        i = s.const_eval(sv)?;
                    }
                    s.consts.insert(key.clone(), (i, 32));
                    let mut le = Some(LiveEnv {
                        env: e,
                        mode,
                        memo: HashMap::new(),
                    });
                    match s.const_eval_in(cond, &mut le) {
                        Some(v) => Some(v != 0),
                        None => {
                            s.err(
                                "HDL-E05",
                                loc,
                                "for loop condition must be constant per iteration",
                            );
                            None
                        }
                    }
                });
                match saved {
                    Some(v) => {
                        self.consts.insert(key, v);
                    }
                    None => {
                        self.consts.remove(&key);
                    }
                }
            }
        }
    }

    fn case_match(
        &mut self,
        kind: CaseKind,
        sv: &[B],
        lab: &Expr,
        w: usize,
        env: &mut Env,
        mode: Mode,
    ) -> B {
        let l = *lab.loc();
        if let Expr::Num { bits, .. } = lab
            && kind != CaseKind::Case
        {
            // wildcard bits z/? (casez) and x (casex) are don't-care
            let mut v = Vec::new();
            for (i, &s) in sv.iter().enumerate().take(w) {
                let b = bits.get(i).copied().unwrap_or(b'0');
                let dc = b == b'z' || (kind == CaseKind::Casex && b == b'x');
                if dc {
                    continue;
                }
                let want = if b == b'1' { B::C1 } else { B::C0 };
                let d = self.xor(s, want, &l);
                v.push(d);
            }
            let any = self.any(&v, &l);
            return self.not(any, &l);
        }
        let lv = {
            let mut en = Some((&mut *env, mode));
            self.ex(lab, w, &mut en)
        };
        self.eq(sv, &lv, &l)
    }

    fn merge(&mut self, c: B, t: BV, e: BV, l: &Loc) -> BV {
        if t == e {
            return t;
        }
        match c {
            B::C1 => return t,
            B::C0 => return e,
            _ => {}
        }
        use BV::*;
        match (t, e) {
            (Hold, Hold) => Hold,
            (Load(a), Hold) => Cond(c, a),
            (Hold, Load(b)) => {
                let nc = self.not(c, l);
                Cond(nc, b)
            }
            (Cond(e1, d1), Hold) => {
                let en = self.and(c, e1, l);
                Cond(en, d1)
            }
            (Hold, Cond(e2, d2)) => {
                let nc = self.not(c, l);
                let en = self.and(nc, e2, l);
                Cond(en, d2)
            }
            (Load(a), Load(b)) => Load(self.mux(c, b, a, l)),
            (Cond(e1, d1), Load(b)) => {
                let nc = self.not(c, l);
                let en = self.or(nc, e1, l);
                Cond(en, self.mux(c, b, d1, l))
            }
            (Load(a), Cond(e2, d2)) => {
                let en = self.or(c, e2, l);
                Cond(en, self.mux(c, d2, a, l))
            }
            (Cond(e1, d1), Cond(e2, d2)) => {
                let en = self.mux(c, e2, e1, l);
                Cond(en, self.mux(c, d2, d1, l))
            }
        }
    }

    fn join(&mut self, c: B, t: Env, e: Env, out: &mut Env, l: &Loc) {
        let mut keys: Vec<String> = t.vals.keys().chain(e.vals.keys()).cloned().collect();
        keys.sort();
        keys.dedup();
        for k in keys {
            let width = self.vars[&k].width;
            let base = out
                .vals
                .get(&k)
                .cloned()
                .unwrap_or_else(|| vec![BV::Hold; width]);
            let tv = t.vals.get(&k).cloned().unwrap_or_else(|| base.clone());
            let ev = e.vals.get(&k).cloned().unwrap_or_else(|| base.clone());
            let merged: Vec<BV> = (0..width).map(|i| self.merge(c, tv[i], ev[i], l)).collect();
            out.vals.insert(k.clone(), merged);
        }
        out.blocking.extend(t.blocking);
        out.blocking.extend(e.blocking);
        out.done = self.mux(c, e.done, t.done, l);
        out.brk = self.mux(c, e.brk, t.brk, l);
        out.cont = self.mux(c, e.cont, t.cont, l);
    }

    fn first_target(s: &Stmt) -> Option<&Expr> {
        match s {
            Stmt::Assign(_, l, _, _) => Some(l),
            Stmt::Block(_, v) => v.iter().find_map(Self::first_target),
            Stmt::If(_, t, e) => {
                Self::first_target(t).or_else(|| e.as_deref().and_then(Self::first_target))
            }
            Stmt::Case(_, _, items, _) => items.iter().find_map(|i| Self::first_target(&i.body)),
            Stmt::For(_, _, _, b, _)
            | Stmt::While(_, b, _)
            | Stmt::DoWhile(b, _, _)
            | Stmt::Repeat(_, b, _)
            | Stmt::Forever(b, _) => Self::first_target(b),
            Stmt::Null
            | Stmt::Decl(_)
            | Stmt::Return(..)
            | Stmt::Break(_)
            | Stmt::Continue(_)
            | Stmt::Call(..) => None,
        }
    }

    fn always(&mut self, a: &'a Always) {
        let label = match &a.body {
            Stmt::Block(Some(l), _) => Some(l.clone()),
            _ => None,
        };
        let owner = label
            .map(|l| self.scoped(&l))
            .or_else(|| {
                Self::first_target(&a.body)
                    .and_then(|e| e.root())
                    .map(|r| self.scoped(r))
            })
            .unwrap_or_default();
        self.set_owner(&owner);
        let edges: Vec<(Edge, &Expr)> = match &a.sens {
            Sens::List(v) if v.iter().any(|(e, _)| *e != Edge::Any) => {
                v.iter().map(|(e, x)| (*e, x)).collect()
            }
            _ => Vec::new(),
        };
        if edges.is_empty() {
            if a.kind == AlwaysKind::Ff {
                self.err(
                    "HDL-E05",
                    &a.loc,
                    "always_ff needs an edge-triggered event control",
                );
                return;
            }
            self.comb_block(a);
        } else {
            if edges.iter().any(|(e, _)| *e == Edge::Any) {
                self.warn(
                    "HDL-W07",
                    &a.loc,
                    "mixed edge and level sensitivity list; level signals ignored",
                    vec![],
                );
            }
            let edges: Vec<(Edge, &Expr)> =
                edges.into_iter().filter(|(e, _)| *e != Edge::Any).collect();
            self.seq_block(a, &edges);
        }
    }

    fn comb_block(&mut self, a: &Always) {
        let mut env = Env::default();
        self.exec(&a.body, &mut env, Mode::Comb);
        let names: Vec<String> = env.vals.keys().cloned().collect();
        for var in names {
            let own = self.var_bits(&var);
            let bits = env.vals[&var].clone();
            let mut latched = false;
            for (i, bv) in bits.iter().enumerate() {
                match *bv {
                    BV::Hold => {}
                    BV::Load(b) => self.alias(own[i], b, &a.loc),
                    BV::Cond(en, d) => {
                        latched = true;
                        let name = self.bit_name(&var, i);
                        self.flop_like(
                            "q3_latch",
                            &name,
                            &[("G", en), ("D", d), ("Q", own[i])],
                            &a.loc,
                        );
                    }
                }
            }
            if latched && a.kind != AlwaysKind::Latch {
                self.warn(
                    "HDL-W03",
                    &a.loc,
                    format!("latch inferred for '{var}' (not assigned on every path)"),
                    vec![var.clone()],
                );
            }
        }
    }

    fn bit_name(&self, var: &str, pos: usize) -> String {
        let v = &self.vars[var];
        match v.pos_to_index(pos) {
            Some(i) => format!("{var}[{i}]"),
            None => var.to_string(),
        }
    }

    fn flop_like(&mut self, ty: &str, name: &str, pins: &[(&str, B)], loc: &Loc) {
        let conns = pins
            .iter()
            .map(|(p, b)| nl::Conn {
                pin: p.to_string().into(),
                expr: Some(self.bit_expr(*b)),
                loc: *loc,
            })
            .collect();
        self.out.instances.push(nl::Instance {
            type_name: ty.to_string().into(),
            name: name.to_string().into(),
            array: None,
            params: vec![],
            conns,
            loc: *loc,
        });
    }

    /// Recognise `sig`, `!sig`, `~sig`, `sig == 0/1`, `sig != 0/1` on an edge signal.
    /// Returns (signal index in `edges`, condition true when signal is high).
    fn async_test(&mut self, c: &Expr, edges: &[(Edge, &Expr)]) -> Option<(usize, bool)> {
        fn same(a: &Expr, b: &Expr) -> bool {
            match (a, b) {
                (Expr::Id(x, _), Expr::Id(y, _)) => x == y,
                (Expr::Index(x, i, _), Expr::Index(y, j, _)) => same(x, y) && same(i, j),
                (Expr::Num { bits: x, .. }, Expr::Num { bits: y, .. }) => x == y,
                _ => false,
            }
        }
        let find = |e: &Expr| edges.iter().position(|(_, x)| same(x, e));
        match c {
            Expr::Unary("!" | "~", x, _) => find(x).map(|i| (i, false)),
            Expr::Binary(op @ ("==" | "!=" | "===" | "!=="), x, k, _) => {
                let i = find(x)?;
                let v = self.const_eval(k)?;
                let high = (v != 0) ^ op.starts_with('!');
                Some((i, high))
            }
            x => find(x).map(|i| (i, true)),
        }
    }

    fn seq_block(&mut self, a: &Always, edges: &[(Edge, &Expr)]) {
        // peel async controls: if (rst) ... else if (set) ... else <sync>
        let mut asyncs: Vec<(usize, bool, &Stmt)> = Vec::new();
        let mut body = &a.body;
        loop {
            let inner = match body {
                Stmt::Block(_, v) if v.len() == 1 => &v[0],
                s => s,
            };
            match inner {
                Stmt::If(c, t, e) if edges.len() > asyncs.len() + 1 => {
                    match self.async_test(c, edges) {
                        Some((i, high)) if !asyncs.iter().any(|x| x.0 == i) => {
                            let (edge, sig) = edges[i];
                            if (edge == Edge::Pos) != high {
                                self.warn("HDL-W08", c.loc(), format!("async control '{}' tested at the opposite level of its edge", sig.root().unwrap_or("?")), vec![]);
                            }
                            asyncs.push((i, high, t));
                            match e {
                                Some(e) => body = e,
                                None => {
                                    body = &STMT_NULL;
                                    break;
                                }
                            }
                        }
                        _ => break,
                    }
                }
                _ => break,
            }
        }
        let clocks: Vec<usize> = (0..edges.len())
            .filter(|i| !asyncs.iter().any(|x| x.0 == *i))
            .collect();
        if clocks.len() != 1 {
            self.err(
                "HDL-E05",
                &a.loc,
                format!(
                    "cannot identify the clock of this always block ({} candidate edges)",
                    clocks.len()
                ),
            );
            return;
        }
        let (cedge, cexpr) = edges[clocks[0]];
        let mut none: Option<(&mut Env, Mode)> = None;
        let ck = self.ex(cexpr, 1, &mut none)[0];
        // async values per (var, pos): list of (active-low control net, value)
        let mut async_vals: BTreeMap<(String, usize), Vec<(B, B)>> = BTreeMap::new();
        for (i, high, st) in &asyncs {
            let mut env = Env::default();
            self.exec(st, &mut env, Mode::Seq);
            let mut none: Option<(&mut Env, Mode)> = None;
            let sig = self.ex(edges[*i].1, 1, &mut none)[0];
            let ctl_low = if *high { self.not(sig, &a.loc) } else { sig };
            for (var, bits) in &env.vals {
                for (p, bv) in bits.iter().enumerate() {
                    let v = match *bv {
                        BV::Hold => continue,
                        BV::Load(b) => b,
                        BV::Cond(_, d) => d,
                    };
                    if !matches!(v, B::C0 | B::C1) {
                        self.warn("HDL-W02", &a.loc, format!("asynchronous load of a non-constant value into '{var}'; modelled as reset"), vec![var.clone()]);
                    }
                    async_vals
                        .entry((var.clone(), p))
                        .or_default()
                        .push((ctl_low, v));
                }
            }
        }
        let mut env = Env::default();
        self.exec(body, &mut env, Mode::Seq);
        // union of variables
        let mut vars: Vec<String> = env.vals.keys().cloned().collect();
        for (v, _) in async_vals.keys() {
            vars.push(v.clone());
        }
        vars.sort();
        vars.dedup();
        for var in vars {
            let own = self.var_bits(&var);
            let width = own.len();
            let sync = env
                .vals
                .get(&var)
                .cloned()
                .unwrap_or_else(|| vec![BV::Hold; width]);
            for p in 0..width {
                let av = async_vals
                    .get(&(var.clone(), p))
                    .cloned()
                    .unwrap_or_default();
                if sync[p] == BV::Hold && av.is_empty() {
                    continue;
                }
                let (d, en) = match sync[p] {
                    BV::Hold => (own[p], None),
                    BV::Load(b) => (b, None),
                    BV::Cond(e, d) => (d, Some(e)),
                };
                let mut rn = B::C1;
                let mut sn = B::C1;
                for (ctl, v) in &av {
                    if *v == B::C1 {
                        sn = self.and(sn, *ctl, &a.loc);
                    } else {
                        rn = self.and(rn, *ctl, &a.loc);
                    }
                }
                let neg = cedge == Edge::Neg;
                let has_r = rn != B::C1;
                let has_s = sn != B::C1;
                let has_e = en.is_some();
                let ty = format!(
                    "q3_dff{}{}{}{}",
                    if neg { "n" } else { "" },
                    if has_r { "r" } else { "" },
                    if has_s { "s" } else { "" },
                    if has_e { "e" } else { "" }
                );
                let mut pins: Vec<(&str, B)> = vec![(if neg { "CKN" } else { "CK" }, ck), ("D", d)];
                if let Some(e) = en {
                    pins.push(("E", e));
                }
                if has_r {
                    pins.push(("RN", rn));
                }
                if has_s {
                    pins.push(("SN", sn));
                }
                pins.push(("Q", own[p]));
                let name = self.bit_name(&var, p);
                self.flop_like(&ty, &name, &pins, &a.loc);
            }
        }
    }

    // ------------------------------------------------------------ instances
    fn instance(&mut self, inst: &'a Inst) {
        let l = inst.loc;
        let iname = self.scoped(&inst.name);
        self.set_owner(&iname);
        // parameters
        let mut named = Vec::new();
        let mut positional = Vec::new();
        for (n, e) in &inst.params {
            let v = match self.const_eval(e) {
                Some(v) => v,
                None => {
                    self.err(
                        "HDL-E05",
                        e.loc(),
                        "instance parameter values must be constant",
                    );
                    continue;
                }
            };
            match n {
                Some(n) => named.push((n.clone(), v)),
                None => positional.push(v),
            }
        }
        let rtl_child = self.cx.rtl.get(&inst.type_name).copied();
        let mut ports_of_child: Option<Vec<PortInfo>> = None;
        let mut type_name = inst.type_name.clone();
        if let Some(child) = rtl_child {
            let header: Vec<&ParamDecl> = child
                .params
                .iter()
                .filter(|p| !p.local)
                .chain(child.items.iter().filter_map(|i| {
                    if let Item::Param(p) = i {
                        (!p.local).then_some(p)
                    } else {
                        None
                    }
                }))
                .collect();
            for (k, v) in positional.iter().enumerate() {
                match header.get(k) {
                    Some(p) => named.push((p.name.clone(), *v)),
                    None => self.err(
                        "HDL-E05",
                        &l,
                        format!("too many parameter values for '{}'", inst.type_name),
                    ),
                }
            }
            match self.cx.lower_module(&inst.type_name, &named, &l) {
                Some((spec, ports)) => {
                    type_name = spec;
                    ports_of_child = Some(ports);
                }
                None => return,
            }
        } else if !positional.is_empty() {
            self.err(
                "HDL-E05",
                &l,
                format!("positional parameters on non-RTL cell '{}'", inst.type_name),
            );
        }
        let array = match &inst.array {
            Some(r) => match (self.const_eval(&r.0), self.const_eval(&r.1)) {
                (Some(a), Some(b)) => Some(nl::Range {
                    msb: a as i64,
                    lsb: b as i64,
                }),
                _ => {
                    self.err("HDL-E05", &l, "instance array bounds must be constant");
                    return;
                }
            },
            None => None,
        };
        let count = array.map(|r| r.width()).unwrap_or(1);
        // port order for positional connections
        let order: Option<Vec<String>> = match &ports_of_child {
            Some(p) => Some(p.iter().map(|x| x.name.clone()).collect()),
            None => (self.cx.ext)(&inst.type_name),
        };
        // an interface port `.s(b)` connects every expanded port `s.sig` to `b.sig`
        let mut expanded: Vec<(Option<String>, Option<Expr>, Loc)> = Vec::new();
        for (pin, e, cl) in &inst.conns {
            if let (Some(pn), Some(ex), Some(ps)) = (pin, e, &ports_of_child)
                && !ps.iter().any(|p| &p.name == pn)
            {
                let pfx = format!("{pn}.");
                let subs: Vec<&PortInfo> = ps.iter().filter(|p| p.name.starts_with(&pfx)).collect();
                if !subs.is_empty() {
                    // `.s(b.mp)` names a modport of instance `b`: connect to `b`
                    let base = match ex {
                        Expr::Member(b, mp, _)
                            if matches!(&**b, Expr::Id(..))
                                && self.iface_flat(ex).is_none()
                                && !mp.is_empty() =>
                        {
                            (**b).clone()
                        }
                        _ => ex.clone(),
                    };
                    for sp in subs {
                        let sig = sp.name[pfx.len()..].to_string();
                        let m = Expr::Member(Box::new(base.clone()), sig, *cl);
                        let flat = self.iface_flat(&m).unwrap_or(m);
                        expanded.push((Some(sp.name.clone()), Some(flat), *cl));
                    }
                    continue;
                }
            }
            expanded.push((pin.clone(), e.clone(), *cl));
        }
        let mut conns = Vec::new();
        for (k, (pin, e, cl)) in expanded.iter().enumerate() {
            let pin = match pin {
                Some(p) => p.clone(),
                None => match order.as_ref().and_then(|o| o.get(k)) {
                    Some(p) => p.clone(),
                    None => {
                        self.err(
                            "HDL-E06",
                            cl,
                            format!(
                                "positional connection {} of '{}' cannot be mapped to a port",
                                k + 1,
                                inst.name
                            ),
                        );
                        continue;
                    }
                },
            };
            let pinfo = ports_of_child
                .as_ref()
                .and_then(|ps| ps.iter().find(|p| p.name == pin).cloned());
            // an array port: connected word by word
            if let Some(pi) = pinfo.as_ref().filter(|p| !p.dims.is_empty()) {
                self.array_conn(&inst.name, pi, e.as_ref(), *cl, count, &mut conns);
                continue;
            }
            let Some(e) = e else {
                conns.push(nl::Conn {
                    pin: pin.into(),
                    expr: None,
                    loc: *cl,
                });
                continue;
            };
            if ports_of_child.is_some() && pinfo.is_none() {
                self.err(
                    "NET-E04",
                    cl,
                    format!("module '{}' has no port '{pin}'", inst.type_name),
                );
                continue;
            }
            let is_out = pinfo
                .as_ref()
                .map(|p| p.dir != Dir::Input)
                .unwrap_or_else(|| self.is_lvalue_like(e));
            let want = pinfo.as_ref().map(|p| p.width * count);
            let bits = if is_out && self.is_lvalue_like(e) {
                let mut none: Option<(&mut Env, Mode)> = None;
                let Some(tg) = self.targets(e, &mut none) else {
                    continue;
                };
                let mut v: Vec<B> = tg
                    .into_iter()
                    .map(|alts| {
                        alts.first()
                            .map(|(var, p, _)| self.var_bits(var)[*p])
                            .unwrap_or(B::C0)
                    })
                    .collect();
                if let Some(w) = want {
                    while v.len() < w {
                        let n = self.fresh_net();
                        v.push(n);
                    }
                    v.truncate(w);
                }
                v
            } else {
                if is_out && pinfo.is_some() {
                    self.err(
                        "HDL-E05",
                        cl,
                        format!(
                            "output port '{pin}' of '{}' is connected to an expression",
                            inst.name
                        ),
                    );
                    continue;
                }
                let w = want.unwrap_or_else(|| self.self_width(e));
                let mut none: Option<(&mut Env, Mode)> = None;
                self.ex(e, w, &mut none)
            };
            conns.push(nl::Conn {
                pin: pin.into(),
                expr: Some(self.bits_expr(&bits)),
                loc: *cl,
            });
        }
        self.out.instances.push(nl::Instance {
            type_name: type_name.into(),
            name: iname.into(),
            array,
            params: if rtl_child.is_some() {
                vec![]
            } else {
                named.into_iter().map(|(n, v)| (n, v as i64)).collect()
            },
            conns,
            loc: l,
        });
    }

    /// Connect array port `pi` of instance `iname` to `e`: one connection
    /// per word (`d[i][j]`), the actual an array of the same shape (HDL-E05
    /// otherwise), its words taken from the left bound of each dimension.
    fn array_conn(
        &mut self,
        iname: &str,
        pi: &PortInfo,
        e: Option<&Expr>,
        cl: Loc,
        count: usize,
        conns: &mut Vec<nl::Conn>,
    ) {
        let words = elem_names(&pi.name, &pi.dims);
        let Some(e) = e else {
            for w in words {
                conns.push(nl::Conn {
                    pin: w.into(),
                    expr: None,
                    loc: cl,
                });
            }
            return;
        };
        if count > 1 {
            self.err(
                "HDL-E02",
                &cl,
                format!(
                    "unpacked array port '{}' on instance array '{iname}'",
                    pi.name
                ),
            );
            return;
        }
        let shape = self.arr_shape(e);
        let Some(shape) = shape.filter(|s| same_shape(s, &pi.dims)) else {
            self.cx.diags.push(
                Diag::error(
                    "HDL-E05",
                    cl,
                    format!(
                        "port '{}' of '{iname}' is an unpacked array {}: its connection must be an array of the same shape",
                        pi.name,
                        shape_text(&pi.dims)
                    ),
                )
                .with_objects(vec![iname.to_string(), pi.name.clone()]),
            );
            return;
        };
        let is_out = pi.dir != Dir::Input;
        if is_out && !self.is_lvalue_like(e) {
            self.err(
                "HDL-E05",
                &cl,
                format!(
                    "output port '{}' of '{iname}' is connected to an expression",
                    pi.name
                ),
            );
            return;
        }
        for (w, x) in words.into_iter().zip(elem_exprs(e, &shape)) {
            let mut none: Option<(&mut Env, Mode)> = None;
            let bits = if is_out {
                let Some(tg) = self.targets(&x, &mut none) else {
                    continue;
                };
                let mut v: Vec<B> = tg
                    .into_iter()
                    .map(|alts| {
                        alts.first()
                            .map(|(var, p, _)| self.var_bits(var)[*p])
                            .unwrap_or(B::C0)
                    })
                    .collect();
                while v.len() < pi.width {
                    let n = self.fresh_net();
                    v.push(n);
                }
                v.truncate(pi.width);
                v
            } else {
                self.ex(&x, pi.width, &mut none)
            };
            conns.push(nl::Conn {
                pin: w.into(),
                expr: Some(self.bits_expr(&bits)),
                loc: cl,
            });
        }
    }

    fn is_lvalue_like(&self, e: &Expr) -> bool {
        match e {
            Expr::Id(..) | Expr::Index(..) | Expr::Range(..) | Expr::Part(..) => {
                e.root().is_some_and(|r| self.resolve(r).is_some())
            }
            Expr::Concat(v, _) => v.iter().all(|x| self.is_lvalue_like(x)),
            _ => false,
        }
    }
}

static STMT_NULL: Stmt = Stmt::Null;

fn add_e(a: Expr, b: Expr, l: &Loc) -> Expr {
    Expr::Binary("+", Box::new(a), Box::new(b), *l)
}

fn sub_e(a: Expr, b: Expr, l: &Loc) -> Expr {
    Expr::Binary("-", Box::new(a), Box::new(b), *l)
}

/// Does module `m` drive signal `sig` of its generic interface port `port`:
/// by assigning `port.sig`, or by passing the interface (or the signal) to a
/// child port that drives it?
fn iface_sig_driven(cx: &Ctx, m: &RtlModule, port: &str, sig: &str, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    fn is_sig(e: &Expr, port: &str, sig: &str) -> bool {
        match e {
            Expr::Member(b, f, _) => f == sig && matches!(&**b, Expr::Id(n, _) if n == port),
            Expr::Index(b, ..) | Expr::Range(b, ..) | Expr::Part(b, ..) => is_sig(b, port, sig),
            Expr::Concat(v, _) => v.iter().any(|x| is_sig(x, port, sig)),
            _ => false,
        }
    }
    fn stmt(s: &Stmt, port: &str, sig: &str) -> bool {
        match s {
            Stmt::Block(_, v) => v.iter().any(|x| stmt(x, port, sig)),
            Stmt::If(_, a, b) => {
                stmt(a, port, sig) || b.as_ref().is_some_and(|b| stmt(b, port, sig))
            }
            Stmt::Case(_, _, items, _) => items.iter().any(|i| stmt(&i.body, port, sig)),
            Stmt::Assign(_, l, _, _) => is_sig(l, port, sig),
            Stmt::For(a, _, b, c, _) => [a, b, c].iter().any(|x| stmt(x, port, sig)),
            Stmt::While(_, b, _)
            | Stmt::DoWhile(b, _, _)
            | Stmt::Repeat(_, b, _)
            | Stmt::Forever(b, _) => stmt(b, port, sig),
            // a task may drive the signal through an output argument
            Stmt::Call(_, args, _) => args.iter().any(|a| is_sig(a, port, sig)),
            Stmt::Null | Stmt::Decl(_) | Stmt::Return(..) | Stmt::Break(_) | Stmt::Continue(_) => {
                false
            }
        }
    }
    fn child_port<'m>(c: &'m RtlModule, pin: &Option<String>, k: usize) -> Option<&'m VarDecl> {
        let name = match pin {
            Some(p) => p.as_str(),
            None => c.port_order.get(k)?.as_str(),
        };
        c.items.iter().find_map(|i| match i {
            Item::Var(v) if v.name == name && v.dir.is_some() => Some(v),
            _ => None,
        })
    }
    fn items(cx: &Ctx, its: &[Item], port: &str, sig: &str, depth: usize) -> bool {
        its.iter().any(|it| match it {
            Item::Assign(l, _, _) => is_sig(l, port, sig),
            Item::Always(a) => stmt(&a.body, port, sig),
            Item::GenFor { items: v, .. } | Item::GenBlock { items: v, .. } => {
                items(cx, v, port, sig, depth)
            }
            Item::GenIf {
                then_items,
                else_items,
                ..
            } => items(cx, then_items, port, sig, depth) || items(cx, else_items, port, sig, depth),
            Item::GenCase { items: v, .. } => {
                v.iter().any(|i| items(cx, &i.items, port, sig, depth))
            }
            Item::Inst(inst) => {
                let Some(c) = cx.rtl.get(&inst.type_name) else {
                    return false;
                };
                inst.conns.iter().enumerate().any(|(k, (pin, e, _))| {
                    let Some(e) = e else { return false };
                    let Some(cp) = child_port(c, pin, k) else {
                        return false;
                    };
                    if is_sig(e, port, sig) {
                        return matches!(cp.dir, Some(Dir::Output | Dir::Inout));
                    }
                    // the whole interface `.p(port)` / `.p(port.mp)`
                    let whole = match e {
                        Expr::Id(n, _) => n == port,
                        Expr::Member(b, _, _) => matches!(&**b, Expr::Id(n, _) if n == port),
                        _ => false,
                    };
                    if !whole {
                        return false;
                    }
                    match &cp.ty {
                        Some(TypeSpec::Named(n, _, _)) => match n.split_once('.') {
                            Some((i, mp)) => cx.ifaces.get(i).is_some_and(|ifc| {
                                ifc.modports.iter().any(|(m, sigs)| {
                                    m == mp
                                        && sigs.iter().any(|(d, s)| {
                                            s == sig && matches!(d, Dir::Output | Dir::Inout)
                                        })
                                })
                            }),
                            None => iface_sig_driven(cx, c, &cp.name, sig, depth + 1),
                        },
                        _ => false,
                    }
                })
            }
            _ => false,
        })
    }
    items(cx, &m.items, port, sig, depth)
}
