//! S-IR data model: cells, pins, nets (CSR loads) and name lookup tables.

use q3acdc_base::FastMap as HashMap;
use q3acdc_sdc::ObjectDb;
use q3acdc_text::glob::glob_match;
use q3acdc_text::{Loc, LocTable};

pub use crate::names::{Interner, Names, Sym};

pub const NONE: u32 = u32::MAX;

/// Flag bit in `Sir::instance_refs`: a hierarchical instance.
pub const INSTANCE_HIER: u32 = 1 << 31;

/// A pin or cell-type name: borrowed for primitives, owned otherwise.
pub type Name = std::borrow::Cow<'static, str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CombOp {
    Tie0,
    Tie1,
    Buf,
    Inv,
    And,
    Or,
    Xor,
    Nand,
    Nor,
    Xnor,
    /// inputs: In(A), In(B), Sel(S); Y = S ? B : A
    Mux2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CellKind {
    InPort,
    OutPort,
    Comb(CombOp),
    Flop {
        neg: bool,
    },
    Latch {
        active_low: bool,
    },
    Icg,
    /// Synchronizer cell (stage count saturated at 255).
    Sync {
        stages: u8,
    },
    Blackbox,
}

impl CellKind {
    pub fn is_sequential(&self) -> bool {
        matches!(
            self,
            CellKind::Flop { .. } | CellKind::Latch { .. } | CellKind::Sync { .. }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// Combinational data input (ordered).
    In,
    /// Mux select.
    Sel,
    /// Combinational / port / ICG output.
    Out,
    Clk,
    D,
    En,
    Rst {
        active_low: bool,
    },
    Set {
        active_low: bool,
    },
    Q,
    /// Latch gate.
    Gate,
    /// ICG test enable.
    Te,
    /// Blackbox pin acting as input.
    BbIn,
    /// Blackbox pin acting as output (no other driver on its net).
    BbOut,
}

impl Role {
    pub fn is_driver(&self) -> bool {
        matches!(self, Role::Out | Role::Q | Role::BbOut)
    }
}

/// 8 bytes: there are about three pins per cell. The pin name (a `Sym`,
/// below 2^24) and the role share one word; read them with [`Pin::name`]
/// and [`Pin::role`]. A pin's cell is not stored: the pins of a cell are
/// contiguous, so `Sir::pin_cell` finds it.
#[derive(Clone, Copy)]
pub struct Pin {
    pub(crate) tag: u32,
    pub net: u32,
}

/// Distinct pin names and cell types the S-IR can hold.
pub const MAX_SYMS: u32 = 1 << 24;

impl Pin {
    pub fn new(role: Role, name: Sym, net: u32) -> Pin {
        debug_assert!(name.raw() < MAX_SYMS);
        Pin {
            tag: (name.raw() << 8) | u32::from(role.code()),
            net,
        }
    }
    /// Pin name; read it with `Sir::sym` or `Sir::pin_name`.
    pub fn name(&self) -> Sym {
        Sym::from_raw(self.tag >> 8)
    }
    pub fn role(&self) -> Role {
        Role::from_code(self.tag as u8)
    }
    pub(crate) fn set_role(&mut self, r: Role) {
        self.tag = (self.tag & !0xFF) | u32::from(r.code());
    }
}

impl std::fmt::Debug for Pin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pin")
            .field("role", &self.role())
            .field("name", &self.name())
            .field("net", &self.net)
            .finish()
    }
}

impl Role {
    fn code(self) -> u8 {
        match self {
            Role::In => 0,
            Role::Sel => 1,
            Role::Out => 2,
            Role::Clk => 3,
            Role::D => 4,
            Role::En => 5,
            Role::Rst { active_low } => 6 + u8::from(active_low),
            Role::Set { active_low } => 8 + u8::from(active_low),
            Role::Q => 10,
            Role::Gate => 11,
            Role::Te => 12,
            Role::BbIn => 13,
            Role::BbOut => 14,
        }
    }
    fn from_code(c: u8) -> Role {
        match c {
            0 => Role::In,
            1 => Role::Sel,
            2 => Role::Out,
            3 => Role::Clk,
            4 => Role::D,
            5 => Role::En,
            6 | 7 => Role::Rst { active_low: c == 7 },
            8 | 9 => Role::Set { active_low: c == 9 },
            10 => Role::Q,
            11 => Role::Gate,
            12 => Role::Te,
            13 => Role::BbIn,
            _ => Role::BbOut,
        }
    }
}

