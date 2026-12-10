//! `q3acdc-gui` — the Q3ACDC desktop GUI (brainstorm §7: P1 crossing browser,
//! source view, clock map; P3 schematic cone, waveform witness, waiver
//! editor), drawn with GPUI.
//!
//! The GUI only draws. Every model (filters, sorting, grouping, source
//! windows, clock map layout, waiver drafts, witness segments, schematic
//! layout) comes from the std-only `q3acdc-view` crate, which is tested on the
//! whole corpus. Analysis runs in-process through `q3acdc-app`.
//!
//! Usage:
//!   q3acdc-gui <manifest.q3acdc> [--waivers <file>]   analyse, then browse
//!   q3acdc-gui <report.json>                          browse a saved report
//!
//! The window draws its own menu bar (logo and Help menu): GPUI shows native
//! menus only on macOS, and Q3ACDC runs on Windows and Linux.

use gpui::{
    App, Application, Bounds, ClickEvent, Context, Div, FocusHandle, Hsla, Image, ImageFormat,
    KeyDownEvent, MouseButton, PathBuilder, Rgba, SharedString, Stateful, TitlebarOptions, Window,
    WindowBounds, WindowOptions, canvas, deferred, div, img, point, prelude::*, px, rgb, rgba,
    size, uniform_list,
};
use q3acdc_view::{
    ClockMap, Column, CrossingFilter, FindingFilter, Report, Schematic, SourceLoc, SourceWindow,
    WaiverDraft,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// The Q3ACDC logo (assets/logo/q3acdc-gui.png, cut from the VLSIT standard
/// logo), built into the binary so the GUI needs no files next to it.
const LOGO_PNG: &[u8] = include_bytes!("../../../assets/logo/q3acdc-gui.png");
/// Width / height of LOGO_PNG.
const LOGO_RATIO: f32 = 758. / 190.;

fn logo(height: f32) -> gpui::Img {
    static LOGO: OnceLock<Arc<Image>> = OnceLock::new();
    let image = LOGO
        .get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, LOGO_PNG.to_vec())))
        .clone();
    img(image).h(px(height)).w(px(height * LOGO_RATIO))
}

// ---------------------------------------------------------------- colours
const BG: u32 = 0x1b1e24;
const PANEL: u32 = 0x23272f;
const LINE: u32 = 0x343a46;
const FG: u32 = 0xe3e7ee;
const MUTED: u32 = 0x98a1b0;
const ACCENT: u32 = 0x5aa9e6;
const ERR: u32 = 0xef5350;
const WARN: u32 = 0xffb74d;
const OK: u32 = 0x81c784;
const INFO: u32 = 0x64b5f6;

fn hsla(c: u32) -> Hsla {
    rgb(c).into()
}

fn verdict_color(v: &str) -> u32 {
    match v {
        "VIOLATION" => ERR,
        "ASSUMED" => WARN,
        _ => OK,
    }
}

fn severity_color(s: &str) -> u32 {
    match s {
        "error" => ERR,
        "warning" => WARN,
        _ => INFO,
    }
}

fn taint_color(t: &str) -> u32 {
    if t == "meta" {
        ERR
    } else if t.starts_with("settled") {
        WARN
    } else if t == "clean" {
        OK
    } else {
        MUTED
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Crossings,
    Findings,
    Clocks,
    Templates,
    Waveform,
    Schematic,
}

impl Tab {
    const ALL: [Tab; 6] = [
        Tab::Crossings,
        Tab::Findings,
        Tab::Clocks,
        Tab::Templates,
        Tab::Waveform,
        Tab::Schematic,
    ];
    fn title(self) -> &'static str {
        match self {
            Tab::Crossings => "Crossings",
            Tab::Findings => "Findings",
            Tab::Clocks => "Clock map",
            Tab::Templates => "Templates",
            Tab::Waveform => "Waveform",
            Tab::Schematic => "Schematic",
        }
    }
}

/// A page of the Help menu, shown in a dialog over the window.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Help {
    Guide,
    Keys,
    Colours,
    Cli,
    About,
}

impl Help {
    const ALL: [Help; 5] = [
        Help::Guide,
        Help::Keys,
        Help::Colours,
        Help::Cli,
        Help::About,
    ];
    fn title(self) -> &'static str {
        match self {
            Help::Guide => "Quick guide",
            Help::Keys => "Keyboard shortcuts",
            Help::Colours => "Verdicts and colours",
            Help::Cli => "Command line",
            Help::About => "About Q3ACDC",
        }
    }
    fn shortcut(self) -> &'static str {
        match self {
            Help::Guide => "F1",
            _ => "",
        }
    }
}

/// Which text field the keyboard edits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    None,
    Filter,
    Reason,
}

struct Gui {
    title: String,
    report: Report,
    outcome: Option<q3acdc_app::Outcome>,
    waiver_file: Option<PathBuf>,
    tab: Tab,
    // crossings
    filter: CrossingFilter,
    sort: Column,
    desc: bool,
    rows: Vec<usize>,
    sel: Option<usize>,
    // findings
    ffilter: FindingFilter,
    frows: Vec<usize>,
    fsel: Option<usize>,
    clocks: ClockMap,
    // waiver editor
    waiver: Option<WaiverDraft>,
    waiver_msg: String,
    // schematic of the selected destination
    schematic: Option<(String, Result<Schematic, String>)>,
    focus: FocusHandle,
    edit: Edit,
    // Help menu: dropdown open, and the page shown in the dialog
    help_menu: bool,
    help: Option<Help>,
}

