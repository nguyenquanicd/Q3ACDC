//! Design facts for SDC collections: object attributes (`-filter`,
//! `get_attribute`), `-of_objects` relations and `all_registers`. Everything
//! is computed on demand; a run whose SDC asks for none of it pays nothing.

use crate::index::NameIndex;
use crate::model::*;
use q3acdc_base::FastMap as HashMap;
use q3acdc_sdc::{Obj, ObjKind, Register};

fn leaf(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

fn flag(b: bool) -> String {
    if b { "true" } else { "false" }.to_string()
}

impl Sir {
    /// SDC-form name of a cell (instance) given by its internal name.
    fn sdc_cell_name<'a>(&'a self, name: &'a str) -> &'a str {
        self.sdc_cells.get(name).map_or(name, |s| s.as_str())
    }

    /// SDC-form name of a pin `inst.path/PIN`.
    fn sdc_pin_name(&self, name: &str) -> String {
        if let Some(s) = self.sdc_pins.get(name) {
            return s.clone();
        }
        match name.rsplit_once('/') {
            Some((cell, pin)) => format!("{}/{pin}", self.sdc_cell_name(cell)),
            None => name.to_string(),
        }
    }

    /// The type of an instance and whether it is hierarchical; `None` when
    /// `name` is not an instance.
    fn instance_ref(&self, name: &str) -> Option<(&str, bool)> {
        let is_inst = |id: u32| {
            self.instance_bits
                .get((id >> 6) as usize)
                .is_some_and(|w| (w >> (id & 63)) & 1 == 1)
        };
        let cell = self.cell_by_name(name);
        let id = match cell
            .map(|c| { self.cells[c as usize].name }.0)
            .filter(|&id| is_inst(id))
        {
            Some(id) => id,
            None => {
                let (ids, ix) = self.instance_index.get_or_init(|| {
                    let mut ids = Vec::new();
                    for (w, &bits) in self.instance_bits.iter().enumerate() {
                        let mut b = bits;
                        while b != 0 {
                            ids.push(w as u32 * 64 + b.trailing_zeros());
                            b &= b - 1;
                        }
                    }
                    let ix = NameIndex::build(
                        0..ids.len() as u32,
                        |k| self.cell_names.get(ids[k as usize]),
                        false,
                    );
                    (ids, ix)
                });
                ids[ix.get(name, |k| self.cell_names.get(ids[k as usize]))? as usize]
            }
        };
        if let Ok(k) = self.instance_refs.binary_search_by_key(&id, |e| e.0) {
            let r = self.instance_refs[k].1;
            return Some((
                self.instance_types.get(Sym::from_raw(r & !INSTANCE_HIER)),
                r & INSTANCE_HIER != 0,
            ));
        }
        cell.map(|c| (self.cell_type(c), false))
    }

    /// Role and net of a pin of a leaf cell, looked up through the cell's layout.
    fn leaf_pin(&self, name: &str) -> Option<(Role, u32)> {
        let (cell, pin) = name.rsplit_once('/')?;
        let c = self.cell_by_name(cell)?;
        self.pins_of(c)
            .map(|(_, p)| p)
            .find(|p| self.sym(p.name()) == pin)
            .map(|p| (p.role(), p.net))
    }

    /// The net of a pin: an instance pin of the netlist, or a leaf cell's pin.
    fn any_pin_net(&self, name: &str) -> Option<u32> {
        self.pin_net_by_name(name)
            .or_else(|| self.leaf_pin(name).map(|(_, n)| n))
            .filter(|&n| n != NONE)
    }

    /// Whether cell `c` is `inst` or lies inside it.
    fn cell_inside(&self, c: u32, inst: &str) -> bool {
        let n = self.cell_name(c);
        n == inst
            || (n.len() > inst.len() && n.starts_with(inst) && n[inst.len()..].starts_with('.'))
    }

    pub(crate) fn sdc_attribute(&self, obj: &Obj, attr: &str) -> Option<String> {
        let name = obj.name.as_str();
        match obj.kind {
            ObjKind::Port => {
                let mut dir = (false, false);
                for (n, c, _) in &self.ports {
                    if n == name {
                        match self.cells[*c as usize].kind {
                            CellKind::InPort => dir.0 = true,
                            CellKind::OutPort => dir.1 = true,
                            _ => {}
                        }
                    }
                }
                if dir == (false, false) {
                    return None;
                }
                match attr {
                    "full_name" | "name" | "base_name" => Some(name.to_string()),
                    "direction" | "port_direction" => Some(
                        match dir {
                            (true, true) => "inout",
                            (true, false) => "in",
                            _ => "out",
                        }
                        .to_string(),
                    ),
                    _ => None,
                }
            }
            ObjKind::Cell => {
                let inst = self.instance_ref(name);
                let cell = self.cell_by_name(name);
                if inst.is_none() && cell.is_none() {
                    return None;
                }
                match attr {
                    "full_name" => Some(self.sdc_cell_name(name).to_string()),
                    "name" | "base_name" => Some(leaf(self.sdc_cell_name(name)).to_string()),
                    "ref_name" => match inst {
                        Some((ty, _)) => Some(ty.to_string()),
                        None => cell.map(|c| self.cell_type(c).to_string()),
                    },
                    "is_hierarchical" => Some(flag(inst.is_some_and(|(_, h)| h))),
                    "is_sequential" => Some(flag(
                        inst.is_none_or(|(_, h)| !h)
                            && cell
                                .is_some_and(|c| { self.cells[c as usize].kind }.is_sequential()),
                    )),
                    _ => None,
                }
            }
            ObjKind::Pin => {
                let net = self.any_pin_net(name)?;
                let inst = name.rsplit_once('/').map_or(name, |x| x.0);
                match attr {
                    "full_name" => Some(self.sdc_pin_name(name)),
                    "name" | "base_name" | "lib_pin_name" => Some(leaf(name).to_string()),
                    "direction" | "pin_direction" => {
                        let out = match self.leaf_pin(name) {
                            Some((r, _)) => r.is_driver(),
                            None => {
                                let d = self.net_driver[net as usize];
                                d != NONE && self.cell_inside(self.pin_cell(d), inst)
                            }
                        };
                        Some(if out { "out" } else { "in" }.to_string())
                    }
                    "is_clock_pin" => {
                        let clk = |r: Role| matches!(r, Role::Clk | Role::Gate);
                        Some(flag(match self.leaf_pin(name) {
                            Some((r, _)) => clk(r),
                            None => self.loads(net).iter().any(|&lp| {
                                clk(self.pin(lp as usize).role())
                                    && self.cell_inside(self.pin_cell(lp), inst)
                            }),
                        }))
                    }
                    _ => None,
                }
            }
            ObjKind::Net => {
                self.net_by_name(name)?;
                let sdc = self.sdc_nets.get(name).map_or(name, |s| s.as_str());
                match attr {
                    "full_name" => Some(sdc.to_string()),
                    "name" | "base_name" => Some(leaf(sdc).to_string()),
                    _ => None,
                }
            }
            ObjKind::Clock => None,
        }
    }

    /// Pins of a cell (`cell/PIN`), sorted.
    fn cell_pin_names(&self, cell: &str) -> Vec<String> {
        let prefix = format!("{cell}/");
        let mut out: Vec<String> = self
            .inst_pin_net
            .keys()
            .filter(|k| k.starts_with(&prefix) && !k[prefix.len()..].contains('/'))
            .cloned()
            .collect();
        if let Some(c) = self.cell_by_name(cell) {
            for (_, p) in self.pins_of(c) {
                if p.net != NONE {
                    out.push(format!("{prefix}{}", self.sym(p.name())));
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Pins on net `n` (instance pins and pins of named leaf cells), sorted.
    fn net_pin_names(&self, n: u32) -> Vec<String> {
        let mut out: Vec<String> = self
            .inst_pin_net
            .iter()
            .filter(|&(_, &v)| v == n)
            .map(|(k, _)| k.clone())
            .collect();
        let d = self.net_driver[n as usize];
        let pins = (d != NONE)
            .then_some(d)
            .into_iter()
            .chain(self.loads(n).iter().copied());
        for p in pins {
            let c = self.pin_cell(p);
            if self.cells[c as usize].is_internal()
                || matches!(
                    self.cells[c as usize].kind,
                    CellKind::InPort | CellKind::OutPort
                )
            {
                continue;
            }
            out.push(format!(
                "{}/{}",
                self.cell_name(c),
                self.pin_name(p as usize)
            ));
        }
        out.sort();
        out.dedup();
        out
    }

    pub(crate) fn sdc_of_objects(&self, obj: &Obj, to: ObjKind) -> Option<Vec<String>> {
        let name = obj.name.as_str();
        let sorted = |mut v: Vec<String>| {
            v.sort();
            v.dedup();
            v
        };
        Some(match (obj.kind, to) {
            (ObjKind::Pin, ObjKind::Cell) => match name.rsplit_once('/') {
                Some((c, _))
                    if self.instance_ref(c).is_some() || self.cell_by_name(c).is_some() =>
                {
                    vec![c.to_string()]
                }
                _ => vec![],
            },
            (ObjKind::Pin, ObjKind::Net) => self
                .any_pin_net(name)
                .map(|n| vec![self.net_name(n).to_string()])
                .unwrap_or_default(),
            (ObjKind::Cell, ObjKind::Pin) => self.cell_pin_names(name),
            (ObjKind::Cell, ObjKind::Net) => sorted(
                self.cell_pin_names(name)
                    .iter()
                    .filter_map(|p| self.any_pin_net(p))
                    .map(|n| self.net_name(n).to_string())
                    .collect(),
            ),
            (ObjKind::Net, ObjKind::Pin) => match self.net_by_name(name) {
                Some(n) => self.net_pin_names(n),
                None => vec![],
            },
            (ObjKind::Net, ObjKind::Cell) => match self.net_by_name(name) {
                Some(n) => sorted(
                    self.net_pin_names(n)
                        .iter()
                        .filter_map(|p| p.rsplit_once('/').map(|x| x.0.to_string()))
                        .collect(),
                ),
                None => vec![],
            },
            (ObjKind::Port, ObjKind::Net) => self
                .port_net(name)
                .filter(|&n| n != NONE)
                .map(|n| vec![self.net_name(n).to_string()])
                .unwrap_or_default(),
            (ObjKind::Net, ObjKind::Port) => match self.net_by_name(name) {
                Some(n) => sorted(
                    self.ports
                        .iter()
                        .filter(|p| p.2 == n)
                        .map(|p| p.0.clone())
                        .collect(),
                ),
                None => vec![],
            },
            _ => return None,
        })
    }

    pub(crate) fn sdc_registers(&self) -> Vec<Register> {
        let mut out = Vec::new();
        for c in self.sequential_cells() {
            if self.cells[c as usize].is_internal() {
                continue;
            }
            let name = self.cell_name(c).to_string();
            let mut r = Register {
                edge: !matches!(self.cells[c as usize].kind, CellKind::Latch { .. }),
                clock_pins: Vec::new(),
                data_pins: Vec::new(),
                output_pins: Vec::new(),
                name,
            };
            for (_, p) in self.pins_of(c) {
                let pin = format!("{}/{}", r.name, self.sym(p.name()));
                match p.role() {
                    Role::Clk | Role::Gate => r.clock_pins.push(pin),
                    Role::D => r.data_pins.push(pin),
                    Role::Q => r.output_pins.push(pin),
                    _ => {}
                }
            }
            out.push(r);
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    fn obj_net(&self, o: &Obj) -> Option<u32> {
        match o.kind {
            ObjKind::Port => self.port_net(&o.name),
            ObjKind::Pin => self.any_pin_net(&o.name),
            ObjKind::Net => self.net_by_name(&o.name),
            _ => None,
        }
        .filter(|&n| n != NONE)
    }

    pub(crate) fn sdc_registers_clocked_by(&self, targets: &[Obj], stops: &[Obj]) -> Vec<String> {
        let tnets: Vec<u32> = targets.iter().filter_map(|o| self.obj_net(o)).collect();
        let snets: Vec<u32> = stops
            .iter()
            .filter_map(|o| self.obj_net(o))
            .filter(|n| !tnets.contains(n))
            .collect();
        // memo: 1 = in progress (a loop: not reached), 2 = reached, 3 = not reached
        let mut memo: HashMap<u32, u8> = HashMap::default();
        let reached = |start: u32, memo: &mut HashMap<u32, u8>| -> bool {
            let mut stack: Vec<(u32, bool)> = vec![(start, false)];
            while let Some((n, expanded)) = stack.pop() {
                if expanded {
                    let ins = self.clock_inputs(n);
                    let r = ins.iter().any(|i| memo.get(i) == Some(&2));
                    memo.insert(n, if r { 2 } else { 3 });
                    continue;
                }
                if memo.contains_key(&n) {
                    continue;
                }
                if tnets.contains(&n) {
                    memo.insert(n, 2);
                    continue;
                }
                if snets.contains(&n) {
                    memo.insert(n, 3);
                    continue;
                }
                memo.insert(n, 1);
                stack.push((n, true));
                for i in self.clock_inputs(n) {
                    if !memo.contains_key(&i) {
                        stack.push((i, false));
                    }
                }
            }
            memo.get(&start) == Some(&2)
        };
        let mut out = Vec::new();
        for c in self.sequential_cells() {
            if self.cells[c as usize].is_internal() {
                continue;
            }
            let hit = self.pins_of(c).any(|(_, p)| {
                matches!(p.role(), Role::Clk | Role::Gate)
                    && p.net != NONE
                    && reached(p.net, &mut memo)
            });
            if hit {
                out.push(self.cell_name(c).to_string());
            }
        }
        out.sort();
        out
    }

    /// Nets one step back along a clock path from net `n`: through buffers,
    /// inverters, gates, mux data inputs and clock gates (not through
    /// sequential cells, ports or black boxes).
    fn clock_inputs(&self, n: u32) -> Vec<u32> {
        let Some(c) = self.driver_cell(n) else {
            return vec![];
        };
        let kind = self.cells[c as usize].kind;
        let mut v = Vec::new();
        for (_, p) in self.pins_of(c) {
            let take = match kind {
                CellKind::Comb(CombOp::Tie0 | CombOp::Tie1) => false,
                CellKind::Comb(_) => p.role() == Role::In,
                CellKind::Icg => p.role() == Role::Clk,
                _ => false,
            };
            if take && p.net != NONE {
                v.push(p.net);
            }
        }
        v
    }
}