/// Index of a cell's name in `Sir::cell_names` (deliberately not `Display`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CellName(pub u32);

/// Packed to 14 bytes (the location lives in `Sir::cell_locs`). Read fields by value; a reference to a
/// field is not allowed.
#[derive(Clone, Copy, Debug)]
#[repr(C, packed)]
pub struct Cell {
    pub kind: CellKind,
    /// Hierarchical instance name (internal form, `.` separated): index into
    /// `Sir::cell_names`; read it with `Sir::cell_name`.
    pub name: CellName,
    /// Pin layout (an index into `Sir::layouts`: the cell type and its pins'
    /// names and roles), and in bit 31 whether the cell is internal; read them
    /// with `Sir::cell_type_sym` and [`Cell::is_internal`]. While the S-IR is
    /// built it holds the type `Sym` instead.
    pub(crate) lay: u32,
    /// First pin; the pins run to the next cell's `pin_start` (or the end).
    pub pin_start: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Sir {
    pub top: String,
    pub cells: Vec<Cell>,
    /// Distinct pin layouts of the cells (type, then each pin's name and role
    /// in order): a pin stores only its net, its name and role come from its
    /// cell's layout. Read pins with `Sir::pin`.
    pub layouts: Vec<PinLayout>,
    /// Where each cell is instantiated: read it with `Sir::cell_loc`.
    pub cell_locs: LocTable,
    pub cell_names: Names,
    /// Net of every pin (pins of a cell are contiguous): see `Sir::pin`.
    pub pin_nets: Vec<u32>,
    /// Pin -> cell, as a rank query: bit `p` is set when pin `p` is the
    /// first pin of a cell, and `pin_rank[w]` counts the bits before word
    /// `w` (see `Sir::pin_cell`).
    pub(crate) pin_starts: Vec<u64>,
    pub(crate) pin_rank: Vec<u32>,
    /// Cells with no pins break the rank count: then a direct map is kept.
    pub(crate) pin_cell_map: Option<Vec<u32>>,
    /// Pin names and cell types.
    pub syms: Interner,
    /// Primary net names: name `n` is that of net `n`. Use `net_name`.
    pub net_names: Names,
    /// Further names (aliases) of the few nets that have them, nets in order:
    /// `alias_ends` holds `(net, end)`, the aliases of `net` running from the
    /// previous entry's end to `end`. Use `net_aliases`.
    pub net_alias_names: Names,
    pub alias_ends: Vec<(u32, u32)>,
    /// Per net: driver pin (first, NONE if undriven), loc.
    pub net_driver: Vec<u32>,
    /// Per net: read it with `Sir::net_loc`.
    pub net_locs: LocTable,
    /// All driver pins per net (len > 1 means multiple drivers).
    /// Nets with more than one driver, one bit per net: see
    /// `Sir::net_multi_driven` (a net with none has `net_driver` NONE).
    pub(crate) net_multi: Vec<u64>,
    /// CSR loads: pins `load_pins[load_off[n]..load_off[n+1]]` read net `n`.
    pub load_off: Vec<u32>,
    pub load_pins: Vec<u32>,
    /// Top-level port bits: (name, cell, net).
    pub ports: Vec<(String, u32, u32)>,
    // ---- lookup tables (internal names); never iterated for output order ----
    /// Net name (any alias) -> net; use `net_by_name`.
    /// Built on the first lookup (many runs never look a name up).
    pub(crate) net_index: std::sync::OnceLock<crate::index::NameIndex>,
    /// Cell name -> first cell of that name (ports excluded); use `cell_by_name`.
    pub(crate) cell_index: std::sync::OnceLock<crate::index::NameIndex>,
    /// `inst.path/PIN` -> net (instance pins as written in the netlist).
    pub inst_pin_net: HashMap<String, u32>,
    /// Every instance (module, primitive, Liberty, blackbox), internal names:
    /// bit `i` is set when `cell_names` entry `i` names an instance (entries
    /// are pushed in pre-order). Read with `instance_names`.
    pub(crate) instance_bits: Vec<u64>,
    /// `(cell_names index, type)` of the instances whose type is not the
    /// type of their own cell, sorted: module instances and block models
    /// (bit 31 of the type, [`INSTANCE_HIER`], set) and lowered Liberty cells.
    /// The type is a `Sym` of `instance_types`.
    pub(crate) instance_refs: Vec<(u32, u32)>,
    pub(crate) instance_types: Interner,
    /// Instance name -> `cell_names` index (the instances, and the index);
    /// built on the first SDC attribute query that needs it.
    pub(crate) instance_index: std::sync::OnceLock<(Vec<u32>, crate::index::NameIndex)>,
    // ---- internal name -> SDC-form name (`/` hierarchy), stored only when
    // the two differ (hierarchical objects); flat names cost nothing ----
    pub sdc_cells: HashMap<String, String>,
    pub sdc_nets: HashMap<String, String>,
    pub sdc_pins: HashMap<String, String>,
}

/// A cell type with the names and roles of its pins, in pin order.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PinLayout {
    pub ty: Sym,
    /// Each pin's name and role, packed as in [`Pin`].
    pub(crate) tags: Box<[u32]>,
}