impl Gui {
    fn new(
        title: String,
        report: Report,
        outcome: Option<q3acdc_app::Outcome>,
        waiver_file: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Gui {
        let clocks = ClockMap::build(&report);
        let mut g = Gui {
            title,
            report,
            outcome,
            waiver_file,
            tab: Tab::Crossings,
            filter: CrossingFilter::default(),
            sort: Column::Verdict,
            desc: false,
            rows: Vec::new(),
            sel: None,
            ffilter: FindingFilter {
                show_waived: true,
                ..Default::default()
            },
            frows: Vec::new(),
            fsel: None,
            clocks,
            waiver: None,
            waiver_msg: String::new(),
            schematic: None,
            focus: cx.focus_handle(),
            edit: Edit::None,
            help_menu: false,
            help: None,
        };
        g.refresh();
        g
    }

    fn refresh(&mut self) {
        self.rows = self
            .report
            .crossing_view(&self.filter, self.sort, self.desc);
        self.frows = self.report.finding_view(&self.ffilter);
    }

    fn select_crossing(&mut self, k: usize) {
        self.sel = Some(k);
        self.schematic = None;
        let g = self.report.crossings[k].group.clone();
        self.waiver = WaiverDraft::for_group(&self.report, &g);
        self.waiver_msg.clear();
    }

    fn select_finding(&mut self, k: usize) {
        self.fsel = Some(k);
        self.waiver = Some(WaiverDraft::for_finding(&self.report.findings[k]));
        self.waiver_msg.clear();
    }

    fn build_schematic(&mut self) {
        let Some(k) = self.sel else {
            return;
        };
        let dest = self.report.crossings[k].dest.clone();
        if self.schematic.as_ref().is_some_and(|s| s.0 == dest) {
            return;
        }
        let r = match &self.outcome {
            None => Err("open a manifest (not a saved report) to draw cones".to_string()),
            Some(o) => match (o.sir.as_ref(), o.dom.as_ref()) {
                (Some(sir), Some(dom)) => q3acdc_app::cone::cone_json(
                    sir,
                    dom,
                    o.cdc.as_ref().map(|c| &c.taint),
                    &dest,
                    400,
                )
                .and_then(|j| Schematic::parse(&j.to_pretty())),
                _ => Err("the design did not elaborate".to_string()),
            },
        };
        self.schematic = Some((dest, r));
    }

    fn key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        // Help: F1 opens the guide, Escape closes the menu or the dialog
        if ks.key == "f1" {
            self.help_menu = false;
            self.help = Some(Help::Guide);
            self.edit = Edit::None;
            cx.notify();
            return;
        }
        if ks.key == "escape" && (self.help_menu || self.help.is_some()) {
            self.help_menu = false;
            self.help = None;
            cx.notify();
            return;
        }
        if self.help.is_some() {
            return;
        }
        // paste (ctrl-v / cmd-v) as typed text, newlines dropped
        let pasted = if ks.key == "v" && (ks.modifiers.control || ks.modifiers.platform) {
            cx.read_from_clipboard()
                .and_then(|c| c.text())
                .map(|t| t.replace(['\r', '\n'], " "))
        } else {
            None
        };
        let target: &mut String = match self.edit {
            Edit::None => return,
            Edit::Filter => &mut self.filter.text,
            Edit::Reason => match &mut self.waiver {
                Some(w) => &mut w.reason,
                None => return,
            },
        };
        if let Some(t) = pasted {
            target.push_str(&t);
            self.refresh();
            cx.notify();
            return;
        }
        match ks.key.as_str() {
            "backspace" => {
                target.pop();
            }
            "escape" | "enter" => self.edit = Edit::None,
            _ => {
                if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
                    return;
                }
                if let Some(ch) = &ks.key_char {
                    target.push_str(ch);
                }
            }
        }
        if self.edit == Edit::Filter || ks.key == "backspace" {
            self.refresh();
        }
        cx.notify();
    }
}

// ---------------------------------------------------------------- widgets

fn label(text: impl Into<SharedString>, color: u32) -> Div {
    div().text_color(rgb(color)).child(text.into())
}

fn chip(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .px_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(color))
        .text_color(rgb(color))
        .text_xs()
        .child(text.into())
}

fn button(
    id: impl Into<gpui::ElementId>,
    text: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .bg(rgb(if on { ACCENT } else { PANEL }))
        .text_color(rgb(if on { BG } else { FG }))
        .border_1()
        .border_color(rgb(LINE))
        .child(text.into())
}

fn field(id: &'static str, text: &str, active: bool, placeholder: &str) -> Stateful<Div> {
    let shown = if text.is_empty() && !active {
        placeholder.to_string()
    } else if active {
        format!("{text}▏")
    } else {
        text.to_string()
    };
    div()
        .id(id)
        .px_2()
        .py_1()
        .min_w(px(220.))
        .rounded_md()
        .cursor_text()
        .bg(rgb(BG))
        .border_1()
        .border_color(rgb(if active { ACCENT } else { LINE }))
        .text_color(rgb(if text.is_empty() && !active {
            MUTED
        } else {
            FG
        }))
        .child(shown)
}

fn section(title: &str) -> Div {
    div()
        .mt_3()
        .mb_1()
        .text_xs()
        .text_color(rgb(MUTED))
        .child(title.to_uppercase())
}

fn kv(k: &str, v: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .gap_2()
        .child(
            div()
                .w(px(110.))
                .flex_none()
                .text_color(rgb(MUTED))
                .child(k.to_string()),
        )
        .child(div().flex_1().min_w_0().text_color(rgb(FG)).child(v.into()))
}

