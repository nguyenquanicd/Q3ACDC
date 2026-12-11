//! Elaboration: netlist AST + Liberty + primitives -> S-IR.
//! Policy (spec P0-PRD-06): names kept verbatim, hierarchy kept in names, nothing removed or merged
//! except true electrical aliases (`assign a = b;`, port connections), whose names are all retained.

use crate::checks;
use crate::model::*;
use q3acdc_base::UnionFind;
use q3acdc_base::{FastMap as HashMap, FastSet as HashSet};
use q3acdc_netlist::{
    Dir, Expr, LExpr, LibCell, LibKind, Library, Module, NO_ID, PrimKind, Range, Sel, SourceFile,
    primitive,
};
use q3acdc_sdc::SyncCellDecl;
use q3acdc_text::{Diag, Loc, LocTable};

pub struct ElabInput<'a> {
    pub files: &'a [SourceFile],
    pub lib: &'a Library,
    pub top: &'a str,
    pub blackboxes: &'a [String],
    pub sync_cells: &'a [SyncCellDecl],
    /// Block models: an instance of `model.module` becomes the model's
    /// interface logic (see `blockmodel`), in place of any definition.
    pub models: &'a [crate::blockmodel::BlockModel],
    /// Declared pin directions of blackbox modules (module, port base name,
    /// is output), e.g. from an Accellera CDC abstraction: these pins keep
    /// their role instead of the "no other driver" guess.
    pub bb_dirs: &'a [(String, String, bool)],
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Bit {
    Net(u32),
    Const(bool),
}

/// A list of bits; a single bit (by far the usual case) is stored inline,
/// without a heap allocation.
#[derive(Clone, Debug)]
enum Small<T> {
    One(T),
    Many(Vec<T>),
}

impl<T> std::ops::Deref for Small<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match self {
            Small::One(b) => std::slice::from_ref(b),
            Small::Many(v) => v,
        }
    }
}

impl<T> From<Vec<T>> for Small<T> {
    fn from(mut v: Vec<T>) -> Small<T> {
        if v.len() == 1 {
            Small::One(v.pop().unwrap())
        } else {
            Small::Many(v)
        }
    }
}

/// The net bits of a symbol as expression bits.
fn net_bits(s: &Small<u32>) -> Small<Bit> {
    match s {
        Small::One(n) => Small::One(Bit::Net(*n)),
        Small::Many(v) => Small::Many(v.iter().map(|&n| Bit::Net(n)).collect()),
    }
}

/// One connection: (pin, bits, location).
type Conn<'i> = (&'i str, Option<Small<Bit>>, &'i Loc);

/// Width of a port of module `m` (its port or net declaration range).
fn port_width(m: &Module, pin: &str) -> usize {
    m.ports
        .iter()
        .find(|p| p.name == pin)
        .and_then(|p| p.range)
        .or_else(|| m.nets.iter().find(|n| n.name == pin).and_then(|n| n.range))
        .map(|r| r.width())
        .unwrap_or(1)
}

struct Sym {
    range: Option<Range>,
    bits: Small<u32>,
}

/// A module's symbol table: a compact name -> index map over a symbol list,
/// so the large hash table holds small entries.
struct Syms {
    map: HashMap<q3acdc_text::IStr, u32>,
    v: Vec<Sym>,
    /// For a streamed top module, whose references carry name ids local to
    /// each batch: per id, `NONE` until first used in the batch, then the
    /// symbol's index in `v`, or `IMPLICIT | net` for an implicit net.
    by_id: Option<Vec<u32>>,
    /// Implicit nets of a streamed top module (kept out of `map` and `v`).
    implicit: NetIndex,
}

/// The distinct pin layouts (cell type and pin tags), numbered in order of
/// first use.
#[derive(Default)]
struct Layouts {
    list: Vec<PinLayout>,
    /// Hash of (type, tags) -> layouts with that hash.
    ids: HashMap<u64, Vec<u32>>,
}

impl Layouts {
    fn intern(&mut self, ty: u32, tags: &[u32]) -> u32 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (ty, tags).hash(&mut h);
        let v = self.ids.entry(h.finish()).or_default();
        for &id in v.iter() {
            let l = &self.list[id as usize];
            if l.ty.raw() == ty && *l.tags == *tags {
                return id;
            }
        }
        let id = self.list.len() as u32;
        assert!(id < 1 << 31, "too many pin layouts");
        self.list.push(PinLayout {
            ty: crate::names::Sym::from_raw(ty),
            tags: tags.into(),
        });
        v.push(id);
        id
    }
}

/// Raw nets by name, for the implicit nets of a streamed top: an open
/// addressing table of net ids whose keys are the nets' own raw names, so
/// no name is stored twice.
#[derive(Default)]
struct NetIndex {
    /// A power of two, at most half full; `NONE` when empty.
    slots: Vec<u32>,
    len: usize,
}

impl NetIndex {
    fn with_capacity(n: usize) -> NetIndex {
        NetIndex {
            slots: vec![NONE; (n * 2).next_power_of_two().max(16)],
            len: 0,
        }
    }

    fn find(&self, names: &Names, key: &str) -> Option<u32> {
        if self.slots.is_empty() {
            return None;
        }
        let mask = self.slots.len() - 1;
        let mut i = q3acdc_base::intern::hash_name(key) as usize & mask;
        loop {
            let n = self.slots[i];
            if n == NONE {
                return None;
            }
            if names.get(n) == key {
                return Some(n);
            }
            i = (i + 1) & mask;
        }
    }

    /// Add net `n` (absent), keyed by its raw name.
    fn insert(&mut self, names: &Names, n: u32) {
        if (self.len + 1) * 2 > self.slots.len() {
            let cap = (self.slots.len() * 2).max(16);
            let old = std::mem::replace(&mut self.slots, vec![NONE; cap]);
            for m in old.into_iter().filter(|&m| m != NONE) {
                self.place(names, m);
            }
        }
        self.place(names, n);
        self.len += 1;
    }

    fn place(&mut self, names: &Names, n: u32) {
        let mask = self.slots.len() - 1;
        let mut i = q3acdc_base::intern::hash_name(names.get(n)) as usize & mask;
        while self.slots[i] != NONE {
            i = (i + 1) & mask;
        }
        self.slots[i] = n;
    }
}

/// Marks an implicit net in `Syms::by_id`.
const IMPLICIT: u32 = 1 << 31;

impl Syms {
    fn with_capacity(n: usize) -> Syms {
        let mut map: HashMap<q3acdc_text::IStr, u32> = HashMap::default();
        map.reserve(n);
        Syms {
            map,
            v: Vec::with_capacity(n),
            by_id: None,
            implicit: NetIndex::default(),
        }
    }
    fn get(&self, name: &str) -> Option<&Sym> {
        self.map.get(name).map(|&i| &self.v[i as usize])
    }
    /// Insert a name known to be absent.
    fn insert_new(&mut self, name: &str, s: Sym) {
        self.map.insert(name.into(), self.v.len() as u32);
        self.v.push(s);
    }
    /// Insert or replace (as `HashMap::insert`).
    fn insert(&mut self, name: &str, s: Sym) {
        match self.map.get(name) {
            Some(&i) => self.v[i as usize] = s,
            None => {
                self.map.insert(name.into(), self.v.len() as u32);
                self.v.push(s);
            }
        }
    }
}

struct B<'a> {
    inp: &'a ElabInput<'a>,
    modules: HashMap<&'a str, &'a Module>,
    uf: UnionFind,
    /// Per raw net: (internal name, SDC name when different).
    raw_names: Names,
    /// SDC form of a raw net name, only where it differs from the internal name.
    raw_sdc: HashMap<u32, String>,
    raw_loc: LocTable,
    cells: Vec<Cell>,
    cell_locs: LocTable,
    cell_names: Names,
    syms: Interner,
    /// The net of each pin (raw net ids until `finish`); names and roles
    /// are in the cells' layouts.
    pin_nets: Vec<u32>,
    layouts: Layouts,
    /// Reused list of a cell's pin tags.
    tag_buf: Vec<u32>,
    ports: Vec<(String, u32, u32)>,
    inst_pins: Vec<(String, Option<String>, u32)>,
    /// Every instance, as a set bit over `cell_names` indexes (an instance
    /// shares its name with its cell).
    instances: Vec<u64>,
    /// Types of the instances whose type is not that of their own cell (see
    /// `Sir::instance_refs`), by `cell_names` index.
    instance_refs: Vec<(u32, u32)>,
    instance_types: Interner,
    /// The instance being built (`cell_names` index), until it is recorded.
    cur_inst: u32,
    sdc_cells: HashMap<String, String>,
    const_net: [Option<u32>; 2],
    diags: Vec<Diag>,
    stack: Vec<String>,
    warned_types: HashSet<String>,
    /// What each instantiated type name refers to (looked up once per name).
    types: HashMap<q3acdc_text::IStr, TyInfo<'a>>,
    /// Reused buffer for an instance's internal name.
    name_buf: String,
    /// Reused list of a primitive's connected pins.
    prim_nets: Vec<(&'static str, u32)>,
    /// Blackbox pins whose direction was declared (`ElabInput::bb_dirs`).
    fixed_pins: HashSet<usize>,
    /// The top module's instances, taken out of the AST so that each is
    /// freed once elaborated (see [`elaborate_consuming`]).
    top_insts: Option<TopSrc<'a>>,
}