impl Cell {
    /// Generated node (Liberty function lowering, constants); named per rule L6.
    pub fn is_internal(&self) -> bool {
        self.lay >> 31 == 1
    }
    pub(crate) fn layout(&self) -> usize {
        (self.lay & !(1 << 31)) as usize
    }
}

impl Sir {
    /// Pin `p`: its net, and the name and role its cell's layout gives it.
    #[inline]
    pub fn pin(&self, p: usize) -> Pin {
        let c = self.pin_cell(p as u32) as usize;
        let cell = self.cells[c];
        let k = p - cell.pin_start as usize;
        Pin {
            tag: self.layouts[cell.layout()].tags[k],
            net: self.pin_nets[p],
        }
    }
    /// The net of pin `p`.
    #[inline]
    pub fn pin_net(&self, p: usize) -> u32 {
        self.pin_nets[p]
    }
    pub fn pin_count(&self) -> usize {
        self.pin_nets.len()
    }
    /// The pins of cell `c`, in order.
    pub fn pins_of(&self, c: u32) -> impl Iterator<Item = (usize, Pin)> + '_ {
        let r = self.cell_pins(c);
        let tags = self.cell_tags(c);
        r.zip(tags.iter()).map(|(p, &tag)| {
            (
                p,
                Pin {
                    tag,
                    net: self.pin_nets[p],
                },
            )
        })
    }
    #[inline]
    pub(crate) fn cell_tags(&self, c: u32) -> &[u32] {
        &self.layouts[self.cells[c as usize].layout()].tags
    }
    /// The type of cell `c`; read it with `Sir::sym`.
    pub fn cell_type_sym(&self, c: u32) -> Sym {
        self.layouts[self.cells[c as usize].layout()].ty
    }
    /// Whether net `n` has more than one driver.
    pub fn net_multi_driven(&self, n: u32) -> bool {
        self.net_multi
            .get((n >> 6) as usize)
            .is_some_and(|w| w >> (n & 63) & 1 == 1)
    }
    /// The cell that pin `p` belongs to.
    #[inline]
    pub fn pin_cell(&self, p: u32) -> u32 {
        if let Some(m) = &self.pin_cell_map {
            return m[p as usize];
        }
        let (w, b) = ((p >> 6) as usize, p & 63);
        let below = self.pin_starts[w] & (u64::MAX >> (63 - b));
        self.pin_rank[w] + below.count_ones() - 1
    }
    /// Build the pin -> cell lookup (after `cells` and `pins` are final).
    pub(crate) fn index_pins(&mut self) {
        let np = self.pin_nets.len();
        let mut starts = vec![0u64; np.div_ceil(64)];
        let mut empty = false;
        for (i, c) in self.cells.iter().enumerate() {
            let st = c.pin_start as usize;
            let end = self.cells.get(i + 1).map_or(np, |n| n.pin_start as usize);
            if st == end {
                empty = true;
            } else {
                starts[st >> 6] |= 1 << (st & 63);
            }
        }
        if empty {
            let mut m = vec![0u32; np];
            for (i, c) in self.cells.iter().enumerate() {
                let st = c.pin_start as usize;
                let end = self.cells.get(i + 1).map_or(np, |n| n.pin_start as usize);
                m[st..end].fill(i as u32);
            }
            self.pin_cell_map = Some(m);
            return;
        }
        let mut rank = Vec::with_capacity(starts.len());
        let mut acc = 0u32;
        for w in &starts {
            rank.push(acc);
            acc += w.count_ones();
        }
        self.pin_starts = starts;
        self.pin_rank = rank;
    }
    /// Where net `n` is declared.
    pub fn net_loc(&self, n: u32) -> Loc {
        self.net_locs.get(n as usize)
    }
    /// Where cell `c` is instantiated.
    pub fn cell_loc(&self, c: u32) -> Loc {
        self.cell_locs.get(c as usize)
    }
    /// The net with this internal name (any of its aliases).
    pub fn net_by_name(&self, name: &str) -> Option<u32> {
        // keys: a net id for a primary name, `net_count + j` for alias `j`;
        // nets in order, each net's names primary first, so a name repeated
        // across nets maps to the last net
        let nn = self.net_names.len() as u32;
        let ix = self.net_index.get_or_init(|| {
            crate::index::NameIndex::build(self.name_keys(), |k| self.key_name(k), true)
        });
        let k = ix.get(name, |k| self.key_name(k))?;
        if k < nn {
            return Some(k);
        }
        let j = k - nn;
        Some(self.alias_ends[self.alias_ends.partition_point(|&(_, e)| e <= j)].0)
    }
    fn key_name(&self, k: u32) -> &str {
        let nn = self.net_names.len() as u32;
        if k < nn {
            self.net_names.get(k)
        } else {
            self.net_alias_names.get(k - nn)
        }
    }
    /// Name keys (see `net_by_name`) of every net in order, primary first.
    fn name_keys(&self) -> impl Iterator<Item = u32> + Clone + '_ {
        let nn = self.net_names.len() as u32;
        (0..nn).flat_map(move |n| {
            let r = self.alias_range(n);
            std::iter::once(n).chain(r.map(move |j| nn + j))
        })
    }
    /// Positions in `net_alias_names` of the aliases of net `n`.
    fn alias_range(&self, n: u32) -> std::ops::Range<u32> {
        if self.alias_ends.is_empty() {
            return 0..0;
        }
        let i = self.alias_ends.partition_point(|&(m, _)| m < n);
        match self.alias_ends.get(i) {
            Some(&(m, end)) if m == n => {
                let start = if i == 0 { 0 } else { self.alias_ends[i - 1].1 };
                start..end
            }
            _ => 0..0,
        }
    }
    /// The cell with this internal name (top-level port cells excluded).
    pub fn cell_by_name(&self, name: &str) -> Option<u32> {
        let ix = self.cell_index.get_or_init(|| {
            crate::index::NameIndex::build(
                (0..self.cells.len() as u32).filter(|&i| {
                    !matches!(
                        self.cells[i as usize].kind,
                        CellKind::InPort | CellKind::OutPort
                    )
                }),
                |id| self.cell_name(id),
                false,
            )
        });
        ix.get(name, |id| self.cell_name(id))
    }
    pub fn net_count(&self) -> usize {
        self.net_names.len()
    }
    /// Primary name of a net.
    pub fn net_name(&self, n: u32) -> &str {
        self.net_names.get(n)
    }
    /// Every name of a net, primary first.
    pub fn net_aliases(&self, n: u32) -> impl Iterator<Item = &str> + '_ {
        std::iter::once(self.net_names.get(n))
            .chain(self.alias_range(n).map(|j| self.net_alias_names.get(j)))
    }
    pub fn cell_name(&self, c: u32) -> &str {
        self.cell_names.get(self.cells[c as usize].name.0)
    }
    /// Every instance name (module, primitive, Liberty, blackbox), pre-order.
    pub fn instance_names(&self) -> impl Iterator<Item = &str> + '_ {
        self.instance_bits
            .iter()
            .enumerate()
            .flat_map(|(w, &bits)| {
                let mut b = bits;
                std::iter::from_fn(move || {
                    (b != 0).then(|| {
                        let i = b.trailing_zeros();
                        b &= b - 1;
                        (w as u32) * 64 + i
                    })
                })
            })
            .map(|i| self.cell_names.get(i))
    }
    /// Name of a cell given by reference.
    pub fn name_of(&self, cell: &Cell) -> &str {
        self.cell_names.get(cell.name.0)
    }
    pub fn cell_type(&self, c: u32) -> &str {
        self.syms.get(self.cell_type_sym(c))
    }
    pub fn sym(&self, y: Sym) -> &str {
        self.syms.get(y)
    }
    pub fn pin_name(&self, p: usize) -> &str {
        self.syms.get(self.pin(p).name())
    }
    pub fn loads(&self, n: u32) -> &[u32] {
        let n = n as usize;
        &self.load_pins[self.load_off[n] as usize..self.load_off[n + 1] as usize]
    }
    pub fn cell_pins(&self, c: u32) -> std::ops::Range<usize> {
        let c = c as usize;
        let end = self
            .cells
            .get(c + 1)
            .map_or(self.pin_nets.len(), |n| n.pin_start as usize);
        self.cells[c].pin_start as usize..end
    }
    pub fn pin_of(&self, c: u32, role: Role) -> Option<u32> {
        let st = self.cells[c as usize].pin_start;
        self.cell_tags(c)
            .iter()
            .position(|&t| Role::from_code(t as u8) == role)
            .map(|k| st + k as u32)
    }
    pub fn net_of(&self, c: u32, role: Role) -> u32 {
        self.pin_of(c, role)
            .map(|p| self.pin_nets[p as usize])
            .unwrap_or(NONE)
    }
    /// Output net of a cell (Out, Q or first BbOut).
    pub fn out_net(&self, c: u32) -> u32 {
        let st = self.cells[c as usize].pin_start as usize;
        self.cell_tags(c)
            .iter()
            .position(|&t| Role::from_code(t as u8).is_driver())
            .map(|k| self.pin_nets[st + k])
            .unwrap_or(NONE)
    }
    pub fn driver_cell(&self, n: u32) -> Option<u32> {
        let d = self.net_driver[n as usize];
        (d != NONE).then(|| self.pin_cell(d))
    }
    /// Find a pin by its instance pin name (`inst.path/PIN`).
    pub fn pin_net_by_name(&self, name: &str) -> Option<u32> {
        if let Some(&n) = self.inst_pin_net.get(name) {
            return Some(n);
        }
        // primitive cell pins are not stored as strings: resolve through the cell
        let (cell, pin) = name.rsplit_once('/')?;
        let c = self.cell_by_name(cell)?;
        if !self.is_primitive_instance(c) {
            return None;
        }
        self.pins_of(c)
            .map(|(_, p)| p)
            .find(|p| self.sym(p.name()) == pin && p.net != NONE)
            .map(|p| p.net)
    }
    /// A user instance of a built-in `q3_*` primitive (one cell, pins named as in the netlist).
    pub fn is_primitive_instance(&self, c: u32) -> bool {
        !self.cells[c as usize].is_internal() && self.cell_type(c).starts_with("q3_")
    }
    pub fn port_net(&self, name: &str) -> Option<u32> {
        self.ports.iter().find(|p| p.0 == name).map(|p| p.2)
    }
    pub fn sequential_cells(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.cells.len() as u32).filter(|&c| { self.cells[c as usize].kind }.is_sequential())
    }
}