fn source_view(base: &Path, loc: &str) -> Div {
    let Some(sl) = SourceLoc::parse(loc) else {
        return div();
    };
    match SourceWindow::open(base, &sl, 4) {
        Err(e) => label(e, MUTED).text_xs(),
        Ok(w) => div()
            .mt_1()
            .p_2()
            .rounded_md()
            .bg(rgb(BG))
            .border_1()
            .border_color(rgb(LINE))
            .text_xs()
            .child(label(format!("{}:{}", sl.file, sl.line), MUTED))
            .children(w.rows().map(|(n, text, focus)| {
                div()
                    .flex()
                    .gap_2()
                    .when(focus, |d| d.bg(rgb(0x3a3220)))
                    .child(
                        div()
                            .w(px(36.))
                            .text_color(rgb(MUTED))
                            .child(format!("{n:>4}")),
                    )
                    .child(
                        div()
                            .text_color(rgb(if focus { WARN } else { FG }))
                            .child(text.replace('\t', "    ")),
                    )
            })),
    }
}

// ---------------------------------------------------------------- views

impl Gui {
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (e, w, i, wv) = self.report.counts();
        let unsafe_x = self
            .report
            .crossings
            .iter()
            .filter(|x| x.is_violation())
            .count();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_4()
            .py_2()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(label(self.title.clone(), MUTED).text_sm())
            .child(div().flex_1())
            .child(chip(
                format!("{} crossings", self.report.crossings.len()),
                FG,
            ))
            .child(chip(
                format!("{unsafe_x} unsafe"),
                if unsafe_x > 0 { ERR } else { OK },
            ))
            .child(chip(format!("{e} errors"), ERR))
            .child(chip(format!("{w} warnings"), WARN))
            .child(chip(format!("{i} info"), INFO))
            .child(chip(format!("{wv} waived"), MUTED))
            .child(div().w(px(8.)))
            .children(Tab::ALL.iter().map(|&t| {
                button(SharedString::from(t.title()), t.title(), self.tab == t).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.tab = t;
                        if t == Tab::Schematic {
                            this.build_schematic();
                        }
                        cx.notify();
                    }),
                )
            }))
    }

    fn crossings(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let verdicts: [(&str, Vec<String>); 3] = [
            ("All", vec![]),
            ("Violations", vec!["VIOLATION".into()]),
            ("Safe", vec!["SAFE_STRUCT".into(), "SAFE_COMB".into()]),
        ];
        let toolbar = div()
            .flex()
            .gap_2()
            .items_center()
            .p_2()
            .child(
                field(
                    "xfilter",
                    &self.filter.text,
                    self.edit == Edit::Filter,
                    "filter (click, type)",
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.edit = Edit::Filter;
                    this.focus.focus(window);
                    cx.notify();
                })),
            )
            .children(verdicts.into_iter().map(|(name, v)| {
                let on = self.filter.verdicts == v;
                button(SharedString::from(format!("v-{name}")), name, on).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.filter.verdicts = v.clone();
                        this.refresh();
                        cx.notify();
                    },
                ))
            }))
            .child(label(format!("{} shown", self.rows.len()), MUTED).text_sm());
        let widths = [200., 200., 100., 120., 110., 90., 60.];
        let head = div()
            .flex()
            .px_2()
            .py_1()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(LINE))
            .text_sm()
            .children(Column::ALL.iter().zip(widths).map(|(&c, w)| {
                let mark = if self.sort == c {
                    if self.desc { " ▼" } else { " ▲" }
                } else {
                    ""
                };
                div()
                    .id(SharedString::from(format!("col-{}", c.title())))
                    .w(px(w))
                    .cursor_pointer()
                    .text_color(rgb(if self.sort == c { ACCENT } else { MUTED }))
                    .child(format!("{}{mark}", c.title()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if this.sort == c {
                            this.desc = !this.desc;
                        } else {
                            this.sort = c;
                            this.desc = false;
                        }
                        this.refresh();
                        cx.notify();
                    }))
            }));
        let n = self.rows.len();
        let list = uniform_list(
            "crossings",
            n,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|i| {
                        let k = this.rows[i];
                        let x = &this.report.crossings[k];
                        let sel = this.sel == Some(k);
                        div()
                            .id(i)
                            .flex()
                            .px_2()
                            .text_sm()
                            .cursor_pointer()
                            .when(sel, |d| d.bg(rgb(0x2d3a4d)))
                            .hover(|s| s.bg(rgb(0x2a2f38)))
                            .children(Column::ALL.iter().zip(widths).map(|(&c, w)| {
                                let t = c.text(x);
                                let col = if c == Column::Verdict {
                                    verdict_color(&x.verdict)
                                } else {
                                    FG
                                };
                                div()
                                    .w(px(w))
                                    .overflow_hidden()
                                    .text_color(rgb(col))
                                    .child(t)
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.select_crossing(k);
                                cx.notify();
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_1();
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(toolbar)
                    .child(head)
                    .child(list),
            )
            .child(self.crossing_detail(cx))
    }

    fn crossing_detail(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = div()
            .id("xdetail")
            .w(px(470.))
            .flex_none()
            .p_3()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .overflow_y_scroll()
            .text_sm();
        let Some(k) = self.sel else {
            return panel.child(label("Select a crossing.", MUTED));
        };
        let x = self.report.crossings[k].clone();
        let mut p = panel
            .child(div().text_color(rgb(FG)).text_base().child(x.dest.clone()))
            .child(kv("source", x.source.clone()))
            .child(kv(
                "clocks",
                format!("{} → {}", x.source_clock, x.dest_clock),
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().w(px(110.)).text_color(rgb(MUTED)).child("verdict"))
                    .child(chip(x.verdict.clone(), verdict_color(&x.verdict)))
                    .child(label(x.rule.clone(), FG)),
            )
            .child(kv(
                "scheme",
                format!(
                    "{} ({} stages)",
                    x.scheme.clone().unwrap_or("none".into()),
                    x.stages
                ),
            ));
        if let Some(t) = self.report.template_of(&x) {
            p = p
                .child(section("Template certificate"))
                .child(kv("template", format!("{}  [{}]", t.id, t.status)))
                .child(kv("source", t.source.clone()))
                .child(kv("property", t.property.clone()))
                .child(kv(
                    "proof",
                    format!(
                        "{} k={}, {} obligations, DRAT checked",
                        t.engine, t.depth, t.obligations
                    ),
                ))
                .child(kv("hash", t.hash.clone()));
        }
        let fs = self.report.findings_of_crossing(k);
        p = p.child(section(&format!("Findings ({})", fs.len())));
        for &f in &fs {
            let f = &self.report.findings[f];
            p = p.child(
                div()
                    .flex()
                    .gap_2()
                    .child(chip(f.rule.clone(), severity_color(&f.severity)))
                    .child(label(f.message.clone(), FG).flex_1()),
            );
        }
        if let Some(loc) = self.report.location_of_crossing(k) {
            p = p.child(section("Source")).child(source_view(
                &self.report.base,
                &format!("{}:{}:{}", loc.file, loc.line, loc.col),
            ));
        }
        p = p.child(div().mt_3().flex().gap_2().child(
            button("to-schematic", "Schematic of destination", false).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.tab = Tab::Schematic;
                    this.build_schematic();
                    cx.notify();
                },
            )),
        ));
        p.child(self.waiver_editor(cx))
    }

    fn waiver_editor(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(w) = self.waiver.clone() else {
            return div();
        };
        let line = w.to_line();
        let valid = w.validate();
        let matched = w.preview(&self.report).len();
        let can_write = self.waiver_file.is_some() && valid.is_ok();
        div()
            .child(section("Waiver editor"))
            .child(kv("rule", w.rule.clone()))
            .child(kv("from", w.from.clone().unwrap_or_default()))
            .child(kv("to", w.to.clone().unwrap_or_default()))
            .child(kv("objects", w.objects.clone().unwrap_or_default()))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(px(110.)).text_color(rgb(MUTED)).child("reason"))
                    .child(
                        field(
                            "reason",
                            &w.reason,
                            self.edit == Edit::Reason,
                            "why is this safe? (click, type)",
                        )
                        .flex_1()
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                this.edit = Edit::Reason;
                                this.focus.focus(window);
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .mt_1()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(BG))
                    .text_xs()
                    .text_color(rgb(FG))
                    .child(line),
            )
            .child(match &valid {
                Ok(()) => label(
                    format!("valid; would waive {matched} finding(s) of this report"),
                    OK,
                )
                .text_xs(),
                Err(e) => label(e.clone(), WARN).text_xs(),
            })
            .child(
                div()
                    .mt_1()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        button("append-waiver", "Append to waiver file", can_write).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                let (Some(w), Some(f)) = (&this.waiver, &this.waiver_file) else {
                                    this.waiver_msg =
                                        "start with --waivers <file> to write waivers".into();
                                    cx.notify();
                                    return;
                                };
                                this.waiver_msg = match w.validate().and_then(|_| w.append_to(f)) {
                                    Ok(()) => format!(
                                        "appended to {}; re-run the analysis to apply it",
                                        f.display()
                                    ),
                                    Err(e) => e,
                                };
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        label(
                            if self.waiver_msg.is_empty() {
                                self.waiver_file
                                    .as_ref()
                                    .map(|f| f.display().to_string())
                                    .unwrap_or("no --waivers file".into())
                            } else {
                                self.waiver_msg.clone()
                            },
                            MUTED,
                        )
                        .text_xs(),
                    ),
            )
    }

    fn findings(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let sev: [(&str, Vec<String>); 4] = [
            ("All", vec![]),
            ("Errors", vec!["error".into()]),
            ("Warnings", vec!["warning".into()]),
            ("Info", vec!["info".into()]),
        ];
        let toolbar = div()
            .flex()
            .gap_2()
            .p_2()
            .items_center()
            .children(sev.into_iter().map(|(name, v)| {
                let on = self.ffilter.severities == v;
                button(SharedString::from(format!("s-{name}")), name, on).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.ffilter.severities = v.clone();
                        this.refresh();
                        cx.notify();
                    },
                ))
            }))
            .child(label(format!("{} shown", self.frows.len()), MUTED).text_sm());
        let n = self.frows.len();
        let list = uniform_list(
            "findings",
            n,
            cx.processor(move |this, range: std::ops::Range<usize>, _w, cx| {
                range
                    .map(|i| {
                        let k = this.frows[i];
                        let f = &this.report.findings[k];
                        div()
                            .id(i)
                            .flex()
                            .gap_2()
                            .px_2()
                            .text_sm()
                            .cursor_pointer()
                            .when(this.fsel == Some(k), |d| d.bg(rgb(0x2d3a4d)))
                            .hover(|s| s.bg(rgb(0x2a2f38)))
                            .child(
                                div()
                                    .w(px(80.))
                                    .child(chip(f.rule.clone(), severity_color(&f.severity))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .text_color(rgb(if f.waiver.is_some() { MUTED } else { FG }))
                                    .child(f.message.clone()),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.select_finding(k);
                                cx.notify();
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_1();
        let mut detail = div()
            .id("fdetail")
            .w(px(470.))
            .flex_none()
            .p_3()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .overflow_y_scroll()
            .text_sm();
        match self.fsel {
            None => detail = detail.child(label("Select a finding.", MUTED)),
            Some(k) => {
                let f = self.report.findings[k].clone();
                detail = detail
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(chip(f.rule.clone(), severity_color(&f.severity)))
                            .child(label(f.severity.clone(), MUTED)),
                    )
                    .child(label(f.message.clone(), FG).mt_2())
                    .child(kv("objects", f.objects.join(", ")));
                if let Some(wv) = &f.waiver {
                    detail = detail.child(kv("waived", format!("{} ({})", wv.reason, wv.source)));
                }
                if f.witness.is_some() {
                    detail = detail.child(
                        button("to-wave", "Show counterexample waveform", false)
                            .mt_2()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.tab = Tab::Waveform;
                                cx.notify();
                            })),
                    );
                }
                for l in &f.locations {
                    detail = detail.child(source_view(&self.report.base, l));
                }
                detail = detail.child(self.waiver_editor(cx));
            }
        }
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(toolbar)
                    .child(list),
            )
            .child(detail)
    }

    fn templates(&self) -> impl IntoElement {
        let mut d = div()
            .id("templates")
            .flex_1()
            .p_4()
            .overflow_y_scroll()
            .text_sm()
            .child(label(
                "Each synchronizer template is proven once (k-induction, every obligation re-checked with DRAT); safe crossings inherit the certificate by hash.",
                MUTED,
            ));
        if self.report.templates.is_empty() {
            d = d.child(label("No template is used by this report.", MUTED).mt_3());
        }
        for t in &self.report.templates {
            let used = self
                .report
                .crossings
                .iter()
                .filter(|x| x.template.as_deref() == Some(t.id.as_str()))
                .count();
            d = d.child(
                div()
                    .mt_3()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(LINE))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(div().text_base().text_color(rgb(FG)).child(t.id.clone()))
                            .child(chip(
                                t.status.clone(),
                                if t.status == "proven" { OK } else { WARN },
                            ))
                            .child(label(format!("{used} crossing(s)"), MUTED)),
                    )
                    .child(kv("source", t.source.clone()))
                    .child(kv("property", t.property.clone()))
                    .child(kv(
                        "proof",
                        format!("{} k={}, {} obligations", t.engine, t.depth, t.obligations),
                    ))
                    .child(kv("hash", t.hash.clone())),
            );
        }
        d
    }

    fn clock_map(&self) -> impl IntoElement {
        let (w, h) = (900f32, 560f32);
        let m = self.clocks.clone();
        let pos = move |x: f32, y: f32| (40. + x * (w - 200.), 30. + y * (h - 80.));
        let mut area = div().relative().w(px(w)).h(px(h));
        let edges = m.edges.clone();
        let nodes = m.nodes.clone();
        area = area.child(
            canvas(
                |_, _, _| {},
                move |b: Bounds<gpui::Pixels>, _, window, _| {
                    for e in &edges {
                        let (a, c) = (&nodes[e.from], &nodes[e.to]);
                        let (x0, y0) = pos(a.x, a.y);
                        let (x1, y1) = pos(c.x, c.y);
                        let mut pb =
                            PathBuilder::stroke(px(1. + (e.crossings as f32).log2().max(0.)));
                        pb.move_to(b.origin + point(px(x0 + 70.), px(y0 + 14.)));
                        pb.line_to(b.origin + point(px(x1 + 70.), px(y1 + 14.)));
                        if let Ok(p) = pb.build() {
                            window.paint_path(p, hsla(if e.violations > 0 { ERR } else { OK }));
                        }
                    }
                },
            )
            .absolute()
            .size_full(),
        );
        for e in &m.edges {
            let (a, c) = (&m.nodes[e.from], &m.nodes[e.to]);
            let (x0, y0) = pos(a.x, a.y);
            let (x1, y1) = pos(c.x, c.y);
            area = area.child(
                div()
                    .absolute()
                    .left(px((x0 + x1) / 2. + 30.))
                    .top(px((y0 + y1) / 2. - 8.))
                    .text_xs()
                    .text_color(rgb(if e.violations > 0 { ERR } else { MUTED }))
                    .child(format!(
                        "{} ({} unsafe) {}",
                        e.crossings, e.violations, e.relation
                    )),
            );
        }
        for n in &m.nodes {
            let (x, y) = pos(n.x, n.y);
            area = area.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(140.))
                    .p_1()
                    .rounded_md()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(ACCENT))
                    .text_xs()
                    .child(label(n.name.clone(), FG))
                    .child(label(
                        format!(
                            "{}{} · {} seq",
                            n.period_ps
                                .map(|p| format!("{:.3} ns · ", p as f64 / 1000.))
                                .unwrap_or_default(),
                            n.ratio,
                            n.sequential_count
                        ),
                        MUTED,
                    )),
            );
        }
        div()
            .id("clockmap")
            .flex_1()
            .p_4()
            .overflow_scroll()
            .child(
                label(
                    "Clocks (boxes) and crossings between them (lines: red when any is unsafe).",
                    MUTED,
                )
                .text_sm(),
            )
            .child(area)
    }

    fn waveform(&self) -> impl IntoElement {
        let wit = self
            .fsel
            .and_then(|k| self.report.findings[k].witness.clone().map(|w| (k, w)))
            .or_else(|| {
                self.report
                    .findings
                    .iter()
                    .enumerate()
                    .find_map(|(k, f)| f.witness.clone().map(|w| (k, w)))
            });
        let d = div().id("wave").flex_1().p_4().overflow_scroll().text_sm();
        let Some((k, w)) = wit else {
            return d.child(label(
                "No counterexample in this report (formal findings CDC-F02 carry one).",
                MUTED,
            ));
        };
        let step = 46f32;
        let row_h = 26f32;
        let name_w = 260f32;
        let frames = w.frames.max(1);
        let fail = w.failing_step();
        let mut rows = div().relative().w(px(name_w + step * frames as f32 + 20.));
        // frame ruler
        rows = rows.child(
            div()
                .flex()
                .h(px(row_h))
                .child(div().w(px(name_w)).text_color(rgb(MUTED)).child("frame"))
                .children((0..frames).map(|t| {
                    div()
                        .w(px(step))
                        .text_color(rgb(if Some(t) == fail { ERR } else { MUTED }))
                        .child(format!("{t}"))
                })),
        );
        for (si, (name, _)) in w.signals.iter().enumerate() {
            let segs = w.segments(si);
            rows = rows.child(
                div()
                    .flex()
                    .h(px(row_h))
                    .items_center()
                    .child(
                        div()
                            .w(px(name_w))
                            .overflow_hidden()
                            .text_color(rgb(FG))
                            .child(name.clone()),
                    )
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |b: Bounds<gpui::Pixels>, _, window, _| {
                                let y = |v: bool| if v { 4. } else { row_h - 6. };
                                let mut pb = PathBuilder::stroke(px(1.5));
                                let mut first = true;
                                for s in &segs {
                                    let x0 = s.start as f32 * step;
                                    let x1 = (s.start + s.len) as f32 * step;
                                    let p0 = b.origin + point(px(x0), px(y(s.value)));
                                    if first {
                                        pb.move_to(p0);
                                        first = false;
                                    } else {
                                        pb.line_to(p0);
                                    }
                                    pb.line_to(b.origin + point(px(x1), px(y(s.value))));
                                }
                                if let Ok(p) = pb.build() {
                                    window.paint_path(p, hsla(OK));
                                }
                            },
                        )
                        .w(px(step * frames as f32))
                        .h(px(row_h)),
                    ),
            );
        }
        if let Some(t) = fail {
            rows = rows.child(
                div()
                    .absolute()
                    .top(px(0.))
                    .bottom(px(0.))
                    .left(px(name_w + t as f32 * step))
                    .w(px(step * 2.))
                    .bg(gpui::Rgba {
                        r: 0.94,
                        g: 0.33,
                        b: 0.31,
                        a: 0.12,
                    }),
            );
        }
        d.child(label(self.report.findings[k].message.clone(), FG).mb_2())
            .child(label("Counterexample from the formal check: the shaded step is where the property fails.", MUTED).text_xs().mb_2())
            .child(rows)
    }

    fn schematic(&self) -> impl IntoElement {
        let d = div().id("schem").flex_1().p_4().overflow_scroll().text_sm();
        let Some((dest, r)) = &self.schematic else {
            return d.child(label("Select a crossing, then open its schematic.", MUTED));
        };
        let s = match r {
            Err(e) => return d.child(label(format!("cone of {dest}: {e}"), WARN)),
            Ok(s) => s.clone(),
        };
        let col_w = 230f32;
        let rows = s.nodes.iter().map(|n| n.row + 1).max().unwrap_or(1);
        let per_col = |l: usize| s.nodes.iter().filter(|n| n.level == l).count().max(1);
        let w = col_w * s.columns.max(1) as f32 + 40.;
        let h = (rows as f32 * 64.).max(200.);
        let box_w = 170f32;
        let box_h = 44f32;
        let place = |n: &q3acdc_view::SchNode| {
            let x = n.x * (w - 40.) - box_w / 2. + 20.;
            let y = (n.row as f32 + 0.5) / per_col(n.level) as f32 * h - box_h / 2.;
            (x, y)
        };
        let pos: Vec<(f32, f32)> = s.nodes.iter().map(place).collect();
        let edges = s.edges.clone();
        let pos2 = pos.clone();
        let mut area = div().relative().w(px(w)).h(px(h)).child(
            canvas(
                |_, _, _| {},
                move |b: Bounds<gpui::Pixels>, _, window, _| {
                    for e in &edges {
                        let (fx, fy) = pos2[e.from];
                        let (tx, ty) = pos2[e.to];
                        let mut pb = PathBuilder::stroke(px(1.2));
                        let p0 = (fx + box_w, fy + box_h / 2.);
                        let p1 = (tx, ty + box_h / 2.);
                        let mid = (p0.0 + p1.0) / 2.;
                        if e.feedback {
                            pb.move_to(b.origin + point(px(p0.0), px(p0.1)));
                            pb.line_to(b.origin + point(px(p0.0 + 12.), px(p0.1)));
                            pb.line_to(b.origin + point(px(p0.0 + 12.), px(fy - 10.)));
                            pb.line_to(b.origin + point(px(p1.0 - 12.), px(fy - 10.)));
                            pb.line_to(b.origin + point(px(p1.0 - 12.), px(p1.1)));
                            pb.line_to(b.origin + point(px(p1.0), px(p1.1)));
                        } else {
                            pb.move_to(b.origin + point(px(p0.0), px(p0.1)));
                            pb.line_to(b.origin + point(px(mid), px(p0.1)));
                            pb.line_to(b.origin + point(px(mid), px(p1.1)));
                            pb.line_to(b.origin + point(px(p1.0), px(p1.1)));
                        }
                        if let Ok(p) = pb.build() {
                            window.paint_path(p, hsla(if e.feedback { WARN } else { MUTED }));
                        }
                    }
                },
            )
            .absolute()
            .size_full(),
        );
        for (n, &(x, y)) in s.nodes.iter().zip(&pos) {
            let border = if n.role == "dest" {
                ACCENT
            } else if n.crossing {
                ERR
            } else {
                LINE
            };
            area = area.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(box_w))
                    .h(px(box_h))
                    .px_1()
                    .rounded_md()
                    .bg(rgb(PANEL))
                    .border_2()
                    .border_color(rgb(border))
                    .text_xs()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                div()
                                    .size(px(8.))
                                    .mt_1()
                                    .rounded_full()
                                    .bg(rgb(taint_color(&n.taint))),
                            )
                            .child(label(n.name.clone(), FG)),
                    )
                    .child(label(
                        format!(
                            "{} · {}{}",
                            n.cell_type,
                            if n.domain.is_empty() {
                                n.role.clone()
                            } else {
                                n.domain.clone()
                            },
                            if n.clocks.is_empty() {
                                String::new()
                            } else {
                                format!(" [{}]", n.clocks.join(","))
                            }
                        ),
                        MUTED,
                    )),
            );
        }
        d.child(
            label(
                format!(
                    "Fanin cone of {}{} — red border: source in another domain; dot: metastability taint (red meta, orange settled, green clean); orange wire: feedback",
                    s.dest,
                    if s.truncated { " (truncated)" } else { "" }
                ),
                MUTED,
            )
            .mb_2(),
        )
        .child(area)
    }
}

