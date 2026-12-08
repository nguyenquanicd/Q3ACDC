//! Accellera CDC 1.0 Tcl format (IP abstraction for clock and reset domain
//! crossing integration, clause 6): reader, validator and writer.
//!
//! The commands live in the `accellera_cdc` namespace: `set_module`,
//! `set_param` (`set_parameter`), `set_port`, `set_clock_group`,
//! `set_reset_group` and `set_reset_assertion_sequence`. No substitution
//! is performed: the files are declarative.

use crate::list;
use q3acdc_text::{Diag, Loc};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A port bit selection: base name and optional (msb, lsb) range.
pub type Selection = (String, Option<(i64, i64)>);
/// Command words split into the positional name and `-key value` options.
type Options = (Option<String>, Vec<(String, String)>);

/// One `set_port` (merged: a later command for the same name overrides the
/// attributes it gives, clause 6.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccPort {
    /// Name as written (may carry a range, e.g. `data[7:0]`).
    pub name: String,
    /// Attribute -> values (a single value is a one-element list).
    pub attrs: BTreeMap<String, Vec<String>>,
    pub loc: Loc,
}

impl AccPort {
    pub fn get(&self, k: &str) -> Option<&str> {
        self.attrs
            .get(k)
            .and_then(|v| v.first())
            .map(|s| s.as_str())
    }
    pub fn list(&self, k: &str) -> &[String] {
        self.attrs.get(k).map(|v| v.as_slice()).unwrap_or(&[])
    }
    pub fn has(&self, k: &str) -> bool {
        self.attrs.contains_key(k)
    }
    pub fn direction(&self) -> &str {
        self.get("direction").unwrap_or("")
    }
    /// The port type; `data` when not given (and the port is not constant).
    pub fn typ(&self) -> &str {
        self.get("type").unwrap_or("data")
    }
    pub fn is_clock(&self) -> bool {
        matches!(self.typ(), "clock" | "virtual_clock")
    }
    pub fn is_virtual(&self) -> bool {
        matches!(self.typ(), "virtual_clock" | "virtual_reset")
    }
    pub fn logic(&self, v: &str) -> bool {
        self.list("logic").iter().any(|x| x == v)
    }
    /// The bit selections the name covers: (base, None) for the whole port,
    /// (base, Some((msb, lsb))) for a range. Ranges with parameters are
    /// resolved with the module's integer parameters.
    pub fn selections(&self, params: &BTreeMap<String, i64>) -> Result<Vec<Selection>, String> {
        let mut parts = vec![self.name.clone()];
        while parts.len() == 1 && parts[0].trim_start().starts_with('{') {
            parts = list::split(&parts[0])?;
        }
        parts.iter().map(|p| parse_sel(p, params)).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccParam {
    pub name: String,
    pub typ: String,
    pub value: String,
    pub ignore: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccModule {
    pub name: String,
    pub loc: Loc,
    pub params: Vec<AccParam>,
    /// Ports in order of their first `set_port`.
    pub ports: Vec<AccPort>,
    /// (name, clocks)
    pub clock_groups: Vec<(String, Vec<String>)>,
    /// (name, resets)
    pub reset_groups: Vec<(String, Vec<String>)>,
    /// (name, resets in assertion order)
    pub assert_sequences: Vec<(String, Vec<String>)>,
}

impl AccModule {
    pub fn port(&self, name: &str) -> Option<&AccPort> {
        self.ports.iter().find(|p| p.name == name)
    }
    /// Integer parameters (for ranges).
    pub fn int_params(&self) -> BTreeMap<String, i64> {
        self.params
            .iter()
            .filter(|p| !p.ignore)
            .filter_map(|p| {
                p.value
                    .trim()
                    .parse::<i64>()
                    .ok()
                    .map(|v| (p.name.clone(), v))
            })
            .collect()
    }
    /// The port (by base name) that a pin `name` or `name[i]` belongs to;
    /// the last matching `set_port` wins.
    pub fn port_of_pin(&self, pin: &str) -> Option<&AccPort> {
        let (base, idx) = split_index(pin);
        let params = self.int_params();
        let mut found = None;
        for p in &self.ports {
            let Ok(sels) = p.selections(&params) else {
                continue;
            };
            if sels.iter().any(|(b, r)| {
                b == base
                    && match (r, idx) {
                        (None, _) => true,
                        (Some((m, l)), Some(i)) => i >= (*m).min(*l) && i <= (*m).max(*l),
                        (Some((m, l)), None) => m == l,
                    }
            }) {
                found = Some(p);
            }
        }
        found
    }
}

/// `a[3]` -> ("a", Some(3)); `a` -> ("a", None).
pub fn split_index(pin: &str) -> (&str, Option<i64>) {
    if let Some(s) = pin.strip_suffix(']')
        && let Some(i) = s.rfind('[')
        && let Ok(v) = s[i + 1..].parse::<i64>()
    {
        return (&pin[..i], Some(v));
    }
    (pin, None)
}

fn eval_index(s: &str, params: &BTreeMap<String, i64>) -> Result<i64, String> {
    let s = s.trim();
    if let Ok(v) = s.parse::<i64>() {
        return Ok(v);
    }
    let (neg, body) = match s.strip_prefix('-') {
        Some(b) => (true, b.trim()),
        None => (false, s),
    };
    // NAME, NAME-1, NAME+1
    let (name, off) = match body.find(['-', '+']) {
        Some(i) => {
            let o: i64 = body[i + 1..]
                .trim()
                .parse()
                .map_err(|_| format!("cannot resolve index '{s}'"))?;
            (
                body[..i].trim(),
                if &body[i..i + 1] == "-" { -o } else { o },
            )
        }
        None => (body, 0),
    };
    let v = params
        .get(name)
        .copied()
        .or_else(|| name.parse().ok())
        .ok_or_else(|| format!("unknown parameter '{name}' in range"))?;
    let v = v + off;
    Ok(if neg { -v } else { v })
}

fn parse_sel(p: &str, params: &BTreeMap<String, i64>) -> Result<Selection, String> {
    let p = p.trim();
    // a leading unpacked range ([4:0]name[7:0]) is dropped: the packed bits name the pins
    let p = if p.starts_with('[') {
        match p.find(']') {
            Some(i) => &p[i + 1..],
            None => return Err(format!("malformed range in '{p}'")),
        }
    } else {
        p
    };
    let Some(b) = p.find('[') else {
        if p.is_empty() || p.contains(']') {
            return Err(format!("malformed port name '{p}'"));
        }
        return Ok((p.to_string(), None));
    };
    let base = &p[..b];
    if base.is_empty() || !p.ends_with(']') {
        return Err(format!("malformed range in '{p}'"));
    }
    // first packed dimension only (2-D ports are flattened by the netlist)
    let inner_end = p[b..].find(']').map(|i| b + i).unwrap();
    let inner = &p[b + 1..inner_end];
    let r = match inner.split_once(':') {
        Some((m, l)) => (eval_index(m, params)?, eval_index(l, params)?),
        None => {
            let v = eval_index(inner, params)?;
            (v, v)
        }
    };
    Ok((base.to_string(), Some(r)))
}

const PORT_ENUMS: &[(&str, &[&str])] = &[
    ("direction", &["input", "output", "inout"]),
    (
        "type",
        &[
            "data",
            "clock",
            "virtual_clock",
            "async_reset",
            "cdc_control",
            "rdc_control",
            "virtual_reset",
        ],
    ),
    (
        "logic",
        &["combo", "inverter", "glitch_free_combo", "internal_sync"],
    ),
    ("polarity", &["high", "low", "low_high"]),
    ("ignore", &["blocked", "hanging"]),
    ("sampling_edge", &["pos", "neg"]),
    // 0 or 1 (table 3); the clause 5 examples write low or high
    ("blocking_polarity", &["0", "1", "low", "high"]),
    ("rdc_clock_gate_location", &["external", "internal"]),
];

/// Attributes that take a (space-separated) list of names.
const PORT_LISTS: &[&str] = &[
    "associated_from_clocks",
    "associated_to_clocks",
    "associated_from_reset",
    "associated_to_reset",
    "associated_inputs",
    "associated_outputs",
    "cdc_control",
    "cdc_data_from_clock",
    "cdc_static",
    "rdc_control",
    "rdc_data_from_reset",
    "rdc_data_to_reset",
    "rdc_data_to_clock",
    "logic",
];

/// Attributes with a scalar value of their own form.
const PORT_SCALARS: &[&str] = &[
    "constant",
    "hamming1",
    "clock_period",
    "cdc_control_setup",
    "cdc_control_hold",
    // shown in the clause 6 examples
    "virtual_port",
    "frequency",
];

/// Canonical order of the attributes when writing.
const PORT_ORDER: &[&str] = &[
    "direction",
    "type",
    "polarity",
    "logic",
    "associated_from_clocks",
    "associated_to_clocks",
    "associated_from_reset",
    "associated_to_reset",
    "associated_inputs",
    "associated_outputs",
    "cdc_control",
    "cdc_data_from_clock",
    "cdc_control_setup",
    "cdc_control_hold",
    "sampling_edge",
    "hamming1",
    "cdc_static",
    "constant",
    "ignore",
    "rdc_control",
    "blocking_polarity",
    "rdc_data_from_reset",
    "rdc_data_to_reset",
    "rdc_data_to_clock",
    "rdc_clock_gate_location",
    "clock_period",
    "virtual_port",
    "frequency",
];

fn known_port_attr(a: &str) -> bool {
    PORT_ENUMS.iter().any(|e| e.0 == a) || PORT_LISTS.contains(&a) || PORT_SCALARS.contains(&a)
}

/// Commands of a Tcl file: (line, text) with continuation lines joined and
/// comments dropped. Braces and quotes group across lines.
fn commands(src: &str) -> Result<Vec<(u32, String)>, (u32, String)> {
    let c: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut start = 1u32;
    let mut line = 1u32;
    let mut depth = 0i32;
    let mut quote = false;
    let mut i = 0;
    let flush = |cur: &mut String, start: u32, out: &mut Vec<(u32, String)>| {
        let t = cur.trim();
        if !t.is_empty() {
            out.push((start, t.to_string()));
        }
        cur.clear();
    };
    while i < c.len() {
        let ch = c[i];
        if cur.trim().is_empty() && depth == 0 && !quote {
            if ch == '#' {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            if !ch.is_whitespace() {
                start = line;
            }
        }
        match ch {
            '\\' if i + 1 < c.len() && c[i + 1] == '\n' => {
                cur.push(' ');
                line += 1;
                i += 2;
                continue;
            }
            '\\' if i + 2 < c.len() && c[i + 1] == '\r' && c[i + 2] == '\n' => {
                cur.push(' ');
                line += 1;
                i += 3;
                continue;
            }
            '\\' if i + 1 < c.len() => {
                cur.push(ch);
                cur.push(c[i + 1]);
                i += 2;
                continue;
            }
            '{' if !quote => depth += 1,
            '}' if !quote => {
                depth -= 1;
                if depth < 0 {
                    return Err((line, "unmatched close brace".into()));
                }
            }
            '"' if depth == 0 => quote = !quote,
            '\n' if depth == 0 && !quote => {
                flush(&mut cur, start, &mut out);
                line += 1;
                i += 1;
                continue;
            }
            ';' if depth == 0 && !quote => {
                flush(&mut cur, start, &mut out);
                i += 1;
                // `; # comment` ends the line
                let mut j = i;
                while j < c.len() && (c[j] == ' ' || c[j] == '\t') {
                    j += 1;
                }
                if j < c.len() && c[j] == '#' {
                    while j < c.len() && c[j] != '\n' {
                        j += 1;
                    }
                    i = j;
                }
                continue;
            }
            '\n' => line += 1,
            '\r' => {
                i += 1;
                continue;
            }
            _ => {}
        }
        cur.push(ch);
        i += 1;
    }
    if depth != 0 {
        return Err((start, "unmatched open brace".into()));
    }
    if quote {
        return Err((start, "unmatched quote".into()));
    }
    flush(&mut cur, start, &mut out);
    Ok(out)
}

/// Split `-key value` options; the first non-option word (if any) is the
/// positional name. Returns (positional, options in order).
fn options(words: &[String]) -> Result<Options, String> {
    let mut pos = None;
    let mut opts = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = &words[i];
        if let Some(k) = w.strip_prefix('-')
            && !k.is_empty()
            && !k.starts_with(|c: char| c.is_ascii_digit())
        {
            let v = words
                .get(i + 1)
                .ok_or_else(|| format!("option '-{k}' needs a value"))?;
            opts.push((k.to_string(), v.clone()));
            i += 2;
        } else {
            if pos.is_some() {
                return Err(format!("unexpected argument '{w}'"));
            }
            pos = Some(w.clone());
            i += 1;
        }
    }
    Ok((pos, opts))
}

fn valid_constant(v: &str) -> bool {
    let v = v.trim();
    if v.is_empty() {
        return false;
    }
    let body = if let Some((w, r)) = v.split_once('\'') {
        if !w.is_empty() && !w.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let r = r.trim_start_matches(['s', 'S']);
        match r.chars().next() {
            Some('b' | 'B') => return r[1..].chars().all(|c| "01xXzZ_".contains(c)) && r.len() > 1,
            Some('h' | 'H') => {
                return r[1..].chars().all(|c| c.is_ascii_hexdigit() || c == '_') && r.len() > 1;
            }
            Some('d' | 'D') => {
                return r[1..].chars().all(|c| c.is_ascii_digit() || c == '_') && r.len() > 1;
            }
            _ => return false,
        }
    } else {
        v
    };
    if let Some(h) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        return !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit());
    }
    body.chars().all(|c| c.is_ascii_digit())
}

/// Parse one Accellera CDC Tcl file. Several modules may be described in
/// one file; each `set_module` starts a new one (a second `set_module` for
/// the same name continues it).
pub fn parse(file: &Arc<str>, src: &str) -> (Vec<AccModule>, Vec<Diag>) {
    let mut mods: Vec<AccModule> = Vec::new();
    let mut diags = Vec::new();
    let mut cur: Option<usize> = None;
    let cmds = match commands(src) {
        Ok(c) => c,
        Err((l, m)) => {
            diags.push(Diag::error("ACC-E01", Loc::new(file, l, 1), m));
            return (mods, diags);
        }
    };
    for (line, text) in cmds {
        let loc = Loc::new(file, line, 1);
        let words = match list::split(&text) {
            Ok(w) => w,
            Err(e) => {
                diags.push(Diag::error("ACC-E01", loc, e));
                continue;
            }
        };
        let Some(cmd) = words.first() else { continue };
        let cmd = cmd.strip_prefix("::").unwrap_or(cmd);
        let Some(name) = cmd.strip_prefix("accellera_cdc::") else {
            diags.push(Diag::warning(
                "ACC-W01",
                loc,
                format!("command '{cmd}' is not an accellera_cdc command: ignored"),
            ));
            continue;
        };
        if text.contains('$') {
            // variable substitution is not part of the (declarative) format
            diags.push(Diag::error(
                "ACC-E01",
                loc,
                "variable substitution is not supported in the Accellera CDC format".to_string(),
            ));
            continue;
        }
        let (pos, opts) = match options(&words[1..]) {
            Ok(x) => x,
            Err(e) => {
                diags.push(Diag::error("ACC-E01", loc, format!("{name}: {e}")));
                continue;
            }
        };
        let get_name = |opts: &[(String, String)], diags: &mut Vec<Diag>| -> Option<String> {
            let n = opts
                .iter()
                .rev()
                .find(|o| o.0 == "name")
                .map(|o| o.1.clone())
                .or_else(|| pos.clone());
            if n.as_deref().is_none_or(|s| s.trim().is_empty()) {
                diags.push(Diag::error(
                    "ACC-E02",
                    loc,
                    format!("{name}: the name is not specified"),
                ));
                return None;
            }
            if pos.is_some() && opts.iter().any(|o| o.0 == "name") {
                diags.push(Diag::error(
                    "ACC-E01",
                    loc,
                    format!("{name}: both a positional name and -name are given"),
                ));
                return None;
            }
            n
        };
        match name {
            "set_module" => {
                let Some(n) = get_name(&opts, &mut diags) else {
                    continue;
                };
                for (k, _) in &opts {
                    if k != "name" {
                        diags.push(Diag::error(
                            "ACC-E03",
                            loc,
                            format!("set_module: unknown attribute '-{k}'"),
                        ));
                    }
                }
                cur = Some(match mods.iter().position(|m| m.name == n) {
                    Some(i) => i,
                    None => {
                        mods.push(AccModule {
                            name: n,
                            loc,
                            ..Default::default()
                        });
                        mods.len() - 1
                    }
                });
            }
            "set_param"
            | "set_parameter"
            | "set_port"
            | "set_clock_group"
            | "set_reset_group"
            | "set_reset_assertion_sequence" => {
                let Some(mi) = cur else {
                    diags.push(Diag::error(
                        "ACC-E04",
                        loc,
                        format!("{name}: no module has been set with accellera_cdc::set_module"),
                    ));
                    continue;
                };
                let m = &mut mods[mi];
                match name {
                    "set_param" | "set_parameter" => {
                        let Some(n) = get_name(&opts, &mut diags) else {
                            continue;
                        };
                        let mut p = AccParam {
                            name: n,
                            typ: "int".into(),
                            value: String::new(),
                            ignore: false,
                        };
                        let mut ok = true;
                        for (k, v) in &opts {
                            match k.as_str() {
                                "name" => {}
                                "type" => {
                                    if !matches!(
                                        v.as_str(),
                                        "int" | "string" | "real" | "bool" | "boolean"
                                    ) {
                                        diags.push(Diag::error(
                                            "ACC-E05",
                                            loc,
                                            format!("set_param: invalid -type '{v}'"),
                                        ));
                                        ok = false;
                                    }
                                    p.typ = v.clone();
                                }
                                "value" => p.value = v.clone(),
                                "ignore" => {
                                    p.ignore =
                                        matches!(v.to_ascii_lowercase().as_str(), "1" | "true")
                                }
                                _ => {
                                    diags.push(Diag::error(
                                        "ACC-E03",
                                        loc,
                                        format!("set_param: unknown attribute '-{k}'"),
                                    ));
                                    ok = false;
                                }
                            }
                        }
                        if p.typ == "int"
                            && p.value.trim().parse::<i64>().is_err()
                            && !p.value.is_empty()
                        {
                            diags.push(Diag::error(
                                "ACC-E05",
                                loc,
                                format!("set_param: '{}' is not an int", p.value),
                            ));
                            ok = false;
                        }
                        if ok {
                            match m.params.iter_mut().find(|x| x.name == p.name) {
                                Some(x) => *x = p,
                                None => m.params.push(p),
                            }
                        }
                    }
                    "set_port" => {
                        let Some(n) = get_name(&opts, &mut diags) else {
                            continue;
                        };
                        let mut attrs: BTreeMap<String, Vec<String>> = BTreeMap::new();
                        let mut ok = true;
                        for (k, v) in &opts {
                            if k == "name" {
                                continue;
                            }
                            // singular spellings found in the standard's own examples
                            let plural = match k.as_str() {
                                "associated_from_clock" => Some("associated_from_clocks"),
                                "associated_to_clock" => Some("associated_to_clocks"),
                                _ => None,
                            };
                            if let Some(pl) = plural {
                                diags.push(Diag::warning(
                                    "ACC-W04",
                                    loc,
                                    format!("set_port {n}: '-{k}' read as '-{pl}'"),
                                ));
                            }
                            let k = &plural.map(String::from).unwrap_or_else(|| k.clone());
                            if !known_port_attr(k) {
                                diags.push(Diag::error(
                                    "ACC-E03",
                                    loc,
                                    format!("set_port {n}: unknown attribute '-{k}'"),
                                ));
                                ok = false;
                                continue;
                            }
                            let vals: Vec<String> = if PORT_LISTS.contains(&k.as_str()) {
                                match list::split(v) {
                                    Ok(x) => x,
                                    Err(e) => {
                                        diags.push(Diag::error("ACC-E01", loc, e));
                                        ok = false;
                                        continue;
                                    }
                                }
                            } else {
                                vec![v.trim().to_string()]
                            };
                            if let Some((_, allowed)) = PORT_ENUMS.iter().find(|e| e.0 == k) {
                                for x in &vals {
                                    if !allowed.contains(&x.as_str()) {
                                        diags.push(Diag::error(
                                            "ACC-E05",
                                            loc,
                                            format!(
                                                "set_port {n}: invalid -{k} '{x}' (one of {})",
                                                allowed.join(", ")
                                            ),
                                        ));
                                        ok = false;
                                    }
                                }
                            }
                            match k.as_str() {
                                "hamming1"
                                    if !matches!(
                                        v.to_ascii_lowercase().as_str(),
                                        "0" | "1" | "true" | "false"
                                    ) =>
                                {
                                    diags.push(Diag::error(
                                        "ACC-E05",
                                        loc,
                                        format!("set_port {n}: invalid -hamming1 '{v}'"),
                                    ));
                                    ok = false;
                                }
                                "cdc_control_setup" | "cdc_control_hold"
                                    if v.trim().parse::<i64>().is_err() =>
                                {
                                    diags.push(Diag::error(
                                        "ACC-E05",
                                        loc,
                                        format!("set_port {n}: -{k} takes an int, not '{v}'"),
                                    ));
                                    ok = false;
                                }
                                "constant" if !valid_constant(v) => {
                                    diags.push(Diag::error(
                                        "ACC-E05",
                                        loc,
                                        format!("set_port {n}: invalid -constant '{v}'"),
                                    ));
                                    ok = false;
                                }
                                _ => {}
                            }
                            attrs.insert(k.clone(), vals);
                        }
                        if !ok {
                            continue;
                        }
                        match m.ports.iter_mut().find(|p| p.name == n) {
                            Some(p) => {
                                p.attrs.extend(attrs);
                                p.loc = loc;
                            }
                            None => m.ports.push(AccPort {
                                name: n,
                                attrs,
                                loc,
                            }),
                        }
                    }
                    _ => {
                        let key = match name {
                            "set_clock_group" => "clocks",
                            "set_reset_group" => "resets",
                            _ => "assert_sequence",
                        };
                        let mut gname = None;
                        let mut members = None;
                        let mut ok = true;
                        for (k, v) in &opts {
                            if k == "name" {
                                gname = Some(v.clone());
                            } else if k == key {
                                match list::split(v) {
                                    Ok(x) => members = Some(x),
                                    Err(e) => {
                                        diags.push(Diag::error("ACC-E01", loc, e));
                                        ok = false;
                                    }
                                }
                            } else {
                                diags.push(Diag::error(
                                    "ACC-E03",
                                    loc,
                                    format!("{name}: unknown attribute '-{k}'"),
                                ));
                                ok = false;
                            }
                        }
                        if pos.is_some() {
                            diags.push(Diag::error(
                                "ACC-E01",
                                loc,
                                format!("{name}: unexpected argument '{}'", pos.clone().unwrap()),
                            ));
                            ok = false;
                        }
                        let Some(members) = members.filter(|v| !v.is_empty()) else {
                            if ok {
                                diags.push(Diag::error(
                                    "ACC-E02",
                                    loc,
                                    format!("{name}: -{key} is not specified"),
                                ));
                            }
                            continue;
                        };
                        if !ok {
                            continue;
                        }
                        let groups = match name {
                            "set_clock_group" => &mut m.clock_groups,
                            "set_reset_group" => &mut m.reset_groups,
                            _ => &mut m.assert_sequences,
                        };
                        let gname =
                            gname.unwrap_or_else(|| format!("{}{}", &key[..1], groups.len()));
                        if groups.iter().any(|g| g.0 == gname) {
                            diags.push(Diag::error(
                                "ACC-E06",
                                loc,
                                format!("{name}: the name '{gname}' is used twice (names shall be unique)"),
                            ));
                            continue;
                        }
                        groups.push((gname, members));
                    }
                }
            }
            _ => diags.push(Diag::error(
                "ACC-E03",
                loc,
                format!("unknown command 'accellera_cdc::{name}'"),
            )),
        }
    }
    for m in &mods {
        diags.extend(validate(m));
    }
    (mods, diags)
}

/// Cross-command checks of one module (clause 6.4/6.5 errors and the
/// conditions of clause 4).
pub fn validate(m: &AccModule) -> Vec<Diag> {
    let mut out = Vec::new();
    let params = m.int_params();
    let clocks: Vec<&str> = m
        .ports
        .iter()
        .filter(|p| p.is_clock())
        .map(|p| p.name.as_str())
        .collect();
    let resets: Vec<&str> = m
        .ports
        .iter()
        .filter(|p| matches!(p.typ(), "async_reset" | "virtual_reset") || p.typ() == "data")
        .map(|p| p.name.as_str())
        .collect();
    for p in &m.ports {
        if let Err(e) = p.selections(&params) {
            out.push(Diag::error(
                "ACC-E07",
                p.loc,
                format!("set_port {}: {e}", p.name),
            ));
        }
        let constant = p.has("constant");
        if !p.has("direction") && !p.is_virtual() {
            out.push(Diag::error(
                "ACC-E02",
                p.loc,
                format!("set_port {}: -direction is mandatory", p.name),
            ));
        }
        if matches!(p.typ(), "async_reset" | "cdc_control" | "rdc_control")
            && !p.has("polarity")
            && !constant
        {
            out.push(Diag::warning(
                "ACC-W02",
                p.loc,
                format!(
                    "set_port {}: -polarity is mandatory for type {}",
                    p.name,
                    p.typ()
                ),
            ));
        }
        if matches!(p.typ(), "cdc_control" | "rdc_control") && p.get("polarity") == Some("low_high")
        {
            out.push(Diag::error(
                "ACC-E05",
                p.loc,
                format!(
                    "set_port {}: polarity low_high is not allowed for {}",
                    p.name,
                    p.typ()
                ),
            ));
        }
        if p.is_clock() {
            for a in [
                "associated_from_clocks",
                "associated_to_clocks",
                "logic",
                "cdc_static",
            ] {
                if p.has(a) {
                    out.push(Diag::error(
                        "ACC-E08",
                        p.loc,
                        format!(
                            "set_port {}: -{a} does not apply to a port of type {}",
                            p.name,
                            p.typ()
                        ),
                    ));
                }
            }
        }
        for a in [
            "associated_from_clocks",
            "associated_to_clocks",
            "cdc_static",
            "rdc_data_to_clock",
        ] {
            for c in p.list(a) {
                if !clocks.contains(&c.as_str()) {
                    out.push(Diag::warning(
                        "ACC-W03",
                        p.loc,
                        format!(
                            "set_port {}: -{a} names '{c}', which is not a clock or virtual_clock port of module '{}'",
                            p.name, m.name
                        ),
                    ));
                }
            }
        }
        for a in [
            "associated_from_reset",
            "associated_to_reset",
            "rdc_data_from_reset",
            "rdc_data_to_reset",
        ] {
            for r in p.list(a) {
                if !resets.contains(&r.as_str()) {
                    out.push(Diag::warning(
                        "ACC-W03",
                        p.loc,
                        format!("set_port {}: -{a} names '{r}', which is not a reset port of module '{}'", p.name, m.name),
                    ));
                }
            }
        }
    }
    for (g, cl) in &m.clock_groups {
        for c in cl {
            if !clocks.contains(&c.as_str()) {
                out.push(Diag::error(
                    "ACC-E09",
                    m.loc,
                    format!(
                        "set_clock_group {g}: clock '{c}' is not a clock port of module '{}'",
                        m.name
                    ),
                ));
            }
        }
    }
    out
}

fn tcl_word(s: &str) -> String {
    list::quote(s)
}

/// Write one module in the Tcl format, one attribute per line.
pub fn write(m: &AccModule, header: &[String]) -> String {
    let mut s = String::new();
    for h in header {
        s.push_str("# ");
        s.push_str(h);
        s.push('\n');
    }
    s.push_str(&format!(
        "accellera_cdc::set_module -name {}\n",
        tcl_word(&m.name)
    ));
    for p in &m.params {
        s.push_str(&format!(
            "accellera_cdc::set_param -name {} -type {} -value {}{}\n",
            tcl_word(&p.name),
            tcl_word(&p.typ),
            tcl_word(&p.value),
            if p.ignore { " -ignore true" } else { "" }
        ));
    }
    for p in &m.ports {
        s.push_str(&format!(
            "accellera_cdc::set_port -name {}",
            tcl_word(&p.name)
        ));
        let mut keys: Vec<&String> = p.attrs.keys().collect();
        keys.sort_by_key(|k| PORT_ORDER.iter().position(|o| o == k).unwrap_or(usize::MAX));
        for k in keys {
            let v = &p.attrs[k];
            let val = if PORT_LISTS.contains(&k.as_str()) {
                if v.len() == 1 {
                    tcl_word(&v[0])
                } else {
                    format!(
                        "{{{}}}",
                        v.iter().map(|x| tcl_word(x)).collect::<Vec<_>>().join(" ")
                    )
                }
            } else {
                tcl_word(v.first().map(|x| x.as_str()).unwrap_or(""))
            };
            s.push_str(&format!(" \\\n    -{k} {val}"));
        }
        s.push('\n');
    }
    for (cmd, key, groups) in [
        ("set_clock_group", "clocks", &m.clock_groups),
        ("set_reset_group", "resets", &m.reset_groups),
        (
            "set_reset_assertion_sequence",
            "assert_sequence",
            &m.assert_sequences,
        ),
    ] {
        for (g, v) in groups {
            s.push_str(&format!(
                "accellera_cdc::{cmd} -name {} \\\n    -{key} {{{}}}\n",
                tcl_word(g),
                v.iter().map(|x| tcl_word(x)).collect::<Vec<_>>().join(" ")
            ));
        }
    }
    s
}

// ------------------------------------------------------------------ SVA

/// `$stable(x)` on `n` consecutive cycles, written as a `##1` chain rather
/// than `[*n]`: some simulators (Verilator) reject consecutive repetition of
/// a sampled-value function.
fn stable_run(id: &str, n: i64) -> String {
    vec![format!("$stable({id})"); n.max(1) as usize].join(" ##1 ")
}

fn sv_ident(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if t.starts_with(|c: char| c.is_ascii_digit()) {
        format!("_{t}")
    } else {
        t
    }
}

/// SystemVerilog literal of a `-constant` value.
fn sv_const(v: &str) -> String {
    let v = v.trim();
    if v.contains('\'') {
        v.to_string()
    } else if let Some(h) = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
        format!("'h{h}")
    } else if v.len() > 1 && v.chars().all(|c| c == '0' || c == '1') {
        format!("'b{v}")
    } else {
        format!("'d{v}")
    }
}