fn leaf(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

/// Match `pattern` against the SDC form of every internal name in `names`;
/// results are internal names, sorted (deterministic regardless of hashing).
fn query<'a>(
    names: impl Iterator<Item = &'a str>,
    alias: &HashMap<String, String>,
    pattern: &str,
    hier: bool,
) -> Vec<String> {
    let mut out: Vec<String> = names
        .filter(|int| {
            let sdc = alias.get(*int).map_or(*int, |s| s.as_str());
            glob_match(pattern, sdc) || (hier && glob_match(pattern, leaf(sdc)))
        })
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

impl ObjectDb for Sir {
    fn ports(&self, pattern: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (name, _, _) in &self.ports {
            let base = name.split('[').next().unwrap_or(name);
            if (glob_match(pattern, name) || glob_match(pattern, base)) && !out.contains(name) {
                out.push(name.clone());
            }
        }
        out.sort();
        out
    }
    fn cells(&self, pattern: &str, hier: bool) -> Vec<String> {
        query(self.instance_names(), &self.sdc_cells, pattern, hier)
    }
    fn pins(&self, pattern: &str, hier: bool) -> Vec<String> {
        let mut out = query(
            self.inst_pin_net.keys().map(|k| k.as_str()),
            &self.sdc_pins,
            pattern,
            hier,
        );
        // primitive pins, named on demand: `cell/PIN` (SDC form uses the cell's SDC name)
        for c in 0..self.cells.len() as u32 {
            if !self.is_primitive_instance(c) {
                continue;
            }
            let name = self.cell_name(c);
            let sdc_cell = self.sdc_cells.get(name).map_or(name, |s| s.as_str());
            for p in self.cell_pins(c) {
                let pin = self.pin(p);
                if pin.net == NONE {
                    continue;
                }
                let pn = self.sym(pin.name());
                let sdc = format!("{sdc_cell}/{pn}");
                if glob_match(pattern, &sdc) || (hier && glob_match(pattern, leaf(&sdc))) {
                    out.push(format!("{name}/{pn}"));
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }
    fn nets(&self, pattern: &str, hier: bool) -> Vec<String> {
        query(
            self.name_keys().map(|k| self.key_name(k)),
            &self.sdc_nets,
            pattern,
            hier,
        )
    }
    fn attribute(&self, obj: &q3acdc_sdc::Obj, attr: &str) -> Option<String> {
        self.sdc_attribute(obj, attr)
    }
    fn of_objects(&self, obj: &q3acdc_sdc::Obj, to: q3acdc_sdc::ObjKind) -> Option<Vec<String>> {
        self.sdc_of_objects(obj, to)
    }
    fn registers(&self) -> Option<Vec<q3acdc_sdc::Register>> {
        Some(self.sdc_registers())
    }
    fn registers_clocked_by(
        &self,
        targets: &[q3acdc_sdc::Obj],
        stops: &[q3acdc_sdc::Obj],
    ) -> Option<Vec<String>> {
        Some(self.sdc_registers_clocked_by(targets, stops))
    }
}

impl Sir {
    /// Approximate heap bytes per component (diagnostics, `Q3ACDC_TIMING`).
    pub fn mem_report(&self) -> Vec<(&'static str, usize)> {
        use std::mem::size_of;
        vec![
            (
                "cells",
                self.cells.capacity() * size_of::<Cell>()
                    + self.cell_locs.heap_bytes()
                    + self.cell_names.heap_bytes(),
            ),
            (
                "pins",
                self.pin_nets.capacity() * 4
                    + self
                        .layouts
                        .iter()
                        .map(|l| l.tags.len() * 4 + 24)
                        .sum::<usize>()
                    + self.pin_starts.capacity() * 8
                    + self.pin_rank.capacity() * 4
                    + self.pin_cell_map.as_ref().map_or(0, |m| m.capacity() * 4),
            ),
            (
                "net_names",
                self.net_names.heap_bytes()
                    + self.net_alias_names.heap_bytes()
                    + self.alias_ends.capacity() * 8,
            ),
            ("net_loc", self.net_locs.heap_bytes()),
            (
                "net_arrays",
                (self.net_driver.capacity() + self.load_off.capacity() + self.load_pins.capacity())
                    * 4
                    + self.net_multi.capacity() * 8,
            ),
            (
                "inst_pin_net",
                self.inst_pin_net.capacity() * (size_of::<String>() + 12)
                    + self
                        .inst_pin_net
                        .keys()
                        .map(|k| k.capacity())
                        .sum::<usize>(),
            ),
            (
                "instances",
                self.instance_bits.capacity() * 8 + self.instance_refs.capacity() * 8,
            ),
            (
                "sdc_maps",
                [&self.sdc_cells, &self.sdc_nets, &self.sdc_pins]
                    .iter()
                    .map(|m| {
                        m.capacity() * 56
                            + m.iter()
                                .map(|(a, b)| a.capacity() + b.capacity())
                                .sum::<usize>()
                    })
                    .sum(),
            ),
            (
                "indexes",
                (self.net_index.get().map_or(0, |i| i.len())
                    + self.cell_index.get().map_or(0, |i| i.len()))
                    * 2
                    * 8,
            ),
        ]
    }
}

#[cfg(test)]
mod size_tests {
    use super::*;

    /// The S-IR's per-cell size (≤ 100 B/cell) rests on these record sizes.
    #[test]
    fn record_sizes() {
        assert_eq!(std::mem::size_of::<Pin>(), 8);
        assert_eq!(std::mem::size_of::<Cell>(), 14);
        assert_eq!(std::mem::size_of::<CellKind>(), 2);
        for r in [
            Role::In,
            Role::Sel,
            Role::Out,
            Role::Clk,
            Role::D,
            Role::En,
            Role::Rst { active_low: false },
            Role::Rst { active_low: true },
            Role::Set { active_low: false },
            Role::Set { active_low: true },
            Role::Q,
            Role::Gate,
            Role::Te,
            Role::BbIn,
            Role::BbOut,
        ] {
            let mut p = Pin::new(r, Sym::from_raw(MAX_SYMS - 1), 7);
            assert_eq!(
                (p.role(), p.name(), p.net),
                (r, Sym::from_raw(MAX_SYMS - 1), 7)
            );
            p.set_role(Role::Q);
            assert_eq!((p.role(), p.name()), (Role::Q, Sym::from_raw(MAX_SYMS - 1)));
        }
    }
}
