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

/// Domain of an output port: the clock that captures it outside the design.
#[derive(Clone, Debug)]
pub struct OutputDomain {
    pub clock: String,
    pub obj: Obj,
    pub loc: Loc,
    /// Derived from `set_output_delay -clock` (an explicit
    /// `q3_cdc_output_domain` wins).
    pub from_delay: bool,
    /// The `set_output_delay` value in picoseconds (`None` for
    /// `q3_cdc_output_domain`).
    pub delay_ps: Option<i64>,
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

/// Kind of a timing exception and its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExcKind {
    /// `set_false_path`; `setup`/`hold` say which checks it removes (both
    /// unless `-setup` or `-hold` is given).
    FalsePath { setup: bool, hold: bool },
    /// `set_max_delay`, delay in picoseconds.
    MaxDelay { delay_ps: i64, datapath_only: bool },
    /// `set_min_delay`, delay in picoseconds.
    MinDelay { delay_ps: i64 },
    /// `set_multicycle_path`: the multiplier, the check it applies to
    /// (`-setup` unless `-hold` is given) and its reference clock (`-start`
    /// for the launch clock, the capture clock otherwise).
    Multicycle { mult: i64, hold: bool, start: bool },
}

/// One endpoint list of an exception (`-from` or `-to`).
/// `None`: the option was not given (any object); `Some(v)`: the objects it
/// names (empty when none of its patterns matched: the exception then
/// matches no path).
pub type ExcObjs = Option<Vec<Obj>>;

/// A timing exception (`set_false_path`, `set_max_delay`, `set_min_delay`,
/// `set_multicycle_path`). `-rise_*`/`-fall_*` forms are folded into the
/// plain ones. A timing exception never makes a crossing safe: it declares
/// clock relations (clock-to-clock false paths) and feeds the constraint
/// validation (SDC-V01..V06).
#[derive(Clone, Debug)]
pub struct Exception {
    pub kind: ExcKind,
    pub from: ExcObjs,
    /// `-through` lists in order; a path must pass through one object of
    /// each list, in this order.
    pub through: Vec<Vec<Obj>>,
    pub to: ExcObjs,
    pub loc: Loc,
}

impl Exception {
    /// The SDC command that declared it.
    pub fn command(&self) -> &'static str {
        match self.kind {
            ExcKind::FalsePath { .. } => "set_false_path",
            ExcKind::MaxDelay { .. } => "set_max_delay",
            ExcKind::MinDelay { .. } => "set_min_delay",
            ExcKind::Multicycle { .. } => "set_multicycle_path",
        }
    }

    /// Clock-to-clock form: `-from` and `-to` both name clocks only and
    /// there is no `-through`. Returns (from clocks, to clocks).
    pub fn clock_pair(&self) -> Option<(Vec<&str>, Vec<&str>)> {
        fn clocks(v: &ExcObjs) -> Option<Vec<&str>> {
            let v = v.as_ref()?;
            (!v.is_empty() && v.iter().all(|o| o.kind == ObjKind::Clock))
                .then(|| v.iter().map(|o| o.name.as_str()).collect())
        }
        if !self.through.is_empty() {
            return None;
        }
        Some((clocks(&self.from)?, clocks(&self.to)?))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Constraints {
    pub clocks: Vec<ClockDef>,
    pub groups: Vec<ClockGroups>,
    pub case_analysis: Vec<CaseAnalysis>,
    pub statics: Vec<StaticDecl>,
    pub input_domains: Vec<InputDomain>,
    pub output_domains: Vec<OutputDomain>,
    pub sync_cells: Vec<SyncCellDecl>,
    pub min_stages: Vec<MinStages>,
    pub waivers: Vec<Waiver>,
    pub fifos: Vec<FifoDecl>,
    /// Timing exceptions in source order.
    pub exceptions: Vec<Exception>,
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