/// Closed-box CDC integrity assertions (clause 8) for module `m`: a checker
/// module with one input per real port, bound into every instance of `m`
/// (`bind m m_acc_sva ... (.*)`). Port widths come from the instance
/// (`$bits`), so an abstraction without ranges is enough.
///
/// Assertions, on the destination clock of the port and its sampling edge
/// (`-sampling_edge`, default `pos`), disabled while the port's receiver
/// reset (`-associated_to_reset`) is asserted:
/// - `-logic internal_sync`: a change is held for the two following
///   destination cycles (four edges, clause 8.2);
/// - `-hamming1`: at most one bit changes per destination cycle;
/// - a data port qualified by a `-type cdc_control` port: stable
///   `-cdc_control_setup` cycles before the control enables the crossing and
///   `-cdc_control_hold` cycles after it disables it (clause 8.3);
/// - `-cdc_static`: no change at any edge of the listed clocks;
/// - `-constant`: the declared value (deferred immediate assertion);
/// - `set_reset_assertion_sequence`: a reset is asserted only after the
///   ones before it in the sequence.
pub fn sva(m: &AccModule, header: &[String]) -> String {
    let name = sv_ident(&m.name);
    let checker = format!("{name}_acc_sva");
    let params = m.int_params();
    // real ports, by base name, in order
    let mut ports: Vec<(String, &AccPort)> = Vec::new();
    for p in &m.ports {
        if p.is_virtual() {
            continue;
        }
        for (base, _) in p.selections(&params).unwrap_or_default() {
            match ports.iter_mut().find(|x| x.0 == base) {
                Some(x) => x.1 = p,
                None => ports.push((base, p)),
            }
        }
    }
    let port = |n: &str| {
        m.port(n)
            .or_else(|| ports.iter().find(|x| x.0 == n).map(|x| x.1))
    };
    let real = |n: &str| ports.iter().any(|x| x.0 == n);
    // the clocking event of a destination clock list (first real clock)
    let clocking = |p: &AccPort, clocks: &[String]| -> Option<String> {
        let c = clocks
            .iter()
            .find(|c| real(c) && port(c).is_some_and(|x| !x.is_virtual()))?;
        let edge = if p.get("sampling_edge") == Some("neg") {
            "negedge"
        } else {
            "posedge"
        };
        Some(format!("{edge} {}", sv_ident(c)))
    };
    let asserted = |r: &str| -> Option<String> {
        let rp = port(r)?;
        if !real(r) {
            return None;
        }
        Some(match rp.get("polarity") {
            Some("high") => format!("{} == 1'b1", sv_ident(r)),
            _ => format!("{} == 1'b0", sv_ident(r)),
        })
    };
    let disable = |p: &AccPort| -> String {
        p.list("associated_to_reset")
            .iter()
            .find_map(|r| asserted(r))
            .map(|e| format!(" disable iff ({e})"))
            .unwrap_or_default()
    };
    let mut body = String::new();
    let mut n_assert = 0usize;
    // `text` holds the assertion; `{L}` in it is replaced by the label
    let mut emit = |body: &mut String, comment: String, label: String, text: String| {
        let stmt = if text.contains("{L}") {
            text.replace("{L}", &label)
        } else {
            format!("{label}: {text}")
        };
        body.push_str(&format!("    // {comment}\n    {stmt}\n"));
        n_assert += 1;
    };
    for (base, p) in &ports {
        let id = sv_ident(base);
        let to = p.list("associated_to_clocks");
        if p.direction() == "input"
            && let Some(v) = p.get("constant")
        {
            emit(
                &mut body,
                format!("{base}: analysed as the constant {v}"),
                format!("a_{id}_constant"),
                format!("always_comb {{L}}: assert final ({id} == {});", sv_const(v)),
            );
            continue;
        }
        for c in p.list("cdc_static") {
            if real(c) && port(c).is_some_and(|x| x.is_clock()) {
                let ci = sv_ident(c);
                emit(
                    &mut body,
                    format!("{base}: quasi-static with respect to {c} (-cdc_static)"),
                    format!("a_{id}_static_{ci}"),
                    format!("assert property (@(posedge {ci}) $stable({id}));"),
                );
            }
        }
        if p.direction() != "input" || p.is_clock() || p.typ() == "async_reset" {
            continue;
        }
        let Some(ev) = clocking(p, to) else {
            if p.logic("internal_sync") || p.has("hamming1") {
                body.push_str(&format!(
                    "    // {base}: no destination clock at the boundary (virtual or missing): not checked\n"
                ));
            }
            continue;
        };
        let dis = disable(p);
        if p.logic("internal_sync") {
            emit(
                &mut body,
                format!(
                    "{base}: synchronized inside the IP; a change is held for two destination cycles (clause 8.2)"
                ),
                format!("a_{id}_width"),
                format!(
                    "assert property (@({ev}){dis} $changed({id}) |=> {});",
                    stable_run(&id, 2)
                ),
            );
        }
        if matches!(p.get("hamming1").map(|v| v.to_ascii_lowercase()), Some(ref v) if v == "1" || v == "true")
        {
            emit(
                &mut body,
                format!("{base}: Hamming distance 1 between consecutive values (-hamming1)"),
                format!("a_{id}_hamming1"),
                format!("assert property (@({ev}){dis} $onehot0({id} ^ $past({id})));"),
            );
        }
        // qualified by a CDC control port
        let ctl = p.list("cdc_control").first().cloned().or_else(|| {
            m.ports
                .iter()
                .find(|c| {
                    c.typ() == "cdc_control"
                        && c.list("associated_inputs")
                            .iter()
                            .any(|x| x == &p.name || split_index(x).0 == base)
                })
                .map(|c| c.name.clone())
        });
        if let Some(c) = ctl
            && let Some(cp) = port(&c)
            && real(&c)
        {
            let ci = sv_ident(&c);
            let (on, off) = if cp.get("polarity") == Some("low") {
                (format!("$fell({ci})"), format!("$rose({ci})"))
            } else {
                (format!("$rose({ci})"), format!("$fell({ci})"))
            };
            let setup = cp
                .get("cdc_control_setup")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            let hold = cp
                .get("cdc_control_hold")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            if setup > 0 {
                let conj: Vec<String> = (1..=setup)
                    .map(|i| format!("{id} == $past({id}, {i})"))
                    .collect();
                emit(
                    &mut body,
                    format!(
                        "{base}: stable {setup} destination cycle(s) before {c} enables the crossing (clause 8.3)"
                    ),
                    format!("a_{id}_setup"),
                    format!(
                        "assert property (@({ev}){dis} {on} |-> ({}));",
                        conj.join(" && ")
                    ),
                );
            } else if setup < 0 {
                body.push_str(&format!("    // {base}: may toggle up to {} cycle(s) after {c} enables (negative setup): no assertion\n", -setup));
            }
            if hold > 0 {
                emit(
                    &mut body,
                    format!(
                        "{base}: stable for {hold} destination cycle(s) from the cycle {c} disables the crossing (clause 8.3)"
                    ),
                    format!("a_{id}_hold"),
                    format!(
                        "assert property (@({ev}){dis} {off} |-> {});",
                        stable_run(&id, hold)
                    ),
                );
            } else if hold < 0 {
                body.push_str(&format!("    // {base}: may change up to {} cycle(s) before {c} disables (negative hold): no assertion\n", -hold));
            }
        }
    }
    // clause 5: an rdc_control is in its blocking state when the source
    // reset it blocks is asserted
    for (base, p) in &ports {
        if p.typ() != "rdc_control" {
            continue;
        }
        let Some(bp) = p.get("blocking_polarity") else {
            continue;
        };
        let v = if matches!(bp, "1" | "high") {
            "1'b1"
        } else {
            "1'b0"
        };
        for r in p.list("rdc_data_from_reset") {
            let Some(rp) = port(r).filter(|_| real(r)) else {
                body.push_str(&format!(
                    "    // {base}: source reset {r} is not at the boundary: blocking state not checked\n"
                ));
                continue;
            };
            let edge = if rp.get("polarity") == Some("high") {
                "posedge"
            } else {
                "negedge"
            };
            let id = sv_ident(base);
            emit(
                &mut body,
                format!("{base}: in its blocking state ({v}) when {r} is asserted (clause 5)"),
                format!("a_{id}_blocks_{}", sv_ident(r)),
                format!(
                    "always @({edge} {}) {{L}}: assert final ({id} == {v});",
                    sv_ident(r)
                ),
            );
        }
    }
    for (sname, seq) in &m.assert_sequences {
        for w in seq.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            let (Some(ea), Some(_)) = (asserted(a), asserted(b)) else {
                continue;
            };
            let bp = port(b).unwrap();
            let edge = if bp.get("polarity") == Some("high") {
                "posedge"
            } else {
                "negedge"
            };
            emit(
                &mut body,
                format!("reset sequence {sname}: {a} is asserted before {b}"),
                format!(
                    "a_{}_{}_before_{}",
                    sv_ident(sname),
                    sv_ident(a),
                    sv_ident(b)
                ),
                format!(
                    "always @({edge} {}) {{L}}: assert final ({ea});",
                    sv_ident(b)
                ),
            );
        }
    }
    let mut s = String::new();
    for h in header {
        s.push_str(&format!("// {h}\n"));
    }
    let wparams: Vec<String> = ports
        .iter()
        .map(|(b, _)| format!("parameter int W_{} = 1", sv_ident(b)))
        .collect();
    let decls: Vec<String> = ports
        .iter()
        .map(|(b, _)| format!("    input logic [W_{0}-1:0] {0}", sv_ident(b)))
        .collect();
    let head = if ports.is_empty() {
        format!("module {checker};\n")
    } else {
        format!(
            "module {checker} #(\n    {}\n) (\n{}\n);\n",
            wparams.join(",\n    "),
            decls.join(",\n")
        )
    };
    s.push_str(&format!(
        "// {n_assert} assertion(s) for module {}\n{head}{body}endmodule\n\n",
        m.name
    ));
    let binds: Vec<String> = ports
        .iter()
        .map(|(b, _)| format!(".W_{0}($bits({0}))", sv_ident(b)))
        .collect();
    s.push_str(&format!(
        "bind {name} {checker} #({}) u_{checker} (.*);\n",
        binds.join(", ")
    ));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(src: &str) -> (Vec<AccModule>, Vec<Diag>) {
        parse(&Arc::from("t.tcl"), src)
    }
    fn rules(d: &[Diag]) -> Vec<&str> {
        d.iter().map(|x| x.rule).collect()
    }

    const IP: &str = r#"
