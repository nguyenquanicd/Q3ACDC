//! IP abstractions in the Accellera CDC 1.0 format: binding an abstraction to
//! the blackbox instances of its module, the integration checks on the
//! instance pins, and writing the abstraction of an analysed block.
//!
//! Binding (before the CDC analysis): an output pin with
//! `-associated_from_clocks` becomes a crossing source in the clocks the
//! instance's clock pins are connected to; `-cdc_static`, `-constant` or
//! `-ignore` make it quasi-static.
//!
//! Checks (after it): every input pin with `-associated_to_clocks` is a
//! destination. A source asynchronous to it is an error (ACC-E20, ACC-E21
//! for a reset) unless the pin declares `-logic internal_sync` (ACC-I20).
//! Clock groups must be synchronous in the design (ACC-W24), declared
//! constants must hold (ACC-E22/W04) and clock pins must carry a clock.

use crate::{Ctx, Finding, Layout, SrcDom, comb_inputs, dom_label, group_id};
use q3acdc_domain::{Domains, PortDomain, Rel};
use q3acdc_sdc::accellera::{AccModule, AccPort, split_index};
use q3acdc_sir::{CellKind, NONE, Role, Sir};
use q3acdc_text::{Diag, Loc};
use std::collections::{BTreeMap, BTreeSet};

/// Attributes of one port bit.
type Attrs = BTreeMap<String, Vec<String>>;

/// `inst.pin` of the blackbox pin of cell `c` that drives net `n`.
pub(crate) fn pin_label(sir: &Sir, c: u32, n: u32) -> String {
    let inst = sir.cell_name(c);
    sir.cell_pins(c)
        .find(|&p| sir.pin_net(p) == n && sir.pin(p).role() == Role::BbOut)
        .map(|p| format!("{inst}.{}", sir.pin_name(p)))
        .unwrap_or_else(|| inst.to_string())
}

/// One pin of a blackbox instance whose module has an abstraction.
#[derive(Clone, Debug)]
pub struct IpPin {
    pub cell: u32,
    /// Index of the module in the abstraction list.
    pub module: usize,
    pub pin: String,
    pub net: u32,
    pub output: bool,
    /// The `set_port` that describes the pin (by name, in the module).
    pub port: Option<String>,
}

/// The blackbox instances bound to abstractions.
#[derive(Clone, Debug, Default)]
pub struct Binding {
    pub pins: Vec<IpPin>,
    /// Instances per module index.
    pub instances: BTreeMap<usize, Vec<u32>>,
}

fn port<'m>(mods: &'m [AccModule], p: &IpPin) -> Option<&'m AccPort> {
    p.port.as_deref().and_then(|n| mods[p.module].port(n))
}

/// The design clocks an IP clock port of instance `c` is connected to
/// (`None` for a virtual clock or an unconnected pin).
fn ip_clock(sir: &Sir, d: &Domains, m: &AccModule, c: u32, name: &str) -> Option<Vec<u32>> {
    let p = m.port(name)?;
    if p.is_virtual() {
        return None;
    }
    let mut v: Vec<u32> = sir
        .cell_pins(c)
        .filter(|&q| {
            split_index(sir.pin_name(q)).0 == split_index(name).0 && sir.pin_net(q) != NONE
        })
        .flat_map(|q| d.net_clocks[sir.pin_net(q) as usize].iter().map(|e| e.0))
        .collect();
    v.sort();
    v.dedup();
    if v.is_empty() { None } else { Some(v) }
}

/// The constant value a pin is declared to have: bit `idx` of `-constant`.
fn const_bit(v: &str, idx: Option<i64>) -> Option<bool> {
    let v = v.trim();
    let i = idx.unwrap_or(0).max(0) as u32;
    let val: u128 = if let Some((_, r)) = v.split_once('\'') {
        let r = r.trim_start_matches(['s', 'S']);
        let (radix, body) = match r.chars().next()? {
            'b' | 'B' => (2, &r[1..]),
            'h' | 'H' => (16, &r[1..]),
            'd' | 'D' => (10, &r[1..]),
            _ => return None,
        };
        u128::from_str_radix(&body.replace('_', ""), radix).ok()?
    } else if let Some(h) = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
        u128::from_str_radix(h, 16).ok()?
    } else if v.len() > 1 && v.chars().all(|c| c == '0' || c == '1') {
        // a binary string, as in the examples
        u128::from_str_radix(v, 2).ok()?
    } else {
        v.parse().ok()?
    };
    Some(i < 128 && (val >> i) & 1 == 1)
}