/// Where the top module's instances come from, when not from the AST.
enum TopSrc<'a> {
    /// Moved out of the AST ([`elaborate_consuming`]).
    Owned(Vec<q3acdc_netlist::Instance>),
    /// Parsed while elaborating ([`elaborate_streaming`]): batches in source
    /// order, and the total count.
    Stream(
        &'a mut dyn FnMut() -> Option<Vec<q3acdc_netlist::Instance>>,
        usize,
    ),
}

/// A primitive cell's pins, held in place.
struct PinBuf {
    v: [(Role, &'static str, u32); 8],
    n: usize,
}

impl PinBuf {
    fn new() -> PinBuf {
        PinBuf {
            v: [(Role::In, "", NONE); 8],
            n: 0,
        }
    }
    fn push(&mut self, p: (Role, &'static str, u32)) {
        self.v[self.n] = p;
        self.n += 1;
    }
    fn iter(&self) -> impl Iterator<Item = (Role, &'static str, u32)> + '_ {
        self.v[..self.n].iter().copied()
    }
}

/// The definitions a type name has (several when names collide; the
/// elaborator's precedence picks among them).
#[derive(Clone, Copy)]
struct TyInfo<'a> {
    prim: Option<&'static q3acdc_netlist::PrimDef>,
    model: Option<&'a crate::blockmodel::BlockModel>,
    module: Option<&'a Module>,
}

fn mark_bit(bits: &mut Vec<u64>, i: u32) {
    let w = (i >> 6) as usize;
    if bits.len() <= w {
        bits.resize(w + 1, 0);
    }
    bits[w] |= 1 << (i & 63);
}

/// `a` followed by `b` (cheaper than `format!` on hot paths).
fn cat(a: &str, b: &str) -> String {
    let mut s = String::with_capacity(a.len() + b.len());
    s.push_str(a);
    s.push_str(b);
    s
}

fn bit_name(name: &str, range: &Option<Range>, idx: i64) -> String {
    match range {
        Some(_) => format!("{name}[{idx}]"),
        None => name.to_string(),
    }
}

pub fn elaborate(inp: &ElabInput) -> (Option<Sir>, Vec<Diag>) {
    elaborate_with(inp, None)
}

/// Like [`elaborate`] over `files` (`inp.files` is ignored), but the top
/// module's instances are moved out of the AST and each is dropped as soon
/// as it is elaborated, so the AST shrinks while the S-IR grows: a flat
/// netlist no longer needs both in memory at once. The result is the same
/// as `elaborate`. The files are returned without the top's instances.
pub fn elaborate_consuming(
    inp: &ElabInput,
    mut files: Vec<SourceFile>,
) -> (Option<Sir>, Vec<Diag>, Vec<SourceFile>) {
    // the first definition wins, as in `elaborate`
    let top = files
        .iter_mut()
        .flat_map(|f| f.modules.iter_mut())
        .find(|m| m.name == inp.top)
        .map(|m| std::mem::take(&mut m.instances));
    let (sir, diags) = elaborate_with(
        &ElabInput {
            files: &files,
            ..*inp
        },
        top.map(TopSrc::Owned),
    );
    (sir, diags, files)
}

/// Like [`elaborate`], but the top module's instances (absent from
/// `inp.files`) come from `next`, batch by batch in source order, `count` in
/// all; each is dropped once elaborated. With a streaming parse
/// (`q3acdc_netlist::parse_netlist_stream`) the whole instance list never
/// exists at once. The result is the same as `elaborate` on the full AST.
pub fn elaborate_streaming<'a>(
    inp: &'a ElabInput<'a>,
    next: &'a mut dyn FnMut() -> Option<Vec<q3acdc_netlist::Instance>>,
    count: usize,
) -> (Option<Sir>, Vec<Diag>) {
    elaborate_with(inp, Some(TopSrc::Stream(next, count)))
}

fn elaborate_with<'a>(
    inp: &'a ElabInput<'a>,
    top_insts: Option<TopSrc<'a>>,
) -> (Option<Sir>, Vec<Diag>) {
    let mut b = B {
        inp,
        modules: HashMap::default(),
        uf: UnionFind::new(0),
        raw_names: Names::default(),
        raw_sdc: HashMap::default(),
        raw_loc: LocTable::default(),
        cells: Vec::new(),
        cell_locs: LocTable::default(),
        cell_names: Names::default(),
        syms: Interner::default(),
        pin_nets: Vec::new(),
        layouts: Layouts::default(),
        tag_buf: Vec::new(),
        ports: Vec::new(),
        inst_pins: Vec::new(),
        instances: Vec::new(),
        instance_refs: Vec::new(),
        instance_types: Interner::default(),
        cur_inst: NONE,
        sdc_cells: HashMap::default(),
        const_net: [None, None],
        diags: Vec::new(),
        stack: Vec::new(),
        warned_types: HashSet::default(),
        types: HashMap::default(),
        name_buf: String::new(),
        prim_nets: Vec::new(),
        fixed_pins: HashSet::default(),
        top_insts,
    };
    for f in inp.files {
        for m in &f.modules {
            if b.modules.contains_key(m.name.as_str()) {
                b.diags.push(Diag::error(
                    "NET-E01",
                    m.loc,
                    format!("module '{}' is defined more than once", m.name),
                ));
            } else {
                b.modules.insert(&m.name, m);
            }
        }
    }
    let Some(top) = b.modules.get(inp.top).copied() else {
        b.diags.push(
            Diag::error(
                "NET-E02",
                Loc::none(),
                format!("top module '{}' not found", inp.top),
            )
            .with_objects(vec![inp.top.to_string()]),
        );
        return (None, b.diags);
    };
    b.stack.push(top.name.clone().to_string());
    b.inst_module(top, "", "", None);
    if b.diags
        .iter()
        .any(|d| d.severity == q3acdc_text::Severity::Error)
    {
        return (None, b.diags);
    }
    let sir = b.finish();
    let mut diags = b.diags;
    diags.extend(checks::structural_checks(&sir));
    (Some(sir), diags)
}

impl<'a> B<'a> {
    /// `sdc` is `None` when the SDC form equals the internal name.
    fn new_net_opt(&mut self, int: String, sdc: Option<String>, loc: &Loc) -> u32 {
        let id = self.uf.add();
        self.raw_names.push(&int);
        if let Some(s) = sdc {
            self.raw_sdc.insert(id, s);
        }
        self.raw_loc.push(*loc);
        id
    }

    /// A net named `pi` + `name` (SDC form `ps` + `name`), without building
    /// the internal name as a separate string.
    fn new_net_cat(&mut self, pi: &str, ps: &str, name: &str, loc: &Loc) -> u32 {
        let id = self.uf.add();
        self.raw_names.push_cat(pi, name);
        if pi != ps {
            self.raw_sdc.insert(id, cat(ps, name));
        }
        self.raw_loc.push(*loc);
        id
    }

    fn new_net(&mut self, int: String, sdc: String, loc: &Loc) -> u32 {
        let id = self.uf.add();
        self.raw_names.push(&int);
        if sdc != int {
            self.raw_sdc.insert(id, sdc);
        }
        self.raw_loc.push(*loc);
        id
    }

    fn push_inst_pin(&mut self, iname: &str, sname: &str, pin: &str, n: u32) {
        let sdc = (iname != sname).then(|| format!("{sname}/{pin}"));
        self.inst_pins.push((format!("{iname}/{pin}"), sdc, n));
    }

    fn const_net(&mut self, v: bool) -> u32 {
        if let Some(n) = self.const_net[v as usize] {
            return n;
        }
        let name = if v { "$const1" } else { "$const0" };
        let n = self.new_net(name.into(), name.into(), &Loc::none());
        let op = if v { CombOp::Tie1 } else { CombOp::Tie0 };
        self.add_cell(
            CellKind::Comb(op),
            name,
            name,
            Loc::none(),
            true,
            vec![(Role::Out, "Y", n)],
        );
        self.const_net[v as usize] = Some(n);
        n
    }

    fn bit_net(&mut self, b: Bit) -> u32 {
        match b {
            Bit::Net(n) => n,
            Bit::Const(v) => self.const_net(v),
        }
    }