# an IP with two clocks
accellera_cdc::set_module -name ip0
accellera_cdc::set_param -name W -type int -value 8
accellera_cdc::set_port -name clk_a -direction input -type clock
accellera_cdc::set_port clk_b -direction input -type clock
accellera_cdc::set_port -name {din[W-1:0]} \
    -direction input \
    -type data \
    -associated_to_clocks clk_b \
    -logic internal_sync ; # synchronized inside
accellera_cdc::set_port -name rst_n -direction input -type async_reset \
    -polarity low -associated_to_clocks {clk_a clk_b}
accellera_cdc::set_port -name dout -direction output -type data -associated_from_clocks clk_a
accellera_cdc::set_port -name dout -logic combo
accellera_cdc::set_clock_group -name g -clocks {clk_a clk_b}
"#;

    #[test]
    fn parses_and_merges() {
        let (m, d) = p(IP);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(m.len(), 1);
        let m = &m[0];
        assert_eq!(m.name, "ip0");
        assert_eq!(m.ports.len(), 5);
        let din = m.port("din[W-1:0]").unwrap();
        assert!(din.logic("internal_sync"));
        assert_eq!(
            din.selections(&m.int_params()).unwrap(),
            vec![("din".into(), Some((7, 0)))]
        );
        assert_eq!(m.port_of_pin("din[3]").unwrap().name, "din[W-1:0]");
        assert!(m.port_of_pin("din[8]").is_none());
        let dout = m.port("dout").unwrap();
        assert_eq!(dout.list("associated_from_clocks"), ["clk_a"]);
        assert!(dout.logic("combo"), "the second set_port overrides/adds");
        assert_eq!(
            m.port("rst_n").unwrap().list("associated_to_clocks"),
            ["clk_a", "clk_b"]
        );
        assert_eq!(
            m.clock_groups,
            vec![("g".to_string(), vec!["clk_a".to_string(), "clk_b".into()])]
        );
        assert_eq!(m.port("din[W-1:0]").unwrap().loc.line, 7);
    }

    #[test]
    fn roundtrip() {
        let (m, _) = p(IP);
        let text = write(&m[0], &["header".into()]);
        let (m2, d2) = p(&text);
        assert!(d2.is_empty(), "{d2:?}\n{text}");
        // locations differ; compare the content
        let strip = |m: &AccModule| {
            let mut m = m.clone();
            m.loc = Loc::none();
            m.ports.iter_mut().for_each(|p| p.loc = Loc::none());
            m
        };
        assert_eq!(strip(&m[0]), strip(&m2[0]));
    }

    #[test]
    fn errors() {
        let (_, d) = p("accellera_cdc::set_port -name a -direction input\n");
        assert_eq!(rules(&d), ["ACC-E04"]);
        let (_, d) = p("accellera_cdc::set_module\n");
        assert_eq!(rules(&d), ["ACC-E02"]);
        let (_, d) = p(
            "accellera_cdc::set_module -name m\naccellera_cdc::set_port -name a -direction sideways\n",
        );
        assert_eq!(rules(&d), ["ACC-E05"]);
        let (_, d) = p(
            "accellera_cdc::set_module -name m\naccellera_cdc::set_port -name a -direction input -colour red\n",
        );
        assert_eq!(rules(&d), ["ACC-E03"]);
        let (_, d) = p(
            "accellera_cdc::set_module -name m\naccellera_cdc::set_clock_group -name g -clocks {x}\n",
        );
        assert_eq!(rules(&d), ["ACC-E09"]);
        let (_, d) = p(
            "accellera_cdc::set_module -name m\naccellera_cdc::set_port -name {a[Q:0]} -direction input\n",
        );
        assert_eq!(rules(&d), ["ACC-E07"]);
        let (_, d) = p(
            "accellera_cdc::set_module -name m\naccellera_cdc::set_port -name c -direction input -type clock -associated_to_clocks c\n",
        );
        assert_eq!(rules(&d), ["ACC-E08"]);
        let (_, d) = p(
            "accellera_cdc::set_module -name m\naccellera_cdc::set_port -name c -direction input -type cdc_control -polarity low_high\n",
        );
        assert_eq!(rules(&d), ["ACC-E05"]);
        let (_, d) = p(
            "accellera_cdc::set_module -name m\naccellera_cdc::set_port -name a -direction input -constant 2'b2\n",
        );
        assert_eq!(rules(&d), ["ACC-E05"]);
        let (_, d) = p("set_port -name a\n");
        assert_eq!(rules(&d), ["ACC-W01"]);
        let (_, d) = p(
            "accellera_cdc::set_module -name m\naccellera_cdc::set_port -name a -direction input -associated_to_clocks nope\n",
        );
        assert_eq!(rules(&d), ["ACC-W03"]);
        let (_, d) = p("accellera_cdc::set_module -name m { \n");
        assert_eq!(rules(&d), ["ACC-E01"]);
    }

    #[test]
    fn selections() {
        let pr = BTreeMap::from([("MSB".to_string(), 15i64), ("LSB".into(), 0)]);
        let port = |n: &str| AccPort {
            name: n.into(),
            attrs: BTreeMap::new(),
            loc: Loc::none(),
        };
        assert_eq!(
            port("{RegA[MSB:LSB]}").selections(&pr).unwrap(),
            vec![("RegA".into(), Some((15, 0)))]
        );
        assert_eq!(
            port("{{RegA[7:5]} {RegA[2]} {RegA[0]}}")
                .selections(&pr)
                .unwrap(),
            vec![
                ("RegA".into(), Some((7, 5))),
                ("RegA".into(), Some((2, 2))),
                ("RegA".into(), Some((0, 0)))
            ]
        );
        assert_eq!(
            port("[4:0]RegA[7:0]").selections(&pr).unwrap(),
            vec![("RegA".into(), Some((7, 0)))]
        );
        assert_eq!(
            port("RegA[MSB:-LSB]").selections(&pr).unwrap(),
            vec![("RegA".into(), Some((15, 0)))]
        );
        assert_eq!(split_index("a[3]"), ("a", Some(3)));
        assert!(
            valid_constant("0")
                && valid_constant("4'hA")
                && valid_constant("0x1f")
                && !valid_constant("zz")
        );
    }
}