/// Bind the abstractions to the blackbox instances of their modules and
/// declare the domains of their output pins in `d` (before the analysis).
pub fn bind(sir: &Sir, d: &mut Domains, mods: &[AccModule]) -> Binding {
    let mut b = Binding::default();
    if mods.is_empty() {
        return b;
    }
    for c in 0..sir.cells.len() as u32 {
        if sir.cells[c as usize].kind != CellKind::Blackbox {
            continue;
        }
        let ty = sir.cell_type(c);
        let Some(mi) = mods.iter().position(|m| m.name == ty) else {
            continue;
        };
        b.instances.entry(mi).or_default().push(c);
        let m = &mods[mi];
        for p in sir.cell_pins(c) {
            let pin = sir.pin(p);
            if pin.net == NONE {
                continue;
            }
            let name = sir.pin_name(p).to_string();
            let port = m.port_of_pin(&name).map(|x| x.name.clone());
            b.pins.push(IpPin {
                cell: c,
                module: mi,
                pin: name,
                net: pin.net,
                output: pin.role() == Role::BbOut,
                port,
            });
        }
    }
    for p in &b.pins {
        let Some(ap) = port(mods, p) else { continue };
        if !p.output {
            if ap.typ() == "async_reset" && !ap.has("constant") {
                d.ip_resets.push(p.net);
            }
            continue;
        }
        if ap.has("cdc_static") || ap.has("constant") || ap.has("ignore") {
            d.static_nets.insert(p.net as usize);
            continue;
        }
        let from = ap.list("associated_from_clocks");
        if from.is_empty() {
            continue;
        }
        let m = &mods[p.module];
        let mut ks = Vec::new();
        let mut all = true;
        for f in from {
            match ip_clock(sir, d, m, p.cell, f) {
                Some(v) => ks.extend(v),
                None => all = false,
            }
        }
        ks.sort();
        ks.dedup();
        // a virtual or unconnected clock leaves the domain unknown
        if all && !ks.is_empty() {
            d.ip_src.insert(p.net, ks);
        }
    }
    b
}

struct Src {
    name: String,
    dom: SrcDom,
    static_decl: bool,
}

