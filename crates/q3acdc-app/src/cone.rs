//! Fanin cone of one destination, for the GUI schematic (brainstorm §7 P3
//! "schematic cone").
//!
//! The cone follows spec §8.6: backward from the data pins of the
//! destination (`D`, and `E` of a flop) through combinational cells, ending
//! at sequential outputs, input ports, blackboxes and quasi-static nets.
//! Constant nets end a path without a node (they carry no crossing). Names are
//! the RTL/netlist names: nothing is renamed or merged (P0-PRD-06).

use q3acdc_domain::{Domains, PortDomain};
use q3acdc_sir::{CellKind, NONE, Role, Sir};
use q3acdc_text::json::Json;
use std::collections::{BTreeMap, VecDeque};

/// Cells drawn at most; a larger cone is cut and marked `truncated`.
pub const DEFAULT_MAX_CELLS: usize = 2000;

fn clocks_of(d: &Domains, c: u32) -> Vec<String> {
    let mut v: Vec<u32> = d.seq_clocks[c as usize].iter().map(|e| e.0).collect();
    v.sort();
    v.dedup();
    v.into_iter()
        .map(|k| d.clocks[k as usize].name.clone())
        .collect()
}

/// Cone of destination cell `dest` (a sequential cell, or an output port
/// with a declared domain) as JSON (`format` "q3acdc-cone").
/// With `taint`, every cell also gets the τ of its output (`"taint"`).
pub fn cone_json(
    sir: &Sir,
    d: &Domains,
    taint: Option<&q3acdc_cdc::taint::Taint>,
    dest: &str,
    max_cells: usize,
) -> Result<Json, String> {
    // a sequential cell, or an output port with a declared domain
    let seq = sir
        .cell_by_name(dest)
        .filter(|&c| sir.cells[c as usize].kind.is_sequential());
    let out_port = || {
        sir.ports
            .iter()
            .find(|p| p.0 == dest && d.out_domain.contains_key(&p.1))
            .map(|p| p.1)
    };
    let dc = match seq.or_else(out_port) {
        Some(c) => c,
        None if sir.cell_by_name(dest).is_some() => {
            return Err(format!("'{dest}' is not a sequential element"));
        }
        None => return Err(format!("no cell named '{dest}'")),
    };
    let kind = sir.cells[dc as usize].kind;
    let dest_port = kind == CellKind::OutPort;
    let latch = matches!(kind, CellKind::Latch { .. });

    // node per cell (and per quasi-static net, which ends a path on its own)
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Key {
        Cell(u32),
        StaticNet(u32),
        /// An IP output pin whose clocks an Accellera abstraction declares.
        IpPin(u32),
    }
    let mut ids: BTreeMap<Key, usize> = BTreeMap::new();
    let mut nodes: Vec<Json> = Vec::new();
    let mut edges: Vec<Json> = Vec::new();
    let mut truncated = false;
    let mut queue: VecDeque<u32> = VecDeque::new();

    let node = |key: Key,
                ids: &mut BTreeMap<Key, usize>,
                nodes: &mut Vec<Json>,
                queue: &mut VecDeque<u32>|
     -> usize {
        if let Some(&i) = ids.get(&key) {
            return i;
        }
        let i = nodes.len();
        ids.insert(key, i);
        let j = match key {
            Key::StaticNet(n) => Json::obj()
                .with("name", sir.net_name(n))
                .with("type", "net")
                .with("role", "source")
                .with("domain", "static")
                .with("clocks", Vec::<String>::new())
                .with("location", sir.net_loc(n).to_string()),
            Key::IpPin(n) => {
                let c = sir.driver_cell(n).unwrap_or(NONE);
                let pin = sir
                    .cell_pins(c)
                    .find(|&p| sir.pin_net(p) == n && sir.pin(p).role() == Role::BbOut)
                    .map(|p| sir.pin_name(p))
                    .unwrap_or("");
                let clocks: Vec<String> = d.ip_src[&n]
                    .iter()
                    .map(|&k| d.clocks[k as usize].name.clone())
                    .collect();
                Json::obj()
                    .with("name", format!("{}.{pin}", sir.cell_name(c)))
                    .with("type", sir.cell_type(c))
                    .with("role", "source")
                    .with("domain", "clock")
                    .with("clocks", clocks)
                    .with("location", sir.cell_loc(c).to_string())
            }
            Key::Cell(c) => {
                let cell = &sir.cells[c as usize];
                let k = cell.kind;
                let (role, domain, clocks) = if c == dc && dest_port {
                    let ks: Vec<String> = d.out_domain[&c]
                        .iter()
                        .map(|&k| d.clocks[k as usize].name.clone())
                        .collect();
                    ("dest", "clock", ks)
                } else if c == dc {
                    ("dest", "clock", clocks_of(d, c))
                } else if k.is_sequential() {
                    ("source", "clock", clocks_of(d, c))
                } else {
                    match k {
                        CellKind::InPort => {
                            let (dom, clk) = match d.port_domain.get(&c) {
                                Some(PortDomain::Clock(x)) => {
                                    ("clock", vec![d.clocks[*x as usize].name.clone()])
                                }
                                Some(PortDomain::Async) => ("async_input", Vec::new()),
                                Some(PortDomain::ClockPort) => ("clock_port", Vec::new()),
                                _ => ("none", Vec::new()),
                            };
                            ("source", dom, clk)
                        }
                        CellKind::Blackbox => ("source", "unknown", Vec::new()),
                        _ => {
                            queue.push_back(c);
                            ("logic", "", Vec::new())
                        }
                    }
                };
                let name = match k {
                    CellKind::InPort | CellKind::OutPort => sir
                        .ports
                        .iter()
                        .find(|p| p.1 == c)
                        .map(|p| p.0.as_str())
                        .unwrap_or_else(|| sir.cell_name(c)),
                    _ => sir.cell_name(c),
                };
                Json::obj()
                    .with("name", name)
                    .with("type", sir.cell_type(c))
                    .with("role", role)
                    .with("domain", domain)
                    .with("clocks", clocks)
                    .with("location", sir.cell_loc(c).to_string())
            }
        };
        let j = match (taint, key) {
            (Some(t), Key::Cell(c)) if sir.out_net(c) != NONE => {
                j.with("taint", t.of(sir.out_net(c)).label())
            }
            // an output port: the τ of the net it reads
            (Some(t), Key::Cell(c)) if c == dc && dest_port => {
                let n = sir.ports.iter().find(|p| p.1 == c).map_or(NONE, |p| p.2);
                if n == NONE {
                    j
                } else {
                    j.with("taint", t.of(n).label())
                }
            }
            (Some(t), Key::StaticNet(n) | Key::IpPin(n)) => j.with("taint", t.of(n).label()),
            _ => j,
        };
        nodes.push(j.with("id", i));
        i
    };

    // the pins of cell `c` that belong to the data cone, with their nets
    let cone_pins = |c: u32, is_dest: bool| -> Vec<(usize, u32)> {
        sir.cell_pins(c)
            .filter(|&p| {
                let r = sir.pin(p).role();
                if is_dest && dest_port {
                    !r.is_driver()
                } else if is_dest {
                    r == Role::D || (!latch && r == Role::En)
                } else {
                    matches!(r, Role::In | Role::Sel | Role::Clk | Role::En | Role::Te)
                }
            })
            .map(|p| (p, sir.pin_net(p)))
            .filter(|&(_, n)| n != NONE && d.consts[n as usize].is_none())
            .collect()
    };

    let root = node(Key::Cell(dc), &mut ids, &mut nodes, &mut queue);
    let mut work: Vec<(u32, usize, bool)> = vec![(dc, root, true)];
    while let Some((c, to, is_dest)) = work.pop() {
        for (p, n) in cone_pins(c, is_dest) {
            let Some(drv) = sir.driver_cell(n) else {
                continue;
            };
            let comb = matches!(
                sir.cells[drv as usize].kind,
                CellKind::Comb(_) | CellKind::Icg
            );
            let key = if comb && d.static_nets.contains(n as usize) {
                Key::StaticNet(n)
            } else if d.ip_src.contains_key(&n) {
                Key::IpPin(n)
            } else {
                Key::Cell(drv)
            };
            if !ids.contains_key(&key) && nodes.len() >= max_cells {
                truncated = true;
                continue;
            }
            let from = node(key, &mut ids, &mut nodes, &mut queue);
            edges.push(
                Json::obj()
                    .with("from", from)
                    .with("to", to)
                    .with("pin", sir.pin_name(p))
                    .with("net", sir.net_name(n)),
            );
            while let Some(q) = queue.pop_front() {
                work.push((q, ids[&Key::Cell(q)], false));
            }
        }
    }
    Ok(Json::obj()
        .with("format", "q3acdc-cone")
        .with("format_version", 1i64)
        .with("dest", dest)
        .with("truncated", truncated)
        .with("cells", Json::Arr(nodes))
        .with("edges", Json::Arr(edges)))
}