// ---------------------------------------------------------------- help

/// The text of a Help page: (heading, lines) blocks.
fn help_text(page: Help) -> Vec<(&'static str, Vec<String>)> {
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match page {
        Help::Guide => vec![
            (
                "Open a design",
                v(&[
                    "Start the GUI on a manifest (.q3acdc) to analyse the design in-process,",
                    "or on a saved report (.json) to browse it without re-running.",
                    "Cones (Schematic tab) need a manifest; a saved report has no netlist.",
                ]),
            ),
            (
                "Tabs",
                v(&[
                    "Crossings: every clock domain crossing with its verdict, scheme and stages.",
                    "    Click a column title to sort; click again to reverse.",
                    "    Type in the filter box; pick All, Violations or Safe.",
                    "Findings: rule findings by severity, with source and waiver state.",
                    "Clock map: the clock domains and the crossings between them.",
                    "Templates: synchronizer templates and their certified proofs.",
                    "Waveform: the counterexample of a failed formal check (CDC-F02).",
                    "Schematic: the fan-in cone of the selected crossing's destination.",
                ]),
            ),
            (
                "Waivers",
                v(&[
                    "Select a crossing or a finding; the waiver editor fills in rule, from and to.",
                    "Type the reason. The editor checks the waiver and counts what it covers.",
                    "Append to waiver file needs --waivers <file>; re-run to apply it.",
                ]),
            ),
        ],
        Help::Keys => vec![(
            "Keys",
            v(&[
                "F1               open this guide",
                "Escape           close the Help menu or dialog; stop editing a field",
                "Click a field    start typing in the filter or the waiver reason",
                "Enter            stop editing the field",
                "Backspace        delete the last character",
                "Ctrl+V           paste into the field (new lines become spaces)",
            ]),
        )],
        Help::Colours => vec![
            (
                "Crossing verdicts",
                v(&[
                    "VIOLATION        red: unsafe crossing, fix the RTL or waive it",
                    "ASSUMED          amber: safe only under a constraint or waiver",
                    "SAFE_STRUCT      green: recognised synchronizer structure",
                    "SAFE_COMB        green: safe combinational path",
                ]),
            ),
            (
                "Finding severities",
                v(&[
                    "error            red",
                    "warning          amber",
                    "info             blue",
                    "waived findings are shown in grey",
                ]),
            ),
            (
                "Schematic taint",
                v(&[
                    "meta             red: may carry metastability",
                    "settled          amber: settled through synchronizer stages",
                    "clean            green: no metastability reaches it",
                ]),
            ),
        ],
        Help::Cli => vec![
            (
                "GUI",
                v(&[
                    "q3acdc-gui <manifest.q3acdc | report.json>",
                    "    [--waivers <file>]   waiver file the editor appends to",
                    "    [--tab <name>]       tab to open first (crossings, findings, ...)",
                    "    [--select <dest>]    crossing to select on start",
                ]),
            ),
            (
                "Checker",
                v(&[
                    "q3acdc check <manifest> [--json|--text|--html|--sarif <file>]",
                    "    run the CDC/RDC analysis and write the reports",
                    "q3acdc rules                     list the rules",
                    "q3acdc-check <formula.cnf> <proof.drat>",
                    "    verify a DRAT proof certificate on its own",
                    "Run q3acdc with no arguments to list every command.",
                ]),
            ),
        ],
        Help::About => vec![(
            "Q3ACDC",
            vec![
                format!("Version {}", env!("CARGO_PKG_VERSION")),
                "Clock domain crossing (CDC) and reset domain crossing (RDC) checker.".into(),
                "Written in Rust; the analysis core uses the standard library only.".into(),
                "GUI drawn with GPUI. Runs on Windows and Linux.".into(),
                "Formal proofs carry DRAT certificates checked by q3acdc-check.".into(),
                "© VLSIT. All rights reserved.".into(),
            ],
        )],
    }
}