/// The crossing sources of net `n`: its fan-in through combinational logic.
/// Returns them with whether combinational logic was crossed.
fn sources(ctx: &Ctx, n: u32) -> (Vec<Src>, bool) {
    let (sir, d) = (ctx.sir, ctx.d);
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut stack = vec![n];
    let mut ins = Vec::new();
    let mut comb = false;
    while let Some(x) = stack.pop() {
        if !seen.insert(x) || d.consts[x as usize].is_some() {
            continue;
        }
        if let Some(s) = ctx.leaf_source(x) {
            out.push(Src {
                name: s.name,
                dom: s.dom,
                static_decl: s.static_decl,
            });
            continue;
        }
        if let Some(c) = sir.driver_cell(x)
            && matches!(
                sir.cells[c as usize].kind,
                CellKind::Comb(_) | CellKind::Icg
            )
        {
            if !matches!(
                sir.cells[c as usize].kind,
                CellKind::Comb(q3acdc_sir::CombOp::Buf)
            ) {
                comb = true;
            }
            if d.static_nets.contains(x as usize) {
                out.push(Src {
                    name: sir.net_name(x).to_string(),
                    dom: SrcDom::NoDomain,
                    static_decl: true,
                });
                continue;
            }
            comb_inputs(sir, d, c, &mut ins);
            stack.extend(ins.iter().copied());
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    (out, comb)
}

/// Roots of a reset net: back through combinational logic to the
/// non-combinational drivers (as `rdc` finds the roots of a reset pin).
fn net_roots(sir: &Sir, d: &Domains, n: u32) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut stack = vec![n];
    let mut ins = Vec::new();
    while let Some(x) = stack.pop() {
        if !seen.insert(x) || d.consts[x as usize].is_some() {
            continue;
        }
        match sir.driver_cell(x) {
            Some(c) if matches!(sir.cells[c as usize].kind, CellKind::Comb(_)) => {
                comb_inputs(sir, d, c, &mut ins);
                stack.extend(ins.iter().copied());
            }
            _ => {
                out.insert(x);
            }
        }
    }
    out
}

/// Reset roots of the nets that the IP reset port `name` of instance `c` is
/// connected to (none for a virtual reset).
fn ip_reset_roots(sir: &Sir, d: &Domains, m: &AccModule, c: u32, name: &str) -> BTreeSet<u32> {
    if m.port(name).is_some_and(|p| p.is_virtual()) {
        return BTreeSet::new();
    }
    let base = split_index(name).0;
    sir.cell_pins(c)
        .filter(|&q| split_index(sir.pin_name(q)).0 == base && sir.pin_net(q) != NONE)
        .flat_map(|q| net_roots(sir, d, sir.pin_net(q)))
        .collect()
}

/// Sequential cells in the combinational fan-in of net `n`, and every net
/// the walk visits.
fn seq_fanin(sir: &Sir, d: &Domains, n: u32) -> (Vec<u32>, Vec<u32>) {
    let mut cells = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut stack = vec![n];
    let mut ins = Vec::new();
    while let Some(x) = stack.pop() {
        if !seen.insert(x) || d.consts[x as usize].is_some() {
            continue;
        }
        let Some(c) = sir.driver_cell(x) else {
            continue;
        };
        match sir.cells[c as usize].kind {
            CellKind::Comb(_) | CellKind::Icg => {
                comb_inputs(sir, d, c, &mut ins);
                stack.extend(ins.iter().copied());
            }
            k if k.is_sequential() => {
                cells.insert(c);
            }
            _ => {}
        }
    }
    (cells.into_iter().collect(), seen.into_iter().collect())
}

/// Integration checks of the bound instances (after the CDC analysis).
pub fn check(sir: &Sir, d: &Domains, mods: &[AccModule], b: &Binding) -> Vec<Finding> {
    let mut out = Vec::new();
    let ctx = Ctx {
        sir,
        d,
        lay: Layout { nc: d.clocks.len() },
        bits: Default::default(),
    };
    let loc_of = |c: u32| sir.cell_loc(c);
    let cname = |k: u32| d.clocks[k as usize].name.clone();
    let mut push = |_rule: &'static str, diag: Diag, group: Option<q3acdc_base::Fingerprint>| {
        out.push(Finding {
            diag,
            group,
            waiver: None,
        })
    };
    // internally synchronized crossing bits per (instance, port base name)
    let mut sync_bits: BTreeMap<(u32, String), usize> = BTreeMap::new();
    // pins without a set_port, once per instance and port base name
    let mut undescribed: BTreeSet<(u32, String)> = BTreeSet::new();
    for p in &b.pins {
        let inst = sir.cell_name(p.cell);
        let m = &mods[p.module];
        let dest = format!("{inst}.{}", p.pin);
        let Some(ap) = port(mods, p) else {
            let base = split_index(&p.pin).0.to_string();
            if undescribed.insert((p.cell, base.clone())) {
                push(
                    "ACC-W25",
                    Diag::warning(
                        "ACC-W25",
                        loc_of(p.cell),
                        format!(
                            "pin '{base}' of IP instance '{inst}' (module '{}') has no set_port in its abstraction",
                            m.name
                        ),
                    )
                    .with_objects(vec![format!("{inst}.{base}")]),
                    None,
                );
            }
            continue;
        };
        if p.output || ap.has("ignore") {
            continue;
        }
        // declared constants must hold at the integration level
        if let Some(cv) = ap.get("constant") {
            let want = const_bit(cv, split_index(&p.pin).1);
            match (d.consts[p.net as usize], want) {
                (Some(v), Some(w)) if v != w => push(
                    "ACC-E22",
                    Diag::error(
                        "ACC-E22",
                        loc_of(p.cell),
                        format!(
                            "IP pin '{dest}' is tied to {} but its abstraction assumes the constant {}",
                            u8::from(v),
                            u8::from(w)
                        ),
                    )
                    .with_objects(vec![dest.clone()]),
                    None,
                ),
                (None, Some(w)) => push(
                    "ACC-W20",
                    Diag::warning(
                        "ACC-W20",
                        loc_of(p.cell),
                        format!(
                            "IP pin '{dest}' is not constant but its abstraction was analysed with it at {}",
                            u8::from(w)
                        ),
                    )
                    .with_objects(vec![dest.clone()]),
                    None,
                ),
                _ => {}
            }
            continue;
        }
        if ap.is_clock() {
            if !ap.is_virtual()
                && d.net_clocks[p.net as usize].is_empty()
                && d.consts[p.net as usize].is_none()
            {
                push(
                    "ACC-W21",
                    Diag::warning(
                        "ACC-W21",
                        loc_of(p.cell),
                        format!("clock pin '{dest}' of the IP is not reached by any clock"),
                    )
                    .with_objects(vec![dest.clone()]),
                    None,
                );
            }
            continue;
        }
        if ap.has("cdc_static") {
            continue;
        }
        let (srcs, comb) = sources(&ctx, p.net);
        let srcs: Vec<Src> = srcs
            .into_iter()
            .filter(|s| s.dom != SrcDom::NoDomain || s.static_decl)
            .collect();
        if srcs.is_empty() {
            continue;
        }
        let to = ap.list("associated_to_clocks");
        if to.is_empty() {
            if matches!(ap.typ(), "data" | "cdc_control" | "rdc_control") {
                push(
                    "ACC-W22",
                    Diag::warning(
                        "ACC-W22",
                        loc_of(p.cell),
                        format!(
                            "IP pin '{dest}' has no -associated_to_clocks: crossings into it are not checked"
                        ),
                    )
                    .with_objects(vec![dest.clone()]),
                    None,
                );
            }
            continue;
        }
        let mut dk = Vec::new();
        let mut virt = Vec::new();
        for t in to {
            match ip_clock(sir, d, m, p.cell, t) {
                Some(v) => dk.extend(v),
                None => virt.push(t.clone()),
            }
        }
        dk.sort();
        dk.dedup();
        let sync = ap.logic("internal_sync");
        let reset = ap.typ() == "async_reset";
        // a data port qualified by a CDC control port (data held inside the IP
        // while the control disables the crossing)
        let base = split_index(&ap.name).0;
        let qualifier = ap.list("cdc_control").first().cloned().or_else(|| {
            m.ports
                .iter()
                .find(|c| {
                    c.typ() == "cdc_control"
                        && c.list("associated_inputs")
                            .iter()
                            .any(|x| x == &ap.name || split_index(x).0 == base)
                })
                .map(|c| c.name.clone())
        });
        let mut crossed = false;
        for s in &srcs {
            if s.static_decl {
                continue;
            }
            // a clock internal to the IP (virtual) is asynchronous to every source
            let pair = if dk.is_empty() {
                Some((dom_label(d, &s.dom), format!("{inst}/{}", virt[0])))
            } else {
                ctx.relate(&s.dom, &dk).0
            };
            let Some((sclk, dclk)) = pair else { continue };
            let sdom = dom_label(d, &s.dom);
            let ddom = if dk.is_empty() {
                dclk.clone()
            } else {
                dk.iter().map(|&k| cname(k)).collect::<Vec<_>>().join("+")
            };
            crossed = true;
            let rule = if sync {
                "ACC-I20"
            } else if qualifier.is_some() && !reset {
                "ACC-I21"
            } else if reset {
                "ACC-E21"
            } else {
                "ACC-E20"
            };
            let (gid, _) = group_id(&s.name, &dest, &sdom, &ddom, rule);
            let objs = vec![s.name.clone(), dest.clone()];
            let diag = if sync {
                Diag::info(
                    rule,
                    loc_of(p.cell),
                    format!(
                        "crossing from '{}' ({sclk}) into IP pin '{dest}' ({dclk}) is synchronized inside the IP (-logic internal_sync)",
                        s.name
                    ),
                )
            } else if let Some(q) = qualifier.as_ref().filter(|_| !reset) {
                Diag::info(
                    rule,
                    loc_of(p.cell),
                    format!(
                        "crossing from '{}' ({sclk}) into IP pin '{dest}' ({dclk}) is qualified by the IP's CDC control port '{inst}.{q}'",
                        s.name
                    ),
                )
            } else if reset {
                Diag::error(
                    rule,
                    loc_of(p.cell),
                    format!(
                        "asynchronous reset from '{}' ({sclk}) into IP pin '{dest}' ({dclk}) is not synchronized: the abstraction declares no internal synchronizer",
                        s.name
                    ),
                )
            } else {
                Diag::error(
                    rule,
                    loc_of(p.cell),
                    format!(
                        "unsynchronized crossing from '{}' ({sclk}) into IP pin '{dest}' ({dclk}): the abstraction declares no internal synchronizer",
                        s.name
                    ),
                )
            };
            push(rule, diag.with_objects(objs), Some(gid));
        }
        if crossed && sync && qualifier.is_none() && !ap.has("hamming1") {
            *sync_bits
                .entry((p.cell, split_index(&p.pin).0.to_string()))
                .or_insert(0) += 1;
        }
        if crossed && sync && comb {
            push(
                "ACC-W23",
                Diag::warning(
                    "ACC-W23",
                    loc_of(p.cell),
                    format!(
                        "combinational logic drives IP pin '{dest}', whose synchronizer is inside the IP: glitches can be captured"
                    ),
                )
                .with_objects(vec![dest.clone()]),
                None,
            );
        }
    }
    // bits of one bus synchronized one by one inside the IP
    for ((c, base), n) in sync_bits {
        let hamming = b
            .pins
            .iter()
            .find(|p| p.cell == c && split_index(&p.pin).0 == base)
            .and_then(|p| port(mods, p))
            .is_some_and(|ap| {
                matches!(
                    ap.get("hamming1").map(|v| v.to_ascii_lowercase()),
                    Some(ref v) if v == "1" || v == "true"
                )
            });
        if n >= 2 && !hamming {
            let inst = sir.cell_name(c);
            push(
                "ACC-W26",
                Diag::warning(
                    "ACC-W26",
                    loc_of(c),
                    format!(
                        "{n} bits of IP bus '{inst}.{base}' are synchronized one by one inside the IP: they can be captured in different cycles unless the bus is Gray coded (-hamming1) or qualified by a -cdc_control port"
                    ),
                )
                .with_objects(vec![format!("{inst}.{base}")]),
                None,
            );
        }
    }
    // reset domain crossings into IP pins (clause 5)
    {
        let all_roots: BTreeSet<u32> = crate::rdc::reset_roots(sir, d)
            .into_values()
            .flatten()
            .chain(d.ip_resets.iter().copied())
            .collect();
        let rname = |s: &BTreeSet<u32>| -> String {
            s.iter()
                .map(|&r| sir.net_name(r).to_string())
                .collect::<Vec<_>>()
                .join("+")
        };
        for p in &b.pins {
            let Some(ap) = port(mods, p) else { continue };
            if p.output
                || ap.has("ignore")
                || ap.has("constant")
                || ap.has("cdc_static")
                || ap.is_clock()
                || matches!(ap.typ(), "async_reset" | "virtual_reset")
            {
                continue;
            }
            let m = &mods[p.module];
            let inst = sir.cell_name(p.cell);
            let dest = format!("{inst}.{}", p.pin);
            let to_resets = ap.list("associated_to_reset");
            let t: BTreeSet<u32> = to_resets
                .iter()
                .flat_map(|r| ip_reset_roots(sir, d, m, p.cell, r))
                .collect();
            let (cells, leaves) = seq_fanin(sir, d, p.net);
            if ap.typ() == "rdc_control" {
                // integration requirement a): same reset domain as the
                // receiving logic, not derived from a reset
                for &c in &cells {
                    let s = crate::rdc::cell_reset_roots(sir, d, c);
                    if !t.is_empty() && s != t {
                        let src = sir.cell_name(c).to_string();
                        push(
                            "ACC-E23",
                            Diag::error(
                                "ACC-E23",
                                loc_of(p.cell),
                                format!(
                                    "rdc_control '{dest}' is generated by '{src}' in reset domain '{}' but its receiving logic is in '{}'",
                                    if s.is_empty() { "none".to_string() } else { rname(&s) },
                                    rname(&t)
                                ),
                            )
                            .with_objects(vec![src, dest.clone()]),
                            None,
                        );
                    }
                }
                if let Some(&r) = leaves.iter().find(|n| all_roots.contains(n)) {
                    let rn = sir.net_name(r).to_string();
                    push(
                        "ACC-E24",
                        Diag::error(
                            "ACC-E24",
                            loc_of(p.cell),
                            format!(
                                "rdc_control '{dest}' is derived from the asynchronous reset '{rn}'"
                            ),
                        )
                        .with_objects(vec![rn, dest.clone()]),
                        None,
                    );
                }
                continue;
            }
            // scenario 1: an internal synchronizer resolves the RDC
            if ap.logic("internal_sync") || t.is_empty() {
                continue;
            }
            // resets of the receiver's reset group (no RDC between them)
            let mut grouped = t.clone();
            for (_, members) in &m.reset_groups {
                if members.iter().any(|x| to_resets.contains(x)) {
                    for x in members {
                        grouped.extend(ip_reset_roots(sir, d, m, p.cell, x));
                    }
                }
            }
            let ctl = ap.list("rdc_control").first().cloned();
            for &c in &cells {
                let s = crate::rdc::cell_reset_roots(sir, d, c);
                if s.is_empty() || s.is_subset(&grouped) {
                    continue;
                }
                let src = sir.cell_name(c).to_string();
                let (rule, diag) = match &ctl {
                    Some(q) => (
                        "ACC-I22",
                        Diag::info(
                            "ACC-I22",
                            loc_of(p.cell),
                            format!(
                                "reset domain crossing from '{src}' (reset '{}') into IP pin '{dest}' (reset '{}') is blocked by the IP's rdc_control '{inst}.{q}'",
                                rname(&s),
                                rname(&t)
                            ),
                        ),
                    ),
                    None => (
                        "ACC-W27",
                        Diag::warning(
                            "ACC-W27",
                            loc_of(p.cell),
                            format!(
                                "reset domain crossing: '{src}' is cleared by '{}' but IP pin '{dest}' is received in reset domain '{}' (no internal synchronizer, no rdc_control)",
                                rname(&s),
                                rname(&t)
                            ),
                        ),
                    ),
                };
                let (gid, _) = group_id(&src, &dest, &rname(&s), &rname(&t), rule);
                push(rule, diag.with_objects(vec![src, dest.clone()]), Some(gid));
            }
        }
    }
    // clock groups: members are synchronous inside the IP
    for (&mi, cells) in &b.instances {
        let m = &mods[mi];
        for &c in cells {
            let inst = sir.cell_name(c);
            for (g, members) in &m.clock_groups {
                let mapped: Vec<(String, Vec<u32>)> = members
                    .iter()
                    .filter_map(|x| ip_clock(sir, d, m, c, x).map(|v| (x.clone(), v)))
                    .collect();
                'pairs: for i in 0..mapped.len() {
                    for j in i + 1..mapped.len() {
                        for &a in &mapped[i].1 {
                            for &bk in &mapped[j].1 {
                                if a != bk && d.rel(a, bk) == Rel::Asynchronous {
                                    push(
                                        "ACC-W24",
                                        Diag::warning(
                                            "ACC-W24",
                                            loc_of(c),
                                            format!(
                                                "IP instance '{inst}' declares clocks '{}' and '{}' synchronous (clock group '{g}') but they are driven by the asynchronous clocks '{}' and '{}'",
                                                mapped[i].0,
                                                mapped[j].0,
                                                cname(a),
                                                cname(bk)
                                            ),
                                        )
                                        .with_objects(vec![format!("{inst}.{}", mapped[i].0), format!("{inst}.{}", mapped[j].0)]),
                                        None,
                                    );
                                    break 'pairs;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------ export

fn tcl_name(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The abstraction of the analysed block `top`, in the Accellera CDC 1.0
/// model: one `set_port` per port (bits with equal attributes are merged),
/// virtual clocks for the clocks not defined on a port, and clock groups
/// of the synchronous clocks.
pub fn abstract_block(sir: &Sir, d: &Domains, res: &crate::CdcResult, top: &str) -> AccModule {
    let port_nets: BTreeMap<u32, &str> = sir.ports.iter().map(|p| (p.2, p.0.as_str())).collect();
    // clock id -> name in the abstraction (a port, or a virtual clock)
    let mut virt: BTreeSet<String> = BTreeSet::new();
    let mut clock_names: Vec<String> = Vec::new();
    for ci in &d.clocks {
        let on_port = ci.source_nets.iter().find_map(|n| {
            sir.ports
                .iter()
                .find(|p| p.2 == *n && sir.cells[p.1 as usize].kind == CellKind::InPort)
                .map(|p| p.0.clone())
        });
        clock_names.push(match on_port {
            Some(p) => p,
            None => {
                let v = format!("v_{}", tcl_name(&ci.name));
                virt.insert(v.clone());
                v
            }
        });
    }
    let names = |ks: &BTreeSet<u32>| -> Vec<String> {
        let mut v: Vec<String> = ks
            .iter()
            .map(|&k| clock_names[k as usize].clone())
            .collect();
        v.sort();
        v.dedup();
        v
    };
    let roots = crate::rdc::reset_roots(sir, d);
    // reset port names of a sequential cell (through reset synchronizers)
    let reset_ports = |c: u32| -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut stack: Vec<(u32, u32)> = vec![(c, 0)];
        let mut seen = BTreeSet::new();
        while let Some((x, depth)) = stack.pop() {
            if !seen.insert(x) || depth > 8 {
                continue;
            }
            for &r in roots.get(&x).into_iter().flatten() {
                if let Some(p) = port_nets.get(&r) {
                    out.insert(split_index(p).0.to_string());
                } else if let Some(dc) = sir.driver_cell(r)
                    && sir.cells[dc as usize].kind.is_sequential()
                {
                    stack.push((dc, depth + 1));
                }
            }
        }
        out
    };
    let reset_nets: BTreeSet<u32> = roots.values().flatten().copied().collect();
    let mut ins = Vec::new();
    let mut bits: Vec<(String, BTreeMap<String, Vec<String>>, bool)> = Vec::new();
    for (pname, pc, pn) in &sir.ports {
        let kind = sir.cells[*pc as usize].kind;
        let mut a: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut set = |k: &str, v: Vec<String>| {
            if !v.is_empty() {
                a.insert(k.to_string(), v);
            }
        };
        let n = *pn;
        if kind == CellKind::InPort {
            set("direction", vec!["input".into()]);
            if let Some(v) = d.consts[n as usize] {
                set("constant", vec![u8::from(v).to_string()]);
                bits.push((pname.clone(), a, false));
                continue;
            }
            let is_clock = d.clocks.iter().any(|c| c.source_nets.contains(&n))
                || d.port_domain.get(pc) == Some(&PortDomain::ClockPort);
            if is_clock {
                set("type", vec!["clock".into()]);
                bits.push((pname.clone(), a, false));
                continue;
            }
            // forward: receiving sequential cells and feedthrough outputs
            let mut dest_cells: BTreeSet<u32> = BTreeSet::new();
            let mut reset_loads: BTreeSet<u32> = BTreeSet::new();
            let mut outs: BTreeSet<String> = BTreeSet::new();
            let mut seen = BTreeSet::new();
            let mut stack = vec![n];
            let mut loads = false;
            while let Some(x) = stack.pop() {
                if !seen.insert(x) || d.consts[x as usize].is_some() {
                    continue;
                }
                for &lp in sir.loads(x) {
                    loads = true;
                    let c = sir.pin_cell(lp);
                    let role = sir.pin(lp as usize).role();
                    match sir.cells[c as usize].kind {
                        CellKind::Comb(_) | CellKind::Icg => {
                            comb_inputs(sir, d, c, &mut ins);
                            if ins.contains(&x) {
                                let o = sir.out_net(c);
                                if o != NONE {
                                    stack.push(o);
                                }
                            }
                        }
                        CellKind::OutPort => {
                            if let Some(p) = sir.ports.iter().find(|p| p.1 == c) {
                                outs.insert(split_index(&p.0).0.to_string());
                            }
                        }
                        k if k.is_sequential() => match role {
                            Role::Rst { .. } | Role::Set { .. } => {
                                reset_loads.insert(c);
                            }
                            Role::D | Role::En => {
                                dest_cells.insert(c);
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
            }
            let clocks_of = |cells: &BTreeSet<u32>| -> BTreeSet<u32> {
                cells
                    .iter()
                    .flat_map(|&c| d.seq_clocks[c as usize].iter().map(|e| e.0))
                    .collect()
            };
            if reset_nets.contains(&n) && dest_cells.is_empty() {
                set("type", vec!["async_reset".into()]);
                let low = reset_loads.iter().any(|&c| {
                    sir.cell_pins(c).any(|p| {
                        sir.pin_net(p) == n
                            && matches!(
                                sir.pin(p).role(),
                                Role::Rst { active_low: true } | Role::Set { active_low: true }
                            )
                    })
                });
                let high = reset_loads.iter().any(|&c| {
                    sir.cell_pins(c).any(|p| {
                        sir.pin_net(p) == n
                            && matches!(
                                sir.pin(p).role(),
                                Role::Rst { active_low: false } | Role::Set { active_low: false }
                            )
                    })
                });
                let pol = match (low, high) {
                    (true, false) => "low",
                    (false, true) => "high",
                    _ => "low_high",
                };
                set("polarity", vec![pol.into()]);
                set("associated_to_clocks", names(&clocks_of(&reset_loads)));
                bits.push((pname.clone(), a, false));
                continue;
            }
            set("type", vec!["data".into()]);
            if !loads {
                set("ignore", vec!["hanging".into()]);
                bits.push((pname.clone(), a, false));
                continue;
            }
            if dest_cells.is_empty() && outs.is_empty() {
                set("ignore", vec!["blocked".into()]);
                bits.push((pname.clone(), a, false));
                continue;
            }
            let to = names(&clocks_of(&dest_cells));
            if let Some(PortDomain::Clock(k)) = d.port_domain.get(pc) {
                set(
                    "associated_from_clocks",
                    vec![clock_names[*k as usize].clone()],
                );
            }
            if d.static_nets.contains(n as usize) && !to.is_empty() {
                set("cdc_static", to.clone());
            }
            set("associated_to_clocks", to);
            let rs: BTreeSet<String> = dest_cells.iter().flat_map(|&c| reset_ports(c)).collect();
            set("associated_to_reset", rs.into_iter().collect());
            let xs: Vec<&crate::Crossing> = res
                .crossings
                .iter()
                .filter(|x| &x.source == pname)
                .collect();
            if !xs.is_empty()
                && xs
                    .iter()
                    .all(|x| x.verdict != "VIOLATION" && x.scheme.is_some())
            {
                set("logic", vec!["internal_sync".into()]);
            }
            set("associated_outputs", outs.into_iter().collect());
            bits.push((pname.clone(), a, false));
        } else if kind == CellKind::OutPort {
            set("direction", vec!["output".into()]);
            if let Some(v) = d.consts[n as usize] {
                set("constant", vec![u8::from(v).to_string()]);
                bits.push((pname.clone(), a, true));
                continue;
            }
            // a clock forwarded to an output
            if !d.net_clocks[n as usize].is_empty()
                && sir
                    .driver_cell(n)
                    .is_none_or(|c| !sir.cells[c as usize].kind.is_sequential())
            {
                let srcs: Vec<u32> = d.net_clocks[n as usize].iter().map(|e| e.0).collect();
                let only_clock = sir.driver_cell(n).is_none_or(|c| {
                    !matches!(sir.cells[c as usize].kind, CellKind::Comb(_)) || {
                        comb_inputs(sir, d, c, &mut ins);
                        ins.iter().all(|&i| !d.net_clocks[i as usize].is_empty())
                    }
                });
                if only_clock && !srcs.is_empty() {
                    set("type", vec!["clock".into()]);
                    bits.push((pname.clone(), a, true));
                    continue;
                }
            }
            set("type", vec!["data".into()]);
            let mut from: BTreeSet<u32> = BTreeSet::new();
            let mut unknown = false;
            let mut resets: BTreeSet<String> = BTreeSet::new();
            let mut seen = BTreeSet::new();
            let mut stack = vec![n];
            let combo = sir
                .driver_cell(n)
                .is_some_and(|c| matches!(sir.cells[c as usize].kind, CellKind::Comb(op) if op != q3acdc_sir::CombOp::Buf));
            while let Some(x) = stack.pop() {
                if !seen.insert(x) || d.consts[x as usize].is_some() {
                    continue;
                }
                let Some(c) = sir.driver_cell(x) else {
                    continue;
                };
                match sir.cells[c as usize].kind {
                    CellKind::Comb(_) | CellKind::Icg => {
                        comb_inputs(sir, d, c, &mut ins);
                        stack.extend(ins.iter().copied());
                    }
                    k if k.is_sequential() => {
                        from.extend(d.seq_clocks[c as usize].iter().map(|e| e.0));
                        resets.extend(reset_ports(c));
                    }
                    CellKind::Blackbox => match d.ip_src.get(&x) {
                        Some(v) => from.extend(v.iter().copied()),
                        None => unknown = true,
                    },
                    _ => {}
                }
            }
            if !unknown {
                set("associated_from_clocks", names(&from));
            }
            // the declared capture domain outside the block
            // (`set_output_delay -clock`, `q3_cdc_output_domain`)
            if let Some(ks) = d.out_domain.get(pc) {
                set("associated_to_clocks", names(&ks.iter().copied().collect()));
            }
            set("associated_from_reset", resets.into_iter().collect());
            if combo {
                set("logic", vec!["combo".into()]);
            }
            bits.push((pname.clone(), a, true));
        }
    }
    // merge the bits of a port with equal attributes
    let mut m = AccModule {
        name: top.to_string(),
        ..Default::default()
    };
    let mut order: Vec<String> = Vec::new();
    let mut by_base: BTreeMap<String, Vec<(String, Attrs)>> = BTreeMap::new();
    for (name, a, _) in bits {
        let base = split_index(&name).0.to_string();
        if !by_base.contains_key(&base) {
            order.push(base.clone());
        }
        by_base.entry(base).or_default().push((name, a));
    }
    for base in order {
        let v = &by_base[&base];
        if v.iter().all(|x| x.1 == v[0].1) {
            m.ports.push(AccPort {
                name: base.clone(),
                attrs: v[0].1.clone(),
                loc: Loc::none(),
            });
        } else {
            for (name, a) in v {
                m.ports.push(AccPort {
                    name: name.clone(),
                    attrs: a.clone(),
                    loc: Loc::none(),
                });
            }
        }
    }
    // virtual clocks that the ports refer to
    let used: BTreeSet<String> = m
        .ports
        .iter()
        .flat_map(|p| {
            [
                "associated_from_clocks",
                "associated_to_clocks",
                "cdc_static",
            ]
            .iter()
            .flat_map(|k| p.list(k).to_vec())
            .collect::<Vec<_>>()
        })
        .collect();
    for v in &virt {
        if used.contains(v) {
            m.ports.push(AccPort {
                name: v.clone(),
                attrs: BTreeMap::from([
                    ("direction".to_string(), vec!["output".to_string()]),
                    ("type".to_string(), vec!["virtual_clock".to_string()]),
                ]),
                loc: Loc::none(),
            });
        }
    }
    // clock groups: classes of synchronous clocks (by abstraction name)
    let declared: BTreeSet<String> = m
        .ports
        .iter()
        .filter(|p| p.is_clock())
        .map(|p| p.name.clone())
        .collect();
    let ks: Vec<u32> = (0..d.clocks.len() as u32)
        .filter(|&k| declared.contains(&clock_names[k as usize]))
        .collect();
    let mut uf: Vec<usize> = (0..ks.len()).collect();
    fn find(uf: &mut [usize], i: usize) -> usize {
        let mut r = i;
        while uf[r] != r {
            r = uf[r];
        }
        uf[i] = r;
        r
    }
    for i in 0..ks.len() {
        for j in i + 1..ks.len() {
            if d.rel(ks[i], ks[j]) == Rel::Synchronous {
                let (a, b) = (find(&mut uf, i), find(&mut uf, j));
                uf[a.max(b)] = a.min(b);
            }
        }
    }
    let mut classes: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    for i in 0..ks.len() {
        let r = find(&mut uf, i);
        classes
            .entry(r)
            .or_default()
            .insert(clock_names[ks[i] as usize].clone());
    }
    for set in classes.values().filter(|s| s.len() >= 2) {
        m.clock_groups.push((
            format!("sync_{}", m.clock_groups.len()),
            set.iter().cloned().collect(),
        ));
    }
    m
}
