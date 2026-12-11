//! Timing exception commands: `set_false_path`, `set_max_delay`,
//! `set_min_delay` and `set_multicycle_path` (one [`Exception`] each).
//!
//! A child module of `interp`, so the handlers use the interpreter's option
//! parser and object database directly.

use super::Interp;
use crate::cons::*;

use crate::list;
use q3acdc_text::Diag;

/// The commands handled here.
pub(super) const EXC_CMDS: &[&str] = &[
    "set_false_path",
    "set_max_delay",
    "set_min_delay",
    "set_multicycle_path",
];

/// `-rise_*`/`-fall_*` options and the plain option each is folded into.
fn plain_option(a: &str) -> &str {
    match a {
        "-rise_from" | "-fall_from" => "-from",
        "-rise_to" | "-fall_to" => "-to",
        "-rise_through" | "-fall_through" => "-through",
        _ => a,
    }
}

/// Which side of a path an object list describes (how plain names resolve).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    /// `-from`/`-to`: a clock, port, cell, pin or net (in that order).
    End,
    /// `-through`: a pin, net, cell or port.
    Through,
}

impl Interp<'_> {
    /// `set_false_path`, `set_max_delay`, `set_min_delay`, `set_multicycle_path`.
    pub(super) fn cmd_exception(
        &mut self,
        cmd: &str,
        args: &[String],
        line: u32,
    ) -> Result<(), Diag> {
        let args: Vec<String> = args.iter().map(|a| plain_option(a).to_string()).collect();
        let flags: &[&str] = match cmd {
            "set_false_path" => &["-setup", "-hold", "-rise", "-fall"],
            "set_max_delay" => &["-datapath_only", "-rise", "-fall"],
            "set_min_delay" => &["-rise", "-fall"],
            _ => &["-setup", "-hold", "-start", "-end", "-rise", "-fall"],
        };
        let (valued, multi) = (&["-comment"], &["-from", "-to", "-through"]);
        if self.mode == super::SdcMode::Lenient {
            // `opts` drops unknown options silently in lenient mode: report them
            let mut k = 0;
            while k < args.len() {
                let a = args[k].as_str();
                if valued.contains(&a) || multi.contains(&a) {
                    k += 1;
                } else if a.starts_with('-')
                    && !flags.contains(&a)
                    && crate::expr::parse_num(a).is_none()
                {
                    self.diags.push(Diag::warning(
                        "SDC-W03",
                        self.loc(line),
                        format!("{cmd}: option '{a}' is not supported; ignored"),
                    ));
                }
                k += 1;
            }
        }
        let (o, pos) = self.opts(cmd, &args, flags, valued, multi, line)?;
        let has = |f: &str| o.contains_key(f);
        let value = |s: &Self| -> Result<Option<f64>, Diag> {
            match pos.as_slice() {
                [] if cmd == "set_false_path" => Ok(None),
                [v] if cmd != "set_false_path" => s.num(v, cmd, line).map(Some),
                [] => Err(Diag::error(
                    "SDC-E01",
                    s.loc(line),
                    format!("{cmd}: needs a value"),
                )),
                _ => Err(Diag::error(
                    "SDC-E01",
                    s.loc(line),
                    format!("{cmd}: unexpected argument '{}'", pos.last().unwrap()),
                )),
            }
        };
        let v = value(self)?;
        let kind = match cmd {
            "set_false_path" => {
                let (s, h) = (has("-setup"), has("-hold"));
                ExcKind::FalsePath {
                    setup: s || !h,
                    hold: h || !s,
                }
            }
            "set_max_delay" => ExcKind::MaxDelay {
                delay_ps: (v.unwrap_or(0.0) * self.time_unit_ps).round() as i64,
                datapath_only: has("-datapath_only"),
            },
            "set_min_delay" => ExcKind::MinDelay {
                delay_ps: (v.unwrap_or(0.0) * self.time_unit_ps).round() as i64,
            },
            _ => {
                let m = v.unwrap_or(0.0);
                if m.fract() != 0.0 || m < 0.0 {
                    return Err(Diag::error(
                        "SDC-E03",
                        self.loc(line),
                        format!("{cmd}: '{m}' is not a non-negative integer multiplier"),
                    ));
                }
                ExcKind::Multicycle {
                    mult: m as i64,
                    hold: has("-hold") && !has("-setup"),
                    start: has("-start"),
                }
            }
        };
        if !has("-from") && !has("-to") && !has("-through") {
            return Err(Diag::error(
                "SDC-E03",
                self.loc(line),
                format!("{cmd}: needs -from, -to or -through"),
            ));
        }
        let from = match o.get("-from") {
            Some(v) => Some(self.exc_objects(v, Side::End, line)?),
            None => None,
        };
        let to = match o.get("-to") {
            Some(v) => Some(self.exc_objects(v, Side::End, line)?),
            None => None,
        };
        let mut through = Vec::new();
        for t in o.get("-through").map(|v| v.as_slice()).unwrap_or(&[]) {
            through.push(self.exc_objects(std::slice::from_ref(t), Side::Through, line)?);
        }
        self.cons.exceptions.push(Exception {
            kind,
            from,
            through,
            to,
            loc: self.loc(line),
        });
        Ok(())
    }

    /// Resolve the objects of one exception option: collection elements
    /// (`get_*` results) as they are, plain names by `side` (a defined clock
    /// first for `-from`/`-to`). Names that match nothing are SDC-W01.
    fn exc_objects(&mut self, items: &[String], side: Side, line: u32) -> Result<Vec<Obj>, Diag> {
        let mut out: Vec<Obj> = Vec::new();
        for it in items {
            for e in list::split(it).map_err(|e| Diag::error("SDC-E01", self.loc(line), e))? {
                if let Some(o) = Obj::decode(&e) {
                    if side == Side::Through && o.kind == ObjKind::Clock {
                        return Err(Diag::error(
                            "SDC-E03",
                            self.loc(line),
                            format!("-through cannot name clock '{}'", o.name),
                        ));
                    }
                    if !out.contains(&o) {
                        out.push(o);
                    }
                    continue;
                }
                let found = self.exc_lookup(&e, side);
                if found.is_empty() {
                    self.diags.push(
                        Diag::warning("SDC-W01", self.loc(line), format!("object '{e}' not found"))
                            .with_objects(vec![e.clone()]),
                    );
                }
                for o in found {
                    if !out.contains(&o) {
                        out.push(o);
                    }
                }
            }
        }
        Ok(out)
    }

    /// Plain-name lookup: the first object kind with a match wins.
    fn exc_lookup(&self, name: &str, side: Side) -> Vec<Obj> {
        let wrap = |kind: ObjKind, v: Vec<String>| -> Vec<Obj> {
            v.into_iter().map(|name| Obj { kind, name }).collect()
        };
        if side == Side::End && self.cons.clock(name).is_some() {
            return vec![Obj {
                kind: ObjKind::Clock,
                name: name.to_string(),
            }];
        }
        let order: &[ObjKind] = match side {
            Side::End => &[ObjKind::Port, ObjKind::Cell, ObjKind::Pin, ObjKind::Net],
            Side::Through => &[ObjKind::Pin, ObjKind::Net, ObjKind::Cell, ObjKind::Port],
        };
        for &k in order {
            let v = match k {
                ObjKind::Port => self.db.ports(name),
                ObjKind::Cell => self.db.cells(name, false),
                ObjKind::Pin => self.db.pins(name, false),
                _ => self.db.nets(name, false),
            };
            if !v.is_empty() {
                return wrap(k, v);
            }
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ObjectDb, SdcMode};
    use super::*;
    use q3acdc_text::glob::glob_match;
    use std::sync::Arc;

    struct Db;
    fn pick(names: &[&str], p: &str) -> Vec<String> {
        names
            .iter()
            .filter(|n| glob_match(p, n))
            .map(|s| s.to_string())
            .collect()
    }
    impl ObjectDb for Db {
        fn ports(&self, p: &str) -> Vec<String> {
            pick(&["clk_a", "clk_b", "din", "dout"], p)
        }
        fn cells(&self, p: &str, _: bool) -> Vec<String> {
            pick(&["u_sync.s1", "u_sync.s2", "src_reg"], p)
        }
        fn pins(&self, p: &str, _: bool) -> Vec<String> {
            pick(&["u_sync.s1/D", "u_sync.s1/Q"], p)
        }
        fn nets(&self, p: &str, _: bool) -> Vec<String> {
            pick(&["n1", "n2"], p)
        }
    }

    const CLOCKS: &str = "create_clock -name A -period 10 [get_ports clk_a]\n\
                          create_clock -name B -period 7 [get_ports clk_b]\n";

    fn run(mode: SdcMode, src: &str) -> Interp<'static> {
        static DB: Db = Db;
        let mut it = Interp::new(&DB, mode);
        it.run_file(&Arc::from("x.sdc"), &format!("{CLOCKS}{src}"));
        it
    }

    fn rules(it: &Interp) -> Vec<(&'static str, u32)> {
        it.diags.iter().map(|d| (d.rule, d.loc.line)).collect()
    }

    fn names(v: &ExcObjs) -> Vec<String> {
        v.as_ref()
            .map(|v| v.iter().map(|o| o.encode()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn false_path_between_clocks() {
        let it = run(
            SdcMode::Strict,
            "set_false_path -from [get_clocks A] -to [get_clocks B]\nset_false_path -setup -from B -to A\n",
        );
        assert_eq!(rules(&it), vec![]);
        let x = &it.cons.exceptions;
        assert_eq!(x.len(), 2);
        assert_eq!(
            x[0].kind,
            ExcKind::FalsePath {
                setup: true,
                hold: true
            }
        );
        assert_eq!(names(&x[0].from), vec!["clock:A"]);
        assert_eq!(names(&x[0].to), vec!["clock:B"]);
        assert_eq!(x[0].loc.line, 3);
        assert_eq!(x[0].clock_pair(), Some((vec!["A"], vec!["B"])));
        // plain names resolve to a defined clock first
        assert_eq!(
            x[1].kind,
            ExcKind::FalsePath {
                setup: true,
                hold: false
            }
        );
        assert_eq!(x[1].clock_pair(), Some((vec!["B"], vec!["A"])));
        assert_eq!(x[1].command(), "set_false_path");
    }

    #[test]
    fn delays_follow_set_units() {
        let it = run(
            SdcMode::Strict,
            "set_units -time ps\nset_max_delay 350 -datapath_only -to B\nset_min_delay -20 -to B\n",
        );
        assert_eq!(rules(&it), vec![]);
        let x = &it.cons.exceptions;
        assert_eq!(
            x[0].kind,
            ExcKind::MaxDelay {
                delay_ps: 350,
                datapath_only: true
            }
        );
        assert_eq!(x[1].kind, ExcKind::MinDelay { delay_ps: -20 });
    }

    #[test]
    fn max_min_delay_and_multicycle() {
        let it = run(
            SdcMode::Strict,
            "set_max_delay 3.5 -datapath_only -from [get_cells src_reg] -to [get_pins u_sync.s1/D]\n\
             set_min_delay -0.2 -rise_from din -fall_to [get_cells u_sync.s1]\n\
             set_multicycle_path 3 -setup -end -from A -to B\n\
             set_multicycle_path -hold 2 -start -from A -to B\n",
        );
        assert_eq!(rules(&it), vec![]);
        let x = &it.cons.exceptions;
        assert_eq!(
            x[0].kind,
            ExcKind::MaxDelay {
                delay_ps: 3500,
                datapath_only: true
            }
        );
        assert_eq!(names(&x[0].from), vec!["cell:src_reg"]);
        assert_eq!(names(&x[0].to), vec!["pin:u_sync.s1/D"]);
        assert_eq!(x[0].command(), "set_max_delay");
        assert_eq!(x[0].clock_pair(), None);
        assert_eq!(x[1].kind, ExcKind::MinDelay { delay_ps: -200 });
        assert_eq!(names(&x[1].from), vec!["port:din"]);
        assert_eq!(names(&x[1].to), vec!["cell:u_sync.s1"]);
        assert_eq!(
            x[2].kind,
            ExcKind::Multicycle {
                mult: 3,
                hold: false,
                start: false
            }
        );
        assert_eq!(
            x[3].kind,
            ExcKind::Multicycle {
                mult: 2,
                hold: true,
                start: true
            }
        );
    }

    #[test]
    fn through_lists_keep_their_order() {
        let it = run(
            SdcMode::Strict,
            "set_false_path -through n2 -rise_through [get_nets n1] -fall_through {u_sync.s1/D n2} -to dout\n",
        );
        assert_eq!(rules(&it), vec![]);
        let x = &it.cons.exceptions[0];
        assert_eq!(x.from, None);
        assert_eq!(names(&x.to), vec!["port:dout"]);
        let th: Vec<Vec<String>> = x
            .through
            .iter()
            .map(|v| v.iter().map(|o| o.encode()).collect())
            .collect();
        assert_eq!(
            th,
            vec![
                vec!["net:n2".to_string()],
                vec!["net:n1".into()],
                vec!["pin:u_sync.s1/D".into(), "net:n2".into()]
            ]
        );
    }

    #[test]
    fn errors_and_unknown_options() {
        // strict: an unknown option is SDC-E02 and the command is dropped
        let it = run(SdcMode::Strict, "set_false_path -from A -to B -foo\n");
        assert_eq!(rules(&it), vec![("SDC-E02", 3)]);
        assert!(it.cons.exceptions.is_empty());
        // lenient: SDC-W03, the exception is kept
        let it = run(SdcMode::Lenient, "set_false_path -from A -to B -foo\n");
        assert_eq!(rules(&it), vec![("SDC-W03", 3)]);
        assert_eq!(it.cons.exceptions.len(), 1);
        // -datapath_only belongs to set_max_delay only
        let it = run(SdcMode::Strict, "set_min_delay 1 -datapath_only -to B\n");
        assert_eq!(rules(&it), vec![("SDC-E02", 3)]);
        let it = run(
            SdcMode::Strict,
            "set_max_delay -to B\nset_multicycle_path 1.5 -to B\nset_false_path\n\
             set_false_path 3 -to B\nset_false_path -through [get_clocks A]\n",
        );
        assert_eq!(
            rules(&it),
            vec![
                ("SDC-E01", 3),
                ("SDC-E03", 4),
                ("SDC-E03", 5),
                ("SDC-E01", 6),
                ("SDC-E03", 7)
            ]
        );
        assert!(it.cons.exceptions.is_empty());
    }

    #[test]
    fn unmatched_objects_leave_an_empty_list() {
        let it = run(SdcMode::Strict, "set_false_path -from nothing* -to B\n");
        assert_eq!(rules(&it), vec![("SDC-W01", 3)]);
        let x = &it.cons.exceptions[0];
        assert_eq!(x.from, Some(vec![]));
        assert_eq!(x.clock_pair(), None);
    }

    #[test]
    fn exception_commands_cannot_be_redefined() {
        let it = run(SdcMode::Strict, "proc set_false_path {args} {}\n");
        assert_eq!(rules(&it), vec![("SDC-W04", 3)]);
    }
}