impl Gui {
    /// The window's own menu bar: logo and the Help menu.
    fn menu_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.help_menu;
        let mut help = div().relative().child(
            div()
                .id("menu-help")
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .text_sm()
                .when(open, |d| d.bg(rgb(LINE)))
                .hover(|s| s.bg(rgb(LINE)))
                .child("Help")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.help_menu = true;
                    cx.notify();
                })),
        );
        if open {
            help = help.child(deferred(
                div()
                    .id("menu-help-items")
                    .absolute()
                    .top(px(30.))
                    .left_0()
                    .w(px(240.))
                    .py_1()
                    .rounded_md()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(LINE))
                    .shadow_lg()
                    .text_sm()
                    .occlude()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.help_menu = false;
                        cx.notify();
                    }))
                    .children(Help::ALL.iter().map(|&h| {
                        div()
                            .id(SharedString::from(format!("help-{}", h.title())))
                            .flex()
                            .justify_between()
                            .px_3()
                            .py_1()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(0x2d3a4d)))
                            .when(h == Help::About, |d| {
                                d.mt_1().border_t_1().border_color(rgb(LINE))
                            })
                            .child(h.title())
                            .child(label(h.shortcut(), MUTED))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.help_menu = false;
                                this.help = Some(h);
                                this.edit = Edit::None;
                                cx.notify();
                            }))
                    })),
            ));
        }
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_1()
            .bg(rgb(BG))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .px_2()
                    .py(px(2.))
                    .rounded_md()
                    .bg(rgb(0xffffff))
                    .child(logo(26.)),
            )
            .child(help)
    }

    /// The dialog showing a Help page, over the whole window.
    fn help_dialog(&self, page: Help, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("help-body")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(520.))
            .overflow_y_scroll()
            .text_sm();
        if page == Help::About {
            body = body.child(
                div()
                    .flex()
                    .justify_center()
                    .p_3()
                    .mb_2()
                    .rounded_md()
                    .bg(rgb(0xffffff))
                    .child(logo(96.)),
            );
        }
        for (head, lines) in help_text(page) {
            body = body.child(section(head)).children(
                lines
                    .into_iter()
                    .map(|l| div().font_family("Consolas").text_color(rgb(FG)).child(l)),
            );
        }
        let tabs = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .children(Help::ALL.iter().map(|&h| {
                button(
                    SharedString::from(format!("hp-{}", h.title())),
                    h.title(),
                    h == page,
                )
                .text_xs()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.help = Some(h);
                    cx.notify();
                }))
            }));
        deferred(
            div()
                .id("help-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x0000_00a0))
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.help = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("help-dialog")
                        .w(px(720.))
                        .p_4()
                        .rounded_lg()
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(LINE))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_2()
                        // clicks inside the dialog do not close it
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(div().flex_1().text_lg().child(page.title()))
                                .child(button("help-close", "Close", false).on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.help = None;
                                        cx.notify();
                                    },
                                ))),
                        )
                        .child(tabs)
                        .child(body)
                        .child(label("Esc closes · F1 opens the quick guide", MUTED).text_xs()),
                ),
        )
        .with_priority(1)
    }
}