#[cfg(test)]
mod sva_tests {
    use super::*;

    #[test]
    fn assertions_of_every_kind() {
        let (m, d) = parse(&Arc::from("ipc.tcl"), include_str!("ipc.tcl"));
        assert!(d.is_empty(), "{d:?}");
        let sv = sva(&m[0], &["h".into()]);
        for want in [
            "module ipc_acc_sva #(",
            "    input logic [W_d-1:0] d",
            "a_s_width: assert property (@(posedge clk) disable iff (rst_n == 1'b0) $changed(s) |=> $stable(s) ##1 $stable(s));",
            "a_g_hamming1: assert property (@(posedge clk) $onehot0(g ^ $past(g)));",
            "a_d_setup: assert property (@(posedge clk) $rose(en) |-> (d == $past(d, 1) && d == $past(d, 2)));",
            "a_d_hold: assert property (@(posedge clk) $fell(en) |-> $stable(d));",
            "always_comb a_mode_constant: assert final (mode == 'd1);",
            "a_st_static_clk: assert property (@(posedge clk) $stable(st));",
            "always @(negedge rst_n) a_seq_rst2_n_before_rst_n: assert final (rst2_n == 1'b0);",
            "bind ipc ipc_acc_sva #(",
            "u_ipc_acc_sva (.*);",
        ] {
            assert!(sv.contains(want), "missing {want}\n{sv}");
        }
        // every assertion has a unique label
        let labels: Vec<&str> = sv
            .lines()
            .filter_map(|l| {
                l.split_once(": assert")
                    .map(|x| x.0.trim().rsplit(' ').next().unwrap())
            })
            .collect();
        let mut u = labels.clone();
        u.sort();
        u.dedup();
        assert_eq!(u.len(), labels.len());
        assert_eq!(labels.len(), 9);
    }

