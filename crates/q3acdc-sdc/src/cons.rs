//! Constraint data collected by the interpreter.

use q3acdc_text::Loc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ObjKind {
    Port,
    Pin,
    Net,
    Cell,
    Clock,
}

impl ObjKind {
    pub fn prefix(&self) -> &'static str {
        match self {
            ObjKind::Port => "port",
            ObjKind::Pin => "pin",
            ObjKind::Net => "net",
            ObjKind::Cell => "cell",
            ObjKind::Clock => "clock",
        }
    }
}

/// A design object. `name` uses internal hierarchy form: instance path with `.`,
/// pins as `inst.path/PIN`, ports as bare names.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Obj {
    pub kind: ObjKind,
    pub name: String,
}

impl Obj {
    pub fn encode(&self) -> String {
        format!("{}:{}", self.kind.prefix(), self.name)
    }
    pub fn decode(s: &str) -> Option<Obj> {
        let (k, n) = s.split_once(':')?;
        let kind = match k {
            "port" => ObjKind::Port,
            "pin" => ObjKind::Pin,
            "net" => ObjKind::Net,
            "cell" => ObjKind::Cell,
            "clock" => ObjKind::Clock,
            _ => return None,
        };
        Some(Obj {
            kind,
            name: n.to_string(),
        })
    }
}

#[derive(Clone, Debug)]
pub struct GenInfo {
    pub source: Obj,
    pub master: Option<String>,
    pub divide_by: u64,
    pub multiply_by: u64,
    pub invert: bool,
}

#[derive(Clone, Debug)]
pub struct ClockDef {
    pub name: String,
    /// Period in picoseconds; for generated clocks derived later.
    pub period_ps: Option<i64>,
    pub targets: Vec<Obj>,
    pub generated: Option<GenInfo>,
    pub loc: Loc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    Asynchronous,
    Exclusive,
}

#[derive(Clone, Debug)]
pub struct ClockGroups {
    pub kind: GroupKind,
    pub groups: Vec<Vec<String>>,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct CaseAnalysis {
    pub value: bool,
    pub obj: Obj,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct StaticDecl {
    pub obj: Obj,
    pub loc: Loc,
}

/// `q3_cdc_waive`: findings matching every given glob are waived (kept in the
/// report, marked, and excluded from the exit status).
#[derive(Clone, Debug)]
pub struct Waiver {
    pub rule: String,
    /// Any source object (all objects but the last) must match.
    pub from: Option<String>,
    /// The destination object (the last one) must match.
    pub to: Option<String>,
    /// Any object must match.
    pub objects: Option<String>,
    pub reason: String,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct InputDomain {
    pub clock: String,
    pub obj: Obj,
    pub loc: Loc,
    /// Derived from `set_input_delay -clock` (an explicit `q3_cdc_input_domain` wins).
    pub from_delay: bool,
}

#[derive(Clone, Debug)]
pub struct SyncCellDecl {
    pub cell: String,
    pub stages: u32,
    pub clock_pin: String,
    pub data_pin: String,
    pub output_pin: String,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct MinStages {
    pub clock: String,
    pub stages: u32,
    pub loc: Loc,
}

/// `q3_cdc_fifo -memory <glob>`: reads of the matching memory (the register
/// name without its indices, e.g. `u_fifo.mem`) across clock domains are an
/// asynchronous FIFO, safe by declaration (CDC-S07).
#[derive(Clone, Debug)]
pub struct FifoDecl {
    pub memory: String,
    pub loc: Loc,
}

#[derive(Clone, Debug, Default)]
pub struct Constraints {
    pub clocks: Vec<ClockDef>,
    pub groups: Vec<ClockGroups>,
    pub case_analysis: Vec<CaseAnalysis>,
    pub statics: Vec<StaticDecl>,
    pub input_domains: Vec<InputDomain>,
    pub sync_cells: Vec<SyncCellDecl>,
    pub min_stages: Vec<MinStages>,
    pub waivers: Vec<Waiver>,
    pub fifos: Vec<FifoDecl>,
}

impl Constraints {
    pub fn clock(&self, name: &str) -> Option<&ClockDef> {
        self.clocks.iter().find(|c| c.name == name)
    }
}

/// A sequential element, as `all_registers` sees it (internal names).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Register {
    /// The cell (internal name).
    pub name: String,
    /// Edge-triggered (flip-flop or synchronizer cell); `false` for a latch.
    pub edge: bool,
    /// Pins as `cell/PIN`.
    pub clock_pins: Vec<String>,
    pub data_pins: Vec<String>,
    pub output_pins: Vec<String>,
}