    fn add_cell(
        &mut self,
        kind: CellKind,
        name: &str,
        type_name: impl Into<Name>,
        loc: Loc,
        internal: bool,
        pins: impl IntoIterator<Item = (Role, impl Into<Name>, u32)>,
    ) -> u32 {
        let type_name = self.syms.intern(&type_name.into());
        let id = self.cells.len() as u32;
        let start = self.pin_nets.len() as u32;
        self.tag_buf.clear();
        for (role, pname, net) in pins {
            let name = self.syms.intern(&pname.into());
            if name.raw() >= crate::model::MAX_SYMS {
                if name.raw() == crate::model::MAX_SYMS {
                    self.err(
                        "NET-E01",
                        &loc,
                        format!(
                            "more than {} distinct pin names and cell types",
                            crate::model::MAX_SYMS
                        ),
                    );
                }
                continue;
            }
            self.tag_buf.push(Pin::new(role, name, net).tag);
            self.pin_nets.push(net);
        }
        let lay = self.layouts.intern(type_name.raw(), &self.tag_buf);
        // a leaf instance's cell reuses the name the instance just stored
        let last = self.cell_names.len().checked_sub(1);
        let name = match last {
            Some(l) if self.cell_names.get(l as u32) == name => CellName(l as u32),
            _ => CellName(self.cell_names.push(name)),
        };
        self.cells.push(Cell {
            kind,
            name,
            lay: lay | (u32::from(internal) << 31),
            pin_start: start,
        });
        self.cell_locs.push(loc);
        id
    }

    fn ty_info(&mut self, ty: &str) -> TyInfo<'a> {
        if let Some(t) = self.types.get(ty) {
            return *t;
        }
        let t = TyInfo {
            prim: primitive(ty),
            model: self.inp.models.iter().find(|m| m.module == ty),
            module: self.modules.get(ty).copied(),
        };
        self.types.insert(ty.into(), t);
        t
    }

    fn err(&mut self, rule: &'static str, loc: &Loc, msg: String) {
        self.diags.push(Diag::error(rule, *loc, msg));
    }

    // ------------------------------------------------------------ modules