    #[test]
    fn negative_margins_and_virtual_clocks_are_comments() {
        let src = "accellera_cdc::set_module -name m\n\
            accellera_cdc::set_port -name v -direction output -type virtual_clock\n\
            accellera_cdc::set_port -name clk -direction input -type clock\n\
            accellera_cdc::set_port -name a -direction input -type data -associated_to_clocks v -logic internal_sync\n\
            accellera_cdc::set_port -name c -direction input -type cdc_control -polarity low -associated_to_clocks clk -cdc_control_setup -2 -cdc_control_hold 0\n\
            accellera_cdc::set_port -name {x[3:0]} -direction input -type data -associated_to_clocks clk -cdc_control c -sampling_edge neg\n";
        let (m, d) = parse(&Arc::from("m.tcl"), src);
        assert!(d.is_empty(), "{d:?}");
        let sv = sva(&m[0], &[]);
        assert!(
            sv.contains("// a: no destination clock at the boundary"),
            "{sv}"
        );
        assert!(
            sv.contains("// x: may toggle up to 2 cycle(s) after c enables"),
            "{sv}"
        );
        assert!(
            !sv.contains("a_x_setup") && !sv.contains("a_x_hold"),
            "{sv}"
        );
        assert!(!sv.contains("W_v"), "virtual clocks are not ports: {sv}");
        assert!(sv.contains("// 0 assertion(s) for module m"), "{sv}");
    }

    #[test]
    fn rdc_control_blocking_state() {
        let src = "accellera_cdc::set_module -name r\n\
            accellera_cdc::set_port -name clk -direction input -type clock\n\
            accellera_cdc::set_port -name rst0_n -direction input -type async_reset -polarity low -associated_to_clocks clk\n\
            accellera_cdc::set_port -name rq -direction input -type rdc_control -polarity low -blocking_polarity low -associated_to_clocks clk -rdc_data_from_reset rst0_n\n\
            accellera_cdc::set_port -name rq2 -direction input -type rdc_control -polarity high -blocking_polarity 1 -associated_to_clocks clk -rdc_data_from_reset vrst\n\
            accellera_cdc::set_port -name vrst -direction input -type virtual_reset\n";
        let (m, d) = parse(&Arc::from("r.tcl"), src);
        assert!(d.is_empty(), "{d:?}");
        let sv = sva(&m[0], &[]);
        assert!(
            sv.contains("always @(negedge rst0_n) a_rq_blocks_rst0_n: assert final (rq == 1'b0);"),
            "{sv}"
        );
        assert!(
            sv.contains("// rq2: source reset vrst is not at the boundary"),
            "{sv}"
        );
    }
}