impl Render for Gui {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.tab {
            Tab::Crossings => self.crossings(cx).into_any_element(),
            Tab::Findings => self.findings(cx).into_any_element(),
            Tab::Clocks => self.clock_map().into_any_element(),
            Tab::Templates => self.templates().into_any_element(),
            Tab::Waveform => self.waveform().into_any_element(),
            Tab::Schematic => self.schematic().into_any_element(),
        };
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.key(ev, cx)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(FG))
            .child(self.menu_bar(cx))
            .child(self.header(cx))
            .child(div().flex().flex_1().min_h_0().child(body))
            .when_some(self.help, |d, page| d.child(self.help_dialog(page, cx)))
    }
}

/// Load a report or analyse a manifest.
fn open(path: &Path) -> Result<(Report, Option<q3acdc_app::Outcome>), String> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        return Ok((Report::load(path, None)?, None));
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let o = q3acdc_app::run(path, threads, true);
    let base = path.parent().unwrap_or(Path::new("."));
    let r = Report::parse(&o.json().to_pretty(), base)?;
    Ok((r, Some(o)))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut path = None;
    let mut waivers = None;
    let mut tab = None;
    let mut select = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--waivers" => waivers = it.next().map(PathBuf::from),
            "--tab" => tab = it.next().cloned(),
            "--select" => select = it.next().cloned(),
            "-h" | "--help" => {
                println!(
                    "usage: q3acdc-gui <manifest.q3acdc | report.json> [--waivers <file>] [--tab <name>] [--select <dest>]"
                );
                return;
            }
            s => path = Some(PathBuf::from(s)),
        }
    }
    let Some(path) = path else {
        eprintln!("usage: q3acdc-gui <manifest.q3acdc | report.json> [--waivers <file>]");
        std::process::exit(2);
    };
    let (report, outcome) = match open(&path) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("q3acdc-gui: {e}");
            std::process::exit(2);
        }
    };
    let title = path.display().to_string();
    let window_title = format!("Q3ACDC — {title}");
    let _ = Rgba::default();
    Application::new().run(move |cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1340.), px(820.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(window_title.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    let mut g = Gui::new(title, report, outcome, waivers, cx);
                    if let Some(d) = &select {
                        if let Some(k) = g.report.crossings.iter().position(|x| &x.dest == d) {
                            g.select_crossing(k);
                        }
                        if let Some(k) = g
                            .report
                            .findings
                            .iter()
                            .position(|f| f.objects.iter().any(|o| o == d))
                        {
                            g.fsel = Some(k);
                        }
                    }
                    if let Some(t) = &tab
                        && let Some(&t) = Tab::ALL
                            .iter()
                            .find(|x| x.title().to_lowercase().starts_with(&t.to_lowercase()))
                    {
                        g.tab = t;
                        if t == Tab::Schematic {
                            g.build_schematic();
                        }
                    }
                    g.focus.focus(window);
                    g
                })
            },
        )
        .expect("open window");
        cx.activate(true);
    });
}