    fn inst_module(
        &mut self,
        m: &'a Module,
        pi: &str,
        ps: &str,
        bindings: Option<&HashMap<String, Vec<u32>>>,
    ) {
        let is_top = bindings.is_none();
        let src = if is_top { self.top_insts.take() } else { None };
        let mut syms;
        // implicit nets are declared by connections: reserve for them too
        // (a gate netlist has about one net per two to three connections)
        let conn_count: usize = match &src {
            Some(TopSrc::Owned(v)) => v.iter().map(|i| i.conns.len()).sum(),
            // streamed references go through name ids, not the map
            Some(TopSrc::Stream(..)) => 0,
            None => m.instances.iter().map(|i| i.conns.len()).sum(),
        };
        syms = Syms::with_capacity(m.nets.len() + m.ports.len() + conn_count / 8);
        // ports
        let mut port_dirs: Vec<(&'a str, Dir, Option<Range>, Loc)> = Vec::new();
        for pname in &m.port_order {
            let decl = m.ports.iter().find(|p| &p.name == pname);
            let range_override = m
                .nets
                .iter()
                .find(|n| &n.name == pname)
                .and_then(|n| n.range);
            match decl.and_then(|d| d.dir.map(|dir| (dir, d))) {
                Some((dir, d)) => {
                    port_dirs.push((pname.as_str(), dir, d.range.or(range_override), d.loc))
                }
                None => self.err(
                    "NET-E01",
                    &m.loc,
                    format!("port '{pname}' of module '{}' has no direction", m.name),
                ),
            }
        }
        for p in &m.ports {
            if !m.port_order.iter().any(|o| *o == p.name) {
                self.err(
                    "NET-E01",
                    &p.loc,
                    format!(
                        "'{}' is declared as a port but not listed in the module header",
                        p.name
                    ),
                );
            }
        }
        for (pname, dir, range, loc) in &port_dirs {
            let idxs = range.map(|r| r.indices()).unwrap_or_else(|| vec![0]);
            let bits: Vec<u32> = match bindings.and_then(|b| b.get(*pname)) {
                Some(bound) => bound.clone(),
                None => idxs
                    .iter()
                    .map(|&i| {
                        self.new_net_opt(
                            format!("{pi}{}", bit_name(pname, range, i)),
                            (pi != ps).then(|| format!("{ps}{}", bit_name(pname, range, i))),
                            loc,
                        )
                    })
                    .collect(),
            };
            if is_top {
                if *dir == Dir::Inout {
                    self.diags.push(
                        Diag::warning(
                            "NET-W03",
                            *loc,
                            format!("inout port '{pname}' treated as input and output"),
                        )
                        .with_objects(vec![pname.to_string()]),
                    );
                }
                for (k, &i) in idxs.iter().enumerate() {
                    let bn = bit_name(pname, range, i);
                    let net = bits[k];
                    if matches!(dir, Dir::Input | Dir::Inout) {
                        let c = self.add_cell(
                            CellKind::InPort,
                            &bn,
                            "input",
                            *loc,
                            false,
                            vec![(Role::Out, bn.clone(), net)],
                        );
                        self.ports.push((bn.clone(), c, net));
                    }
                    if matches!(dir, Dir::Output | Dir::Inout) {
                        let c = self.add_cell(
                            CellKind::OutPort,
                            &bn,
                            "output",
                            *loc,
                            false,
                            vec![(Role::In, bn.clone(), net)],
                        );
                        if *dir == Dir::Output {
                            self.ports.push((bn.clone(), c, net));
                        }
                    }
                }
            }
            syms.insert(
                pname,
                Sym {
                    range: *range,
                    bits: bits.into(),
                },
            );
        }
        for n in &m.nets {
            if let Some(s) = syms.get(n.name.as_str()) {
                let w = n.range.map(|r| r.width()).unwrap_or(1);
                if s.bits.len() != w {
                    self.err(
                        "NET-E04",
                        &n.loc,
                        format!("'{}' redeclared with a different width", n.name),
                    );
                }
                continue;
            }
            let idxs = n.range.map(|r| r.indices()).unwrap_or_else(|| vec![0]);
            let bits: Vec<u32> = idxs
                .iter()
                .map(|&i| {
                    self.new_net_opt(
                        format!("{pi}{}", bit_name(&n.name, &n.range, i)),
                        (pi != ps).then(|| format!("{ps}{}", bit_name(&n.name, &n.range, i))),
                        &n.loc,
                    )
                })
                .collect();
            syms.insert(
                n.name.as_str(),
                Sym {
                    range: n.range,
                    bits: Small::from(bits),
                },
            );
        }
        for a in &m.assigns {
            let (Some(l), Some(r)) = (
                self.resolve(&a.lhs, &mut syms, pi, ps),
                self.resolve(&a.rhs, &mut syms, pi, ps),
            ) else {
                continue;
            };
            if l.len() != r.len() {
                self.err(
                    "NET-E04",
                    &a.loc,
                    format!("assign width mismatch: {} vs {} bits", l.len(), r.len()),
                );
                continue;
            }
            for (lb, rb) in l.iter().zip(r.iter()) {
                let Bit::Net(ln) = *lb else {
                    self.err(
                        "NET-E01",
                        &a.loc,
                        "constant on the left side of assign".into(),
                    );
                    break;
                };
                let rn = self.bit_net(*rb);
                self.uf.union(ln, rn);
            }
        }
        match src {
            None => {
                for inst in &m.instances {
                    self.instance(inst, &mut syms, pi, ps);
                }
            }
            Some(TopSrc::Stream(next, n)) => {
                // (about one distinct name per instance in a gate netlist)
                syms.by_id = Some(Vec::new());
                syms.implicit = NetIndex::with_capacity(n);
                let base = self.sizes();
                let mut done = 0usize;
                let mut reserved = false;
                while let Some(batch) = next() {
                    done += batch.len();
                    // name ids start again in every batch
                    if let Some(by_id) = &mut syms.by_id {
                        by_id.clear();
                    }
                    for inst in batch {
                        self.instance(&inst, &mut syms, pi, ps);
                    }
                    // after the first window, size the big lists for the
                    // whole top once: growing by doubling would hold up to
                    // three times a list while it is copied
                    if !reserved && done > 0 && done < n {
                        reserved = true;
                        self.reserve_for(base, n as f64 / done as f64);
                    }
                }
            }
            Some(TopSrc::Owned(mut v)) => {
                // pop in source order; release the list's tail as it empties
                v.reverse();
                while let Some(inst) = v.pop() {
                    self.instance(&inst, &mut syms, pi, ps);
                    drop(inst);
                    if v.capacity() > 4096 && v.len() < v.capacity() / 4 {
                        v.shrink_to_fit();
                    }
                }
            }
        }
    }

    /// Lengths of the lists that grow with the design.
    fn sizes(&self) -> [usize; 6] {
        [
            self.cells.len(),
            self.pin_nets.len(),
            self.uf.len(),
            self.raw_names.byte_len(),
            self.cell_names.len(),
            self.cell_names.byte_len(),
        ]
    }

    /// Reserve the growing lists for `scale` times what they gained since
    /// `base` (plus 2%), assuming the rest of the input looks the same.
    /// Name bytes get 15%: generated names grow longer through a netlist
    /// (more digits), and a list that runs out doubles.
    fn reserve_for(&mut self, base: [usize; 6], scale: f64) {
        let now = self.sizes();
        let grow =
            |i: usize, m: f64| (((now[i] - base[i]) as f64 * (scale * m - 1.0)).max(0.0)) as usize;
        let more = |i: usize| grow(i, if i == 3 || i == 5 { 1.15 } else { 1.02 });
        self.cells.reserve_exact(more(0));
        self.pin_nets.reserve_exact(more(1));
        self.uf.reserve_exact(more(2));
        self.raw_loc.reserve_exact(more(2));
        self.cell_locs.reserve_exact(more(0));
        self.raw_names.reserve_exact(more(2), more(3));
        self.cell_names.reserve_exact(more(4), more(5));
        self.instances.reserve_exact(more(4).div_ceil(64));
    }

    fn resolve(&mut self, e: &Expr, syms: &mut Syms, pi: &str, ps: &str) -> Option<Small<Bit>> {
        match e {
            Expr::Ref { name, sel, loc, id } => {
                if *id != NO_ID
                    && let Some(by_id) = &mut syms.by_id
                {
                    // a name id from the streaming parser: index, do not hash
                    let i = *id as usize;
                    if by_id.len() <= i {
                        by_id.resize(i + 1, NONE);
                    }
                    let mut ent = by_id[i];
                    if ent == NONE {
                        // first use: a declared name, or an implicit net
                        let key = if pi.is_empty() {
                            std::borrow::Cow::Borrowed(name.as_str())
                        } else {
                            std::borrow::Cow::Owned(cat(pi, name))
                        };
                        ent = match syms.map.get(name.as_str()) {
                            Some(&k) => k,
                            None => match syms.implicit.find(&self.raw_names, &key) {
                                Some(n) => IMPLICIT | n,
                                None if matches!(sel, Sel::None) => {
                                    let n = self.new_net_cat(pi, ps, name, loc);
                                    assert!(n < IMPLICIT, "too many nets");
                                    syms.implicit.insert(&self.raw_names, n);
                                    IMPLICIT | n
                                }
                                None => {
                                    self.err("NET-E01", loc, format!("'{name}' is not declared"));
                                    return None;
                                }
                            },
                        };
                        if let Some(by_id) = &mut syms.by_id {
                            by_id[i] = ent;
                        }
                    }
                    if ent & IMPLICIT != 0 {
                        let n = ent & !IMPLICIT;
                        if matches!(sel, Sel::None) {
                            return Some(Small::One(Bit::Net(n)));
                        }
                        let s = Sym {
                            range: None,
                            bits: Small::One(n),
                        };
                        return self.select(&s, name, sel, loc);
                    }
                    return self.select(&syms.v[ent as usize], name, sel, loc);
                }
                debug_assert!(syms.by_id.is_none(), "a streamed top reference without id");
                if let Some(s) = syms.get(name.as_str()) {
                    return self.select(s, name, sel, loc);
                }
                if !matches!(sel, Sel::None) {
                    self.err("NET-E01", loc, format!("'{name}' is not declared"));
                    return None;
                }
                // implicit 1-bit wire (IEEE 1364 implicit net)
                let n = self.new_net_cat(pi, ps, name, loc);
                syms.insert_new(
                    name.as_str(),
                    Sym {
                        range: None,
                        bits: Small::One(n),
                    },
                );
                Some(Small::One(Bit::Net(n)))
            }
            Expr::Const { bits, .. } => Some(
                bits.iter()
                    .map(|&b| Bit::Const(b))
                    .collect::<Vec<_>>()
                    .into(),
            ),
            Expr::Concat(parts) => {
                let mut out = Vec::new();
                for p in parts {
                    out.extend(self.resolve(p, syms, pi, ps)?.iter().copied());
                }
                Some(out.into())
            }
            Expr::Repl { count, expr } => {
                let inner = self.resolve(expr, syms, pi, ps)?;
                Some(
                    (0..*count)
                        .flat_map(|_| inner.iter().copied())
                        .collect::<Vec<_>>()
                        .into(),
                )
            }
        }
    }

    /// The bits `sel` picks from symbol `s`.
    fn select(&mut self, s: &Sym, name: &str, sel: &Sel, loc: &Loc) -> Option<Small<Bit>> {
        let pick = |i: i64| -> Option<u32> {
            let r = s.range?;
            let pos = r.indices().iter().position(|&x| x == i)?;
            Some(s.bits[pos])
        };
        match sel {
            Sel::None => Some(net_bits(&s.bits)),
            Sel::Bit(i) => match pick(*i) {
                Some(n) => Some(Small::One(Bit::Net(n))),
                None => {
                    self.err(
                        "NET-E04",
                        loc,
                        format!("bit select '{name}[{i}]' out of range"),
                    );
                    None
                }
            },
            Sel::Part(r) => {
                let mut out = Vec::new();
                for i in r.indices() {
                    match pick(i) {
                        Some(n) => out.push(Bit::Net(n)),
                        None => {
                            self.err(
                                "NET-E04",
                                loc,
                                format!("part select '{name}[{}:{}]' out of range", r.msb, r.lsb),
                            );
                            return None;
                        }
                    }
                }
                Some(out.into())
            }
        }
    }

    fn instance<'i>(
        &mut self,
        inst: &'i q3acdc_netlist::Instance,
        syms: &mut Syms,
        pi: &str,
        ps: &str,
    ) {
        let mut conns: Vec<Conn<'i>> = Vec::with_capacity(inst.conns.len());
        for c in &inst.conns {
            let bits = match &c.expr {
                Some(e) => match self.resolve(e, syms, pi, ps) {
                    Some(b) => Some(b),
                    None => return,
                },
                None => None,
            };
            conns.push((c.pin.as_str(), bits, &c.loc));
        }
        // a single element (the usual case) takes the connections as they are
        let Some(arr) = inst.array else {
            let TyInfo {
                model,
                module: mdef,
                ..
            } = self.ty_info(inst.type_name.as_str());
            // a module or block-model port's width; a leaf pin takes one bit
            let width = |pin: &str| match (model, mdef) {
                (Some(bm), _) => bm
                    .ports
                    .iter()
                    .find(|p| p.name == pin)
                    .map_or(1, |p| p.bits.len()),
                (None, Some(m)) => port_width(m, pin),
                (None, None) => 1,
            };
            // an undefined blackbox takes every connection at its own width
            let bb_any = model.is_none()
                && mdef.is_none()
                && self
                    .inp
                    .blackboxes
                    .iter()
                    .any(|b| b == inst.type_name.as_str());
            let fits = |pin: &str, bits: &Option<Small<Bit>>| {
                bb_any || bits.as_ref().is_none_or(|b| b.len() == width(pin))
            };
            if conns.iter().all(|(pin, bits, _)| fits(pin, bits)) {
                return self.instance_element(inst, &inst.name, conns, pi, ps);
            }
            let mut ec: Vec<Conn<'i>> = Vec::with_capacity(conns.len());
            for (pin, bits, loc) in conns {
                let pw = width(pin);
                if let Some(b) = &bits
                    && b.len() != pw
                {
                    self.err(
                        "NET-E04",
                        loc,
                        format!(
                            "connection of '{}.{pin}' has {} bits, port has {pw}",
                            inst.name,
                            b.len()
                        ),
                    );
                    continue;
                }
                ec.push((pin, bits, loc));
            }
            return self.instance_element(inst, &inst.name, ec, pi, ps);
        };
        let elems: Vec<String> = arr
            .indices()
            .iter()
            .map(|i| format!("{}[{i}]", inst.name))
            .collect();
        let count = elems.len();
        let pin_width = |this: &Self, pin: &str| -> usize {
            if let Some(bm) = this
                .inp
                .models
                .iter()
                .find(|m| m.module == inst.type_name.as_str())
            {
                bm.ports
                    .iter()
                    .find(|p| p.name == pin)
                    .map_or(1, |p| p.bits.len())
            } else if let Some(m) = this.modules.get(inst.type_name.as_str()) {
                let r = m
                    .ports
                    .iter()
                    .find(|p| p.name == pin)
                    .and_then(|p| p.range)
                    .or_else(|| m.nets.iter().find(|n| n.name == pin).and_then(|n| n.range));
                r.map(|r| r.width()).unwrap_or(1)
            } else {
                1
            }
        };
        for (k, ename) in elems.iter().enumerate() {
            // slice connections for this element
            let mut ec: Vec<Conn<'i>> = Vec::new();
            for (pin, bits, loc) in &conns {
                let pw = pin_width(self, pin);
                let sliced = match bits {
                    None => None,
                    Some(b) if b.len() == pw => Some(b.clone()),
                    Some(b) if count > 1 && b.len() == pw * count => {
                        Some(b[k * pw..(k + 1) * pw].to_vec().into())
                    }
                    Some(b) => {
                        self.err(
                            "NET-E04",
                            loc,
                            format!(
                                "connection of '{}.{pin}' has {} bits, port has {pw}",
                                inst.name,
                                b.len()
                            ),
                        );
                        continue;
                    }
                };
                ec.push((pin, sliced, loc));
            }
            self.instance_element(inst, ename, ec, pi, ps);
        }
    }

    /// The instance being built is a module instance or a block model of
    /// type `ty`: record it (for the SDC `ref_name` and `is_hierarchical`
    /// attributes). Called before its contents are built.
    fn mark_instance_hierarchical(&mut self, ty: &str) {
        if self.cur_inst != NONE {
            let r = self.instance_types.intern(ty).raw();
            self.instance_refs.push((self.cur_inst, r | INSTANCE_HIER));
            self.cur_inst = NONE;
        }
    }

    /// After a leaf instance `id` of type `ty` is built: record its type only
    /// when its own cell (the first cell built, named like the instance) does
    /// not have that type, so most designs store nothing.
    fn finish_instance_ref(&mut self, id: u32, first_cell: usize, ty: &str) {
        if self.instance_refs.last().is_some_and(|e| e.0 == id) {
            return;
        }
        let own = self.cells.get(first_cell).is_some_and(|c| {
            let lay = (c.lay & !(1 << 31)) as usize;
            c.name.0 == id
                && self
                    .syms
                    .find(ty)
                    .is_some_and(|y| self.layouts.list.get(lay).is_some_and(|l| l.ty == y))
        });
        if !own {
            let r = self.instance_types.intern(ty).raw();
            self.instance_refs.push((id, r));
        }
    }

    /// Name one instance element and build it.
    fn instance_element<'i>(
        &mut self,
        inst: &'i q3acdc_netlist::Instance,
        ename: &str,
        ec: Vec<Conn<'i>>,
        pi: &str,
        ps: &str,
    ) {
        // (a submodule takes its own buffer while this one is out)
        let mut iname = std::mem::take(&mut self.name_buf);
        iname.clear();
        iname.push_str(pi);
        iname.push_str(ename);
        // instances are listed in pre-order (before those of a submodule)
        let id = self.cell_names.push(&iname);
        mark_bit(&mut self.instances, id);
        self.cur_inst = id;
        let first_cell = self.cells.len();
        if pi == ps {
            self.leaf_or_module(inst, &iname, &iname, ec);
        } else {
            let sname = cat(ps, ename);
            if sname != iname {
                self.sdc_cells.insert(iname.clone(), sname.clone());
            }
            self.leaf_or_module(inst, &iname, &sname, ec);
        }
        self.finish_instance_ref(id, first_cell, inst.type_name.as_str());
        self.name_buf = iname;
    }

    /// Splice a block model: its nets and cells, named under the instance.
    fn model_instance(
        &mut self,
        model: &crate::blockmodel::BlockModel,
        iname: &str,
        sname: &str,
        conns: &[Conn<'_>],
        loc: Loc,
    ) {
        self.mark_instance_hierarchical(&model.module);
        let (e, w, i) = model.summary;
        let outs: Vec<String> = model
            .ports
            .iter()
            .filter(|p| !p.clocks.is_empty())
            .map(|p| format!("{} ({})", p.name, p.clocks.join(", ")))
            .collect();
        let outs = if outs.is_empty() {
            String::new()
        } else {
            format!(
                "; output domains declared by the block: {}",
                outs.join(", ")
            )
        };
        self.diags.push(
            Diag::info(
                "MODEL-I01",
                loc,
                format!(
                    "instance '{iname}' of '{}' analyzed through its block model (interface logic only; the block's own run: {e} error(s), {w} warning(s), {i} info){outs}",
                    model.module
                ),
            )
            .with_objects(vec![iname.to_string()]),
        );
        let mut map = vec![NONE; model.nets.len()];
        for (pin, bits, cloc) in conns {
            let Some(port) = model.ports.iter().find(|p| p.name == *pin) else {
                self.err(
                    "NET-E04",
                    cloc,
                    format!("block model '{}' has no port '{pin}'", model.module),
                );
                continue;
            };
            let Some(b) = bits else { continue };
            if b.len() != port.bits.len() {
                self.err(
                    "NET-E04",
                    cloc,
                    format!(
                        "port '{pin}' of block model '{}' is {} bit(s) wide, connected to {}",
                        model.module,
                        port.bits.len(),
                        b.len()
                    ),
                );
                continue;
            }
            for (k, &bit) in b.iter().enumerate() {
                let mn = port.bits[k];
                if mn == NONE {
                    continue;
                }
                let n = self.bit_net(bit);
                map[mn as usize] = match map[mn as usize] {
                    NONE => n,
                    m => {
                        self.uf.union(m, n);
                        m
                    }
                };
            }
        }
        // every model net (ports included): its names under the instance
        for (i, net) in model.nets.iter().enumerate() {
            let mut first = map[i];
            for (name, sdc) in &net.names {
                let r = self.new_net(
                    cat(&cat(iname, "."), name),
                    format!("{sname}/{sdc}"),
                    &net.loc,
                );
                if first == NONE {
                    first = r;
                } else {
                    self.uf.union(first, r);
                }
            }
            if first == NONE {
                first = self.new_net(
                    cat(iname, ".$model_net"),
                    format!("{sname}/$model_net"),
                    &net.loc,
                );
            }
            map[i] = first;
        }
        for c in &model.cells {
            let name = cat(&cat(iname, "."), &c.name);
            let sn = format!("{sname}/{}", c.sdc);
            if sn != name {
                self.sdc_cells.insert(name.clone(), sn.clone());
            }
            let id = self.cell_names.push(&name);
            mark_bit(&mut self.instances, id);
            let mut pins = Vec::with_capacity(c.pins.len());
            for (role, pin, n) in &c.pins {
                let n = if *n == NONE { NONE } else { map[*n as usize] };
                if n != NONE {
                    self.push_inst_pin(&name, &sn, pin, n);
                }
                pins.push((*role, pin.clone(), n));
            }
            let cloc = if c.loc.is_none() { loc } else { c.loc };
            self.add_cell(c.kind, &name, c.type_name.clone(), cloc, c.internal, pins);
        }
    }

    fn leaf_or_module<'i>(
        &mut self,
        inst: &'i q3acdc_netlist::Instance,
        iname: &str,
        sname: &str,
        conns: Vec<Conn<'i>>,
    ) {
        let ty = inst.type_name.as_str();
        let loc = inst.loc;
        let info = self.ty_info(ty);
        if let Some(def) = info.prim {
            let mut nets = std::mem::take(&mut self.prim_nets);
            nets.clear();
            for (pin, bits, cloc) in &conns {
                let Some(&(dp, _)) = def.pins.iter().find(|(n, _)| n == pin) else {
                    self.err(
                        "NET-E04",
                        cloc,
                        format!("primitive '{ty}' has no pin '{pin}'"),
                    );
                    continue;
                };
                if let Some(b) = bits {
                    let n = self.bit_net(b[0]);
                    nets.push((dp, n));
                    // primitive pins are resolved through the cell (Sir::pin_net_by_name)
                }
            }
            self.prim_cell(def, inst, iname, &nets, loc);
            self.prim_nets = nets;
            return;
        }
        if let Some(model) = info.model {
            self.model_instance(model, iname, sname, &conns, loc);
            return;
        }
        if self.inp.blackboxes.iter().any(|b| b == ty) {
            let mut pins = Vec::new();
            for (pin, bits, _) in &conns {
                if let Some(b) = bits {
                    for (k, bit) in b.iter().enumerate() {
                        let pn = if b.len() > 1 {
                            format!("{pin}[{}]", b.len() - 1 - k)
                        } else {
                            pin.to_string()
                        };
                        let n = self.bit_net(*bit);
                        self.push_inst_pin(iname, sname, &pn, n);
                        let dir = self
                            .inp
                            .bb_dirs
                            .iter()
                            .find(|(m, p, _)| m == ty && p == pin)
                            .map(|x| x.2);
                        if dir.is_some() {
                            self.fixed_pins.insert(self.pin_nets.len() + pins.len());
                        }
                        let role = if dir == Some(true) {
                            Role::BbOut
                        } else {
                            Role::BbIn
                        };
                        pins.push((role, pn, n));
                    }
                }
            }
            self.add_cell(CellKind::Blackbox, iname, ty.to_string(), loc, false, pins);
            return;
        }
        if let Some(m) = info.module {
            if self.stack.iter().any(|s| s == ty) {
                self.err(
                    "NET-E06",
                    &loc,
                    format!("recursive instantiation of module '{ty}'"),
                );
                return;
            }
            let mut bind: HashMap<String, Vec<u32>> = HashMap::default();
            for (pin, bits, cloc) in &conns {
                if !m.port_order.iter().any(|p| p == pin) {
                    self.err(
                        "NET-E04",
                        cloc,
                        format!("module '{ty}' has no port '{pin}'"),
                    );
                    continue;
                }
                if let Some(b) = bits {
                    let v: Vec<u32> = b.iter().map(|x| self.bit_net(*x)).collect();
                    bind.insert(pin.to_string(), v);
                }
            }
            self.mark_instance_hierarchical(ty);
            self.stack.push(ty.to_string());
            self.inst_module(m, &format!("{iname}."), &format!("{sname}/"), Some(&bind));
            self.stack.pop();
            return;
        }
        if let Some(lc) = self.inp.lib.cells.get(ty) {
            let mut nets: HashMap<String, u32> = HashMap::default();
            for (pin, bits, cloc) in &conns {
                if lc.pin(pin).is_none() {
                    self.err(
                        "NET-E04",
                        cloc,
                        format!("library cell '{ty}' has no pin '{pin}'"),
                    );
                    continue;
                }
                if let Some(b) = bits {
                    let n = self.bit_net(b[0]);
                    nets.insert(pin.to_string(), n);
                }
            }
            // unconnected outputs get their own named net (kept, never removed)
            for p in &lc.pins {
                if p.dir == Dir::Output && !nets.contains_key(&p.name) {
                    let n = self.new_net(
                        format!("{iname}.{}", p.name),
                        format!("{sname}/{}", p.name),
                        &loc,
                    );
                    nets.insert(p.name.clone(), n);
                }
            }
            for (pin, n) in &nets {
                self.push_inst_pin(iname, sname, pin, *n);
            }
            if let Some(sc) = self.inp.sync_cells.iter().find(|s| s.cell == ty) {
                let get = |p: &str| nets.get(p).copied();
                if lc.pin(&sc.clock_pin).is_none()
                    || lc.pin(&sc.data_pin).is_none()
                    || lc.pin(&sc.output_pin).is_none()
                {
                    self.err(
                        "CON-E01",
                        &sc.loc,
                        format!(
                            "q3_cdc_sync_cell: cell '{ty}' lacks one of pins {}/{}/{}",
                            sc.clock_pin, sc.data_pin, sc.output_pin
                        ),
                    );
                    return;
                }
                let pins = vec![
                    (
                        Role::Clk,
                        sc.clock_pin.clone(),
                        get(&sc.clock_pin).unwrap_or(NONE),
                    ),
                    (
                        Role::D,
                        sc.data_pin.clone(),
                        get(&sc.data_pin).unwrap_or(NONE),
                    ),
                    (
                        Role::Q,
                        sc.output_pin.clone(),
                        get(&sc.output_pin).unwrap_or(NONE),
                    ),
                ];
                self.add_cell(
                    CellKind::Sync {
                        stages: sc.stages.min(255) as u8,
                    },
                    iname,
                    ty.to_string(),
                    loc,
                    false,
                    pins,
                );
                return;
            }
            self.lower_lib(lc, iname, &nets, loc);
            return;
        }
        self.diags.push(
            Diag::error(
                "NET-E02",
                loc,
                format!(
                    "'{ty}' is not a module, q3_* primitive, Liberty cell or declared blackbox"
                ),
            )
            .with_objects(vec![ty.to_string()]),
        );
    }

    fn prim_cell(
        &mut self,
        def: &'static q3acdc_netlist::PrimDef,
        inst: &q3acdc_netlist::Instance,
        iname: &str,
        nets: &[(&str, u32)],
        loc: Loc,
    ) {
        let n = |p: &str| {
            nets.iter()
                .rev() // a pin connected twice keeps the last connection
                .find(|x| x.0 == p)
                .map_or(NONE, |x| x.1)
        };
        let kind = def.kind;
        let ty = def.name;
        // at most six pins (a flop with enable, reset and set): no heap list
        let mut pins = PinBuf::new();
        let mut pin = |r: Role, p: &'static str| pins.push((r, p, n(p)));
        let k = match kind {
            PrimKind::Tie0 | PrimKind::Tie1 => {
                pin(Role::Out, "Y");
                let op = if kind == PrimKind::Tie0 {
                    CombOp::Tie0
                } else {
                    CombOp::Tie1
                };
                CellKind::Comb(op)
            }
            PrimKind::Buf | PrimKind::Inv => {
                pin(Role::In, "A");
                pin(Role::Out, "Y");
                let op = if kind == PrimKind::Buf {
                    CombOp::Buf
                } else {
                    CombOp::Inv
                };
                CellKind::Comb(op)
            }
            PrimKind::And
            | PrimKind::Or
            | PrimKind::Xor
            | PrimKind::Nand
            | PrimKind::Nor
            | PrimKind::Xnor => {
                let op = match kind {
                    PrimKind::And => CombOp::And,
                    PrimKind::Or => CombOp::Or,
                    PrimKind::Xor => CombOp::Xor,
                    PrimKind::Nand => CombOp::Nand,
                    PrimKind::Nor => CombOp::Nor,
                    _ => CombOp::Xnor,
                };
                for p in ["A", "B", "C", "D"] {
                    if def.pins.iter().any(|(x, _)| *x == p) {
                        pin(Role::In, p);
                    }
                }
                pin(Role::Out, "Y");
                CellKind::Comb(op)
            }
            PrimKind::Mux2 | PrimKind::ClkMux2 => {
                pin(Role::In, "A");
                pin(Role::In, "B");
                pin(Role::Sel, "S");
                pin(Role::Out, "Y");
                CellKind::Comb(CombOp::Mux2)
            }
            PrimKind::Dff { neg, rst, set, en } => {
                pin(Role::Clk, if neg { "CKN" } else { "CK" });
                pin(Role::D, "D");
                if en {
                    pin(Role::En, "E");
                }
                if rst {
                    pin(Role::Rst { active_low: true }, "RN");
                }
                if set {
                    pin(Role::Set { active_low: true }, "SN");
                }
                pin(Role::Q, "Q");
                CellKind::Flop { neg }
            }
            PrimKind::Latch { active_low } => {
                pin(Role::Gate, if active_low { "GN" } else { "G" });
                pin(Role::D, "D");
                pin(Role::Q, "Q");
                CellKind::Latch { active_low }
            }
            PrimKind::Icg => {
                pin(Role::Clk, "CK");
                pin(Role::En, "E");
                pin(Role::Te, "TE");
                pin(Role::Out, "GCK");
                CellKind::Icg
            }
            PrimKind::Sync => {
                let stages = inst
                    .params
                    .iter()
                    .find(|(p, _)| p == "N")
                    .map(|(_, v)| *v)
                    .unwrap_or(2);
                if !(2..=8).contains(&stages) {
                    self.err(
                        "NET-E01",
                        &loc,
                        format!("q3_syncn parameter N={stages} out of range 2..8"),
                    );
                    return;
                }
                pin(Role::Clk, "CK");
                pin(Role::D, "D");
                if nets.iter().any(|x| x.0 == "RN") {
                    pin(Role::Rst { active_low: true }, "RN");
                }
                pin(Role::Q, "Q");
                CellKind::Sync {
                    stages: stages.clamp(0, 255) as u8,
                }
            }
        };
        for (p, _) in &inst.params {
            if !(kind == PrimKind::Sync && p == "N") {
                self.err(
                    "NET-E01",
                    &loc,
                    format!("primitive '{ty}' has no parameter '{p}'"),
                );
            }
        }
        // gates generated by RTL lowering carry `$` in their leaf name (rule L6): internal
        let internal = iname.rsplit('.').next().is_some_and(|l| l.contains('$'));
        self.add_cell(k, iname, Name::Borrowed(ty), loc, internal, pins.iter());
    }

    // ------------------------------------------------------------ Liberty lowering

    // Recursive lowering threads its naming context explicitly; a struct would only rename the arguments.
    #[allow(clippy::too_many_arguments)]
    fn lower(
        &mut self,
        e: &LExpr,
        vars: &HashMap<String, u32>,
        out: Option<u32>,
        top_name: Option<String>,
        base: &str,
        ctr: &mut u32,
        loc: &Loc,
    ) -> u32 {
        let fresh = |this: &mut Self, ctr: &mut u32| -> (String, u32) {
            let k = *ctr;
            *ctr += 1;
            let nname = format!("{base}.$n{k}");
            let net = this.new_net(nname.clone(), nname.replace('.', "/"), loc);
            (format!("{base}.$f{k}"), net)
        };
        let name_and_out =
            |this: &mut Self, ctr: &mut u32, top: &Option<String>| -> (String, u32, bool) {
                match (out, top) {
                    (Some(o), Some(t)) => (t.clone(), o, false),
                    (Some(o), None) => {
                        let (cn, _) = fresh(this, ctr);
                        (cn, o, true)
                    }
                    (None, _) => {
                        let (cn, n) = fresh(this, ctr);
                        (cn, n, true)
                    }
                }
            };
        match e {
            LExpr::Const(v) => {
                let c = self.const_net(*v);
                match out {
                    None => c,
                    Some(_) => {
                        let (cn, o, internal) = name_and_out(self, ctr, &top_name);
                        self.add_cell(
                            CellKind::Comb(CombOp::Buf),
                            &cn,
                            "$lib_buf",
                            *loc,
                            internal,
                            vec![(Role::In, "A", c), (Role::Out, "Y", o)],
                        );
                        o
                    }
                }
            }
            LExpr::Var(v) => {
                let n = vars.get(v).copied().unwrap_or(NONE);
                match out {
                    None => n,
                    Some(_) => {
                        let (cn, o, internal) = name_and_out(self, ctr, &top_name);
                        self.add_cell(
                            CellKind::Comb(CombOp::Buf),
                            &cn,
                            "$lib_buf",
                            *loc,
                            internal,
                            vec![(Role::In, "A", n), (Role::Out, "Y", o)],
                        );
                        o
                    }
                }
            }
            LExpr::Not(x) => {
                let a = self.lower(x, vars, None, None, base, ctr, loc);
                let (cn, o, internal) = name_and_out(self, ctr, &top_name);
                self.add_cell(
                    CellKind::Comb(CombOp::Inv),
                    &cn,
                    "$lib_inv",
                    *loc,
                    internal,
                    vec![(Role::In, "A", a), (Role::Out, "Y", o)],
                );
                o
            }
            LExpr::And(v) | LExpr::Or(v) => {
                let op = if matches!(e, LExpr::And(_)) {
                    CombOp::And
                } else {
                    CombOp::Or
                };
                let ins: Vec<u32> = v
                    .iter()
                    .map(|x| self.lower(x, vars, None, None, base, ctr, loc))
                    .collect();
                let (cn, o, internal) = name_and_out(self, ctr, &top_name);
                let mut pins: Vec<(Role, String, u32)> = ins
                    .iter()
                    .enumerate()
                    .map(|(i, &n)| (Role::In, format!("I{i}"), n))
                    .collect();
                pins.push((Role::Out, "Y".into(), o));
                self.add_cell(CellKind::Comb(op), &cn, "$lib_gate", *loc, internal, pins);
                o
            }
            LExpr::Xor(a, b) => {
                let x = self.lower(a, vars, None, None, base, ctr, loc);
                let y = self.lower(b, vars, None, None, base, ctr, loc);
                let (cn, o, internal) = name_and_out(self, ctr, &top_name);
                self.add_cell(
                    CellKind::Comb(CombOp::Xor),
                    &cn,
                    "$lib_xor",
                    *loc,
                    internal,
                    vec![
                        (Role::In, "I0", x),
                        (Role::In, "I1", y),
                        (Role::Out, "Y", o),
                    ],
                );
                o
            }
        }
    }

    fn lower_lib(&mut self, lc: &LibCell, iname: &str, nets: &HashMap<String, u32>, loc: Loc) {
        let mut vars: HashMap<String, u32> = nets.clone();
        let mut ctr = 0u32;
        let outputs: Vec<_> = lc.pins.iter().filter(|p| p.dir == Dir::Output).collect();
        let single = outputs.len() == 1;
        let top_name = |p: &str| {
            if single {
                iname.to_string()
            } else {
                format!("{iname}.{p}")
            }
        };
        match &lc.kind {
            LibKind::Blackbox(_) => {
                let pins: Vec<(Role, String, u32)> = lc
                    .pins
                    .iter()
                    .filter_map(|p| {
                        nets.get(&p.name).map(|&n| {
                            (
                                if p.dir == Dir::Output {
                                    Role::BbOut
                                } else {
                                    Role::BbIn
                                },
                                p.name.clone(),
                                n,
                            )
                        })
                    })
                    .collect();
                self.add_cell(CellKind::Blackbox, iname, lc.name.clone(), loc, false, pins);
            }
            LibKind::Comb => {
                for p in &outputs {
                    let out = nets[&p.name];
                    match &p.function {
                        Some(f) => {
                            self.lower(
                                f,
                                &vars,
                                Some(out),
                                Some(top_name(&p.name)),
                                iname,
                                &mut ctr,
                                &loc,
                            );
                        }
                        None => {
                            // output without function: acts as a blackbox driver
                            self.add_cell(
                                CellKind::Blackbox,
                                &top_name(&p.name),
                                lc.name.clone(),
                                loc,
                                false,
                                vec![(Role::BbOut, p.name.clone(), out)],
                            );
                        }
                    }
                }
            }
            LibKind::Icg { ck, en, te, gck } => {
                let g = |p: &str| nets.get(p).copied().unwrap_or(NONE);
                let mut pins = vec![
                    (Role::Clk, ck.clone(), g(ck)),
                    (Role::En, en.clone(), g(en)),
                ];
                if let Some(t) = te {
                    pins.push((Role::Te, t.clone(), g(t)));
                }
                pins.push((Role::Out, gck.clone(), g(gck)));
                self.add_cell(CellKind::Icg, iname, lc.name.clone(), loc, false, pins);
            }
            LibKind::Ff {
                iq,
                iqn,
                clocked_on,
                next_state,
                clear,
                preset,
            }
            | LibKind::Latch {
                iq,
                iqn,
                enable: clocked_on,
                data_in: next_state,
                clear,
                preset,
            } => {
                let is_ff = matches!(lc.kind, LibKind::Ff { .. });
                let qnet = outputs
                    .iter()
                    .find(|p| p.function.as_ref() == Some(&LExpr::Var(iq.clone())))
                    .map(|p| nets[&p.name])
                    .unwrap_or_else(|| {
                        self.new_net(
                            format!("{iname}.$IQ"),
                            format!("{iname}/$IQ").replace('.', "/"),
                            &loc,
                        )
                    });
                vars.insert(iq.clone(), qnet);
                let mut used = Vec::new();
                for p in &outputs {
                    if let Some(f) = &p.function {
                        f.vars(&mut used);
                    }
                }
                next_state.vars(&mut used);
                if used.contains(iqn) {
                    let n = self.new_net(
                        format!("{iname}.$IQN"),
                        format!("{iname}/$IQN").replace('.', "/"),
                        &loc,
                    );
                    self.add_cell(
                        CellKind::Comb(CombOp::Inv),
                        &format!("{iname}.$IQN_inv"),
                        "$lib_inv",
                        loc,
                        true,
                        vec![(Role::In, "A", qnet), (Role::Out, "Y", n)],
                    );
                    vars.insert(iqn.clone(), n);
                }
                let (clk, inv) = match clocked_on.as_literal() {
                    Some((v, inv)) => (vars.get(v).copied().unwrap_or(NONE), inv),
                    None => {
                        if self.warned_types.insert(lc.name.clone()) {
                            self.diags.push(
                                Diag::warning("LIB-W01", lc.loc, format!("cell '{}': multi-variable clock function; treated as derived clock", lc.name))
                                    .with_objects(vec![lc.name.clone()]),
                            );
                        }
                        (
                            self.lower(clocked_on, &vars, None, None, iname, &mut ctr, &loc),
                            false,
                        )
                    }
                };
                let d = match next_state.as_literal() {
                    Some((v, false)) => vars.get(v).copied().unwrap_or(NONE),
                    _ => self.lower(next_state, &vars, None, None, iname, &mut ctr, &loc),
                };
                let mut pins = vec![
                    (
                        if is_ff { Role::Clk } else { Role::Gate },
                        "CK".to_string(),
                        clk,
                    ),
                    (Role::D, "D".into(), d),
                ];
                if let Some(c) = clear {
                    match c.as_literal() {
                        Some((v, inv)) => pins.push((
                            Role::Rst { active_low: inv },
                            v.to_string(),
                            vars.get(v).copied().unwrap_or(NONE),
                        )),
                        None => {
                            let n = self.lower(c, &vars, None, None, iname, &mut ctr, &loc);
                            pins.push((Role::Rst { active_low: false }, "$clear".into(), n));
                        }
                    }
                }
                if let Some(c) = preset {
                    match c.as_literal() {
                        Some((v, inv)) => pins.push((
                            Role::Set { active_low: inv },
                            v.to_string(),
                            vars.get(v).copied().unwrap_or(NONE),
                        )),
                        None => {
                            let n = self.lower(c, &vars, None, None, iname, &mut ctr, &loc);
                            pins.push((Role::Set { active_low: false }, "$preset".into(), n));
                        }
                    }
                }
                pins.push((Role::Q, iq.clone(), qnet));
                let kind = if is_ff {
                    CellKind::Flop { neg: inv }
                } else {
                    CellKind::Latch { active_low: inv }
                };
                self.add_cell(kind, iname, lc.name.clone(), loc, false, pins);
                for p in &outputs {
                    let out = nets[&p.name];
                    if out == qnet {
                        continue;
                    }
                    if let Some(f) = &p.function {
                        self.lower(
                            f,
                            &vars,
                            Some(out),
                            Some(format!("{iname}.{}", p.name)),
                            iname,
                            &mut ctr,
                            &loc,
                        );
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------ finish

    fn finish(&mut self) -> Sir {
        let raw_n = self.uf.len();
        // resolve blackbox pin roles: output when no other driver on its
        // (raw-root) net. Only the nets of open blackbox pins are counted.
        self.resolve_bb_roles();
        // dense canonical ids in order of first raw appearance (deterministic)
        let mut canon = vec![NONE; raw_n];
        let mut ncanon = 0usize;
        {
            // root -> canonical id (freed once `canon` is built)
            let mut root_id = vec![NONE; raw_n];
            for raw in 0..raw_n as u32 {
                let r = self.uf.find(raw) as usize;
                if root_id[r] == NONE {
                    root_id[r] = ncanon as u32;
                    ncanon += 1;
                }
                canon[raw as usize] = root_id[r];
            }
        }
        self.uf = UnionFind::new(0);
        let raw_names = std::mem::take(&mut self.raw_names);
        let mut raw_sdc = std::mem::take(&mut self.raw_sdc);
        let mut sir = Sir {
            top: self.inp.top.to_string(),
            ..Default::default()
        };
        if ncanon == raw_n {
            // no two raw nets were joined (the usual gate netlist): canonical
            // ids are the raw ids, so the raw names and locations are the
            // final ones and move over without a copy
            sir.net_names = raw_names;
            sir.net_locs = std::mem::take(&mut self.raw_loc);
            sir.net_locs.shrink_to_fit();
            for (raw, s) in raw_sdc.drain() {
                sir.sdc_nets.insert(sir.net_names.get(raw).to_string(), s);
            }
        } else {
            self.finish_names(&canon, ncanon, raw_names, &mut raw_sdc, &mut sir);
        }
        self.finish_rest(canon, sir)
    }

    /// Canonical net names (primary and aliases) and locations when raw nets
    /// were joined.
    fn finish_names(
        &mut self,
        canon: &[u32],
        ncanon: usize,
        raw_names: Names,
        raw_sdc: &mut HashMap<u32, String>,
        sir: &mut Sir,
    ) {
        let raw_n = canon.len();
        let mut locs = LocTable::default();
        locs.reserve_exact(ncanon);
        for (raw, &c) in canon.iter().enumerate() {
            if c as usize == locs.len() {
                locs.push(self.raw_loc.get(raw));
            }
        }
        self.raw_loc = LocTable::default();
        // group the raw names of each canonical net, in raw order (counting sort)
        let mut off = vec![0u32; ncanon + 1];
        for &c in canon {
            off[c as usize + 1] += 1;
        }
        for i in 0..ncanon {
            off[i + 1] += off[i];
        }
        let mut order = vec![0u32; raw_n];
        let mut fill = off.clone();
        for (raw, &c) in canon.iter().enumerate() {
            order[fill[c as usize] as usize] = raw as u32;
            fill[c as usize] += 1;
        }
        drop(fill);
        let depth = |s: &str| s.matches('.').count();
        for id in 0..ncanon {
            let group = &order[off[id] as usize..off[id + 1] as usize];
            if let [raw] = group {
                // one name (the usual case): nothing to sort
                let int = raw_names.get(*raw);
                if let Some(s) = raw_sdc.remove(raw) {
                    sir.sdc_nets.insert(int.to_string(), s);
                }
                sir.net_names.push(int);
                continue;
            }
            let mut v: Vec<(&str, u32)> =
                group.iter().map(|&raw| (raw_names.get(raw), raw)).collect();
            // primary name: user names before generated (`$`) names, then shallowest, then lexical
            let generated = |s: &str| s.rsplit('.').next().is_some_and(|l| l.contains('$'));
            v.sort_by(|a, b| {
                generated(a.0)
                    .cmp(&generated(b.0))
                    .then_with(|| depth(a.0).cmp(&depth(b.0)))
                    .then_with(|| a.0.cmp(b.0))
            });
            v.dedup_by(|a, b| a.0 == b.0);
            for (k, (int, raw)) in v.into_iter().enumerate() {
                if k == 0 {
                    sir.net_names.push(int);
                } else {
                    sir.net_alias_names.push(int);
                }
                if let Some(s) = raw_sdc.remove(&raw) {
                    sir.sdc_nets.insert(int.to_string(), s);
                }
            }
            if sir.net_alias_names.len() as u32 > sir.alias_ends.last().map_or(0, |e| e.1) {
                sir.alias_ends
                    .push((id as u32, sir.net_alias_names.len() as u32));
            }
        }
        drop(raw_names);
        sir.net_locs = locs;
    }

    /// Pins of cell `c` (during elaboration).
    fn pin_range(&self, c: usize) -> std::ops::Range<usize> {
        let end = self
            .cells
            .get(c + 1)
            .map_or(self.pin_nets.len(), |n| n.pin_start as usize);
        self.cells[c].pin_start as usize..end
    }

    /// A blackbox pin of undeclared direction becomes an output when nothing
    /// else drives its (raw-root) net; the first such pin of a net wins.
    fn resolve_bb_roles(&mut self) {
        let open = |i: usize, tag: u32, net: u32| {
            (Pin { tag, net }).role() == Role::BbIn && net != NONE && !self.fixed_pins.contains(&i)
        };
        let mut other_drivers: HashMap<u32, u32> = HashMap::default();
        for c in 0..self.cells.len() {
            let r = self.pin_range(c);
            let lay = &self.layouts.list[self.cells[c].layout()];
            for (i, &tag) in r.zip(lay.tags.iter()) {
                if open(i, tag, self.pin_nets[i]) {
                    other_drivers.insert(self.uf.find(self.pin_nets[i]), 0);
                }
            }
        }
        if other_drivers.is_empty() {
            return;
        }
        for c in 0..self.cells.len() {
            let r = self.pin_range(c);
            let lay = &self.layouts.list[self.cells[c].layout()];
            for (i, &tag) in r.zip(lay.tags.iter()) {
                let net = self.pin_nets[i];
                if net != NONE
                    && (Pin { tag, net }).role().is_driver()
                    && let Some(k) = other_drivers.get_mut(&self.uf.find(net))
                {
                    *k += 1;
                }
            }
        }
        let mut tags: Vec<u32> = Vec::new();
        for c in 0..self.cells.len() {
            let r = self.pin_range(c);
            let lay = &self.layouts.list[self.cells[c].layout()];
            let ty = lay.ty.raw();
            tags.clear();
            tags.extend_from_slice(&lay.tags);
            let mut changed = false;
            for (k, i) in r.enumerate() {
                let net = self.pin_nets[i];
                if open(i, tags[k], net) {
                    let n = other_drivers
                        .get_mut(&self.uf.find(net))
                        .expect("counted above");
                    if *n == 0 {
                        let mut p = Pin { tag: tags[k], net };
                        p.set_role(Role::BbOut);
                        tags[k] = p.tag;
                        *n = 1;
                        changed = true;
                    }
                }
            }
            if changed {
                let id = self.layouts.intern(ty, &tags);
                let internal = self.cells[c].lay >> 31;
                self.cells[c].lay = id | (internal << 31);
            }
        }
    }

    fn finish_rest(&mut self, canon: Vec<u32>, mut sir: Sir) -> Sir {
        let nn = sir.net_count();
        // raw net ids -> canonical, in place
        let mut pin_nets = std::mem::take(&mut self.pin_nets);
        for n in &mut pin_nets {
            if *n != NONE {
                *n = canon[*n as usize];
            }
        }
        sir.ports = self
            .ports
            .drain(..)
            .map(|(n, c, net)| (n, c, canon[net as usize]))
            .collect();
        sir.inst_pin_net.reserve(self.inst_pins.len());
        for (int, sdc, net) in self.inst_pins.drain(..) {
            if let Some(s) = sdc {
                sir.sdc_pins.insert(int.clone(), s);
            }
            sir.inst_pin_net.insert(int, canon[net as usize]);
        }
        drop(canon);
        sir.cells = std::mem::take(&mut self.cells);
        sir.cell_locs = std::mem::take(&mut self.cell_locs);
        sir.cell_locs.shrink_to_fit();
        sir.cell_names = std::mem::take(&mut self.cell_names);
        // the lists grew by doubling: give back the unused tail
        sir.cells.shrink_to_fit();
        sir.cell_names.shrink_to_fit();
        sir.net_names.shrink_to_fit();
        sir.net_alias_names.shrink_to_fit();
        sir.alias_ends.shrink_to_fit();
        sir.syms = std::mem::take(&mut self.syms);
        sir.pin_nets = pin_nets;
        sir.layouts = std::mem::take(&mut self.layouts.list);
        sir.layouts.shrink_to_fit();
        let mut net_driver = vec![NONE; nn];
        let mut net_multi = vec![0u64; nn.div_ceil(64)];
        let mut off = vec![0u32; nn + 1];
        for c in 0..sir.cells.len() as u32 {
            for (i, p) in sir.pins_of(c) {
                if p.net == NONE {
                    continue;
                }
                if p.role().is_driver() {
                    if net_driver[p.net as usize] == NONE {
                        net_driver[p.net as usize] = i as u32;
                    } else {
                        let n = p.net;
                        net_multi[(n >> 6) as usize] |= 1 << (n & 63);
                    }
                } else {
                    off[p.net as usize + 1] += 1;
                }
            }
        }
        sir.net_driver = net_driver;
        sir.net_multi = net_multi;
        for i in 0..nn {
            off[i + 1] += off[i];
        }
        // fill each net's loads from its end, last pin first: pins end up in
        // ascending order and `off[n + 1]` becomes the start of net n, with
        // no second offset array
        let total = off[nn];
        let mut load_pins = vec![0u32; total as usize];
        for c in (0..sir.cells.len() as u32).rev() {
            let r = sir.cell_pins(c);
            let tags = sir.cell_tags(c);
            for (i, &tag) in r.zip(tags.iter()).rev() {
                let net = sir.pin_nets[i];
                if net != NONE && !(Pin { tag, net }).role().is_driver() {
                    off[net as usize + 1] -= 1;
                    load_pins[off[net as usize + 1] as usize] = i as u32;
                }
            }
        }
        off.remove(0);
        off.push(total);
        sir.load_off = off;
        sir.load_pins = load_pins;
        sir.instance_bits = std::mem::take(&mut self.instances);
        sir.instance_bits.shrink_to_fit();
        sir.instance_refs = std::mem::take(&mut self.instance_refs);
        sir.instance_refs.shrink_to_fit();
        sir.instance_types = std::mem::take(&mut self.instance_types);
        sir.index_pins();
        sir.sdc_cells = std::mem::take(&mut self.sdc_cells);
        sir
    }
}
