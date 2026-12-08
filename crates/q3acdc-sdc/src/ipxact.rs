//! IP-XACT (IEEE Std 1685-2022) form of an Accellera CDC 1.0 abstraction,
//! clause 7 vendor extensions. **Draft.**
//!
//! The element structure follows the schema diagrams of clause 7 (figures
//! 31 to 37): `accellera-cdc:wire/wireCDCDef` on each port and
//! `accellera-cdc:component/componentCDCDef` on the component. The standard
//! gives neither the XML namespace URI of the `accellera-cdc` prefix nor an
//! XSD, so the namespace written here is the placeholder [`DRAFT_NS`]; replace
//! it when Accellera publishes the schema. The Tcl form (clause 6) stays the
//! complete description: attributes that the clause 7 schema has no element
//! for are kept in an XML comment on the port, never dropped silently.

use std::collections::BTreeMap;

use crate::accellera::{AccModule, AccPort};

/// IEEE Std 1685-2022 namespace.
pub const IPXACT_NS: &str = "http://www.accellera.org/XMLSchema/IPXACT/1685-2022";
/// Placeholder for the `accellera-cdc` namespace, which the standard does not
/// publish.
pub const DRAFT_NS: &str = "urn:q3acdc:draft:accellera-cdc:1.0";

/// `(left, right)` bounds of a port selection, as written.
type Range = Option<(String, String)>;

/// What a referenced name is, for the `*PortReference` element around it.
#[derive(Clone, Copy)]
enum Ref {
    Clock,
    Reset,
    Input,
    Output,
}

impl Ref {
    fn tag(self) -> &'static str {
        match self {
            Ref::Clock => "clockPortReference",
            Ref::Reset => "resetPortReference",
            Ref::Input => "inputPortReference",
            Ref::Output => "outputPortReference",
        }
    }
}

/// How a Tcl attribute is written inside one port type element.
#[derive(Clone, Copy)]
enum Val {
    /// One text element per value.
    Text,
    /// A wrapper holding one `*PortReference` per value.
    Refs(Ref),
}

/// (Tcl attribute, element, value form) allowed in each port type
/// (figures 33 to 36), in schema order.
const DATA: &[(&str, &str, Val)] = &[
    ("logic", "logic", Val::Text),
    (
        "cdc_data_from_clock",
        "dataFromClock",
        Val::Refs(Ref::Clock),
    ),
    (
        "associated_from_clocks",
        "associatedFromClocks",
        Val::Refs(Ref::Clock),
    ),
    (
        "associated_from_reset",
        "associatedFromResets",
        Val::Refs(Ref::Reset),
    ),
    (
        "associated_to_reset",
        "associatedToResets",
        Val::Refs(Ref::Reset),
    ),
    (
        "associated_to_clocks",
        "associatedToClocks",
        Val::Refs(Ref::Clock),
    ),
    (
        "associated_inputs",
        "associatedInputs",
        Val::Refs(Ref::Input),
    ),
    (
        "associated_outputs",
        "associatedOutputs",
        Val::Refs(Ref::Output),
    ),
    ("cdc_control", "control", Val::Refs(Ref::Input)),
    ("ignore", "ignore", Val::Text),
    ("cdc_static", "static", Val::Refs(Ref::Clock)),
    ("constant", "constant", Val::Text),
];
const CLOCK: &[(&str, &str, Val)] = &[("logic", "logic", Val::Text)];
const RESET: &[(&str, &str, Val)] = &[
    ("logic", "logic", Val::Text),
    (
        "associated_from_clocks",
        "associatedFromClocks",
        Val::Refs(Ref::Clock),
    ),
    (
        "associated_to_clocks",
        "associatedToClocks",
        Val::Refs(Ref::Clock),
    ),
    ("polarity", "polarity", Val::Text),
];
const CDC_CONTROL: &[(&str, &str, Val)] = &[
    ("logic", "logic", Val::Text),
    (
        "cdc_data_from_clock",
        "dataFromClock",
        Val::Refs(Ref::Clock),
    ),
    (
        "associated_from_clocks",
        "associatedFromClocks",
        Val::Refs(Ref::Clock),
    ),
    (
        "associated_to_clocks",
        "associatedToClocks",
        Val::Refs(Ref::Clock),
    ),
    (
        "associated_from_reset",
        "associatedFromResets",
        Val::Refs(Ref::Reset),
    ),
    (
        "associated_to_reset",
        "associatedToResets",
        Val::Refs(Ref::Reset),
    ),
    (
        "associated_inputs",
        "associatedInputs",
        Val::Refs(Ref::Input),
    ),
    (
        "associated_outputs",
        "associatedOutputs",
        Val::Refs(Ref::Output),
    ),
];
const RDC_CONTROL: &[(&str, &str, Val)] = &[
    (
        "rdc_data_from_reset",
        "dataFromResets",
        Val::Refs(Ref::Reset),
    ),
    ("rdc_data_to_reset", "dataToResets", Val::Refs(Ref::Reset)),
    ("rdc_data_to_clock", "dataToClocks", Val::Refs(Ref::Clock)),
];

/// Attributes carried by the standard IP-XACT part of the port.
const NATIVE: &[&str] = &["direction", "type"];

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            _ => o.push(c),
        }
    }
    o
}

/// Text safe inside an XML comment (no `--`).
fn comment(s: &str) -> String {
    s.replace("--", "- -")
}

/// Port type element and its allowed attributes.
fn port_type(p: &AccPort) -> (&'static str, &'static [(&'static str, &'static str, Val)]) {
    match p.typ() {
        "clock" | "virtual_clock" => ("clock", CLOCK),
        "async_reset" | "virtual_reset" => ("asyncReset", RESET),
        "cdc_control" => ("cdcControl", CDC_CONTROL),
        "rdc_control" => ("rdcControl", RDC_CONTROL),
        _ => ("data", DATA),
    }
}

/// `(base, left, right)` of every bit selection the port name covers; the
/// bounds are written as given (numbers or parameter expressions).
fn port_parts(p: &AccPort) -> Vec<(String, Option<(String, String)>)> {
    let mut parts = vec![p.name.trim().to_string()];
    while parts.len() == 1 && parts[0].starts_with('{') && parts[0].ends_with('}') {
        let inner = parts[0][1..parts[0].len() - 1].to_string();
        parts = inner.split_whitespace().map(|s| s.to_string()).collect();
    }
    parts
        .into_iter()
        .map(|n| match (n.find('['), n.ends_with(']')) {
            (Some(i), true) => {
                let base = n[..i].trim().to_string();
                let r = &n[i + 1..n.len() - 1];
                let (l, rt) = r.split_once(':').unwrap_or((r, r));
                (base, Some((l.trim().to_string(), rt.trim().to_string())))
            }
            _ => (n, None),
        })
        .collect()
}

fn direction(p: &AccPort) -> &'static str {
    if p.is_virtual() {
        return "phantom";
    }
    match p.direction() {
        "output" => "out",
        "inout" => "inout",
        _ => "in",
    }
}

fn qualifier(p: &AccPort) -> Option<&'static str> {
    match p.typ() {
        "clock" | "virtual_clock" => Some("isClock"),
        "async_reset" | "virtual_reset" => Some("isReset"),
        "data" if !p.has("constant") => Some("isData"),
        _ => None,
    }
}

/// The `accellera-cdc:wire` element of one `set_port`, at indent `ind`.
fn wire_ext(p: &AccPort, ind: &str) -> String {
    let (tag, allowed) = port_type(p);
    let mut s = String::new();
    s.push_str(&format!("{ind}<accellera-cdc:wire>\n"));
    s.push_str(&format!("{ind}  <accellera-cdc:wireCDCDef>\n"));
    let mut body = String::new();
    for (attr, el, form) in allowed {
        let vals = p.list(attr);
        if !p.has(attr) {
            continue;
        }
        let i = format!("{ind}      ");
        match form {
            Val::Text => {
                for v in vals {
                    body.push_str(&format!(
                        "{i}<accellera-cdc:{el}>{}</accellera-cdc:{el}>\n",
                        esc(v)
                    ));
                }
            }
            Val::Refs(r) => {
                let names: Vec<&String> = vals.iter().filter(|v| !v.trim().is_empty()).collect();
                if names.is_empty() {
                    body.push_str(&format!("{i}<accellera-cdc:{el}/>\n"));
                    continue;
                }
                body.push_str(&format!("{i}<accellera-cdc:{el}>\n"));
                for v in names {
                    body.push_str(&format!(
                        "{i}  <accellera-cdc:{t}>{}</accellera-cdc:{t}>\n",
                        esc(v),
                        t = r.tag()
                    ));
                }
                body.push_str(&format!("{i}</accellera-cdc:{el}>\n"));
            }
        }
    }
    if body.is_empty() {
        s.push_str(&format!("{ind}    <accellera-cdc:{tag}/>\n"));
    } else {
        s.push_str(&format!(
            "{ind}    <accellera-cdc:{tag}>\n{body}{ind}    </accellera-cdc:{tag}>\n"
        ));
    }
    s.push_str(&format!("{ind}  </accellera-cdc:wireCDCDef>\n"));
    s.push_str(&format!("{ind}</accellera-cdc:wire>\n"));
    s
}

/// Attributes of `p` that the clause 7 element for its port type cannot
/// hold, as Tcl options.
pub fn unmapped(p: &AccPort) -> Vec<String> {
    let (_, allowed) = port_type(p);
    p.attrs
        .iter()
        .filter(|(k, _)| !NATIVE.contains(&k.as_str()) && !allowed.iter().any(|a| a.0 == *k))
        .map(|(k, v)| format!("-{k} {}", v.join(" ")))
        .collect()
}

/// The IP-XACT component of module `m`; `header` lines go in a leading
/// comment.
pub fn write(m: &AccModule, header: &[String]) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!--\n");
    for h in header {
        s.push_str(&format!("  {}\n", comment(h)));
    }
    s.push_str(&format!(
        "  DRAFT: Accellera CDC 1.0 clause 7 gives no XML namespace URI and no XSD\n  \
         for the accellera-cdc vendor extensions. The namespace below,\n  \
         {DRAFT_NS}, is a placeholder of q3acdc: replace it when\n  \
         Accellera publishes the schema. The Tcl form (clause 6) is the complete\n  \
         description; attributes the clause 7 schema cannot hold are listed in a\n  \
         comment on their port.\n-->\n"
    ));
    s.push_str(&format!(
        "<ipxact:component xmlns:ipxact=\"{IPXACT_NS}\"\n    xmlns:accellera-cdc=\"{DRAFT_NS}\">\n"
    ));
    s.push_str("  <ipxact:vendor>q3acdc.draft</ipxact:vendor>\n");
    s.push_str("  <ipxact:library>accellera-cdc</ipxact:library>\n");
    s.push_str(&format!("  <ipxact:name>{}</ipxact:name>\n", esc(&m.name)));
    s.push_str("  <ipxact:version>1.0</ipxact:version>\n");

    // One ipxact:port per port base name; every set_port naming it adds a
    // wireCDCDef.
    let mut order: Vec<String> = Vec::new();
    let mut by_base: BTreeMap<String, Vec<(&AccPort, Range)>> = BTreeMap::new();
    for p in &m.ports {
        for (base, range) in port_parts(p) {
            if !by_base.contains_key(&base) {
                order.push(base.clone());
            }
            by_base.entry(base).or_default().push((p, range));
        }
    }
    if !order.is_empty() {
        s.push_str("  <ipxact:model>\n    <ipxact:ports>\n");
        for base in &order {
            let entries = &by_base[base];
            let (first, _) = entries[0];
            s.push_str("      <ipxact:port>\n");
            s.push_str(&format!(
                "        <ipxact:name>{}</ipxact:name>\n",
                esc(base)
            ));
            s.push_str("        <ipxact:wire>\n");
            s.push_str(&format!(
                "          <ipxact:direction>{}</ipxact:direction>\n",
                direction(first)
            ));
            if let Some(q) = qualifier(first) {
                s.push_str(&format!(
                    "          <ipxact:qualifier>\n            <ipxact:{q}>true</ipxact:{q}>\n          </ipxact:qualifier>\n"
                ));
            }
            // the vector: the range of the whole-port entry, else the first range
            if let Some((l, r)) = entries
                .iter()
                .find_map(|(_, r)| r.clone())
                .filter(|_| entries.iter().all(|(_, r)| r.is_some()))
                .or_else(|| entries.iter().find_map(|(_, r)| r.clone()))
            {
                s.push_str(&format!(
                    "          <ipxact:vectors>\n            <ipxact:vector>\n              \
                     <ipxact:left>{}</ipxact:left>\n              <ipxact:right>{}</ipxact:right>\n            \
                     </ipxact:vector>\n          </ipxact:vectors>\n",
                    esc(&l),
                    esc(&r)
                ));
            }
            s.push_str("        </ipxact:wire>\n");
            s.push_str("        <ipxact:vendorExtensions>\n");
            for (p, range) in entries {
                if entries.len() > 1 {
                    let sel = match range {
                        Some((l, r)) => format!("{base}[{l}:{r}]"),
                        None => base.clone(),
                    };
                    s.push_str(&format!("          <!-- set_port {} -->\n", comment(&sel)));
                }
                let lost = unmapped(p);
                if !lost.is_empty() {
                    s.push_str(&format!(
                        "          <!-- not in the clause 7 schema: {} -->\n",
                        comment(&lost.join(" "))
                    ));
                }
                s.push_str(&wire_ext(p, "          "));
            }
            s.push_str("        </ipxact:vendorExtensions>\n");
            s.push_str("      </ipxact:port>\n");
        }
        s.push_str("    </ipxact:ports>\n  </ipxact:model>\n");
    }
    if !m.params.is_empty() {
        s.push_str("  <ipxact:parameters>\n");
        for p in &m.params {
            s.push_str(&format!(
                "    <ipxact:parameter parameterId=\"{id}\" resolve=\"user\">\n      \
                 <ipxact:name>{n}</ipxact:name>\n      <ipxact:value>{v}</ipxact:value>\n    \
                 </ipxact:parameter>\n",
                id = esc(&p.name),
                n = esc(&p.name),
                v = esc(&p.value)
            ));
        }
        s.push_str("  </ipxact:parameters>\n");
    }
    let mut ext = String::new();
    if !m.clock_groups.is_empty() {
        ext.push_str(
            "      <accellera-cdc:componentCDCDef>\n        <accellera-cdc:clockGroups>\n",
        );
        for (g, clocks) in &m.clock_groups {
            ext.push_str("          <accellera-cdc:clockGroup>\n");
            ext.push_str(&format!(
                "            <accellera-cdc:name>{}</accellera-cdc:name>\n",
                esc(g)
            ));
            for c in clocks {
                ext.push_str(&format!(
                    "            <accellera-cdc:clockPortReference>{}</accellera-cdc:clockPortReference>\n",
                    esc(c)
                ));
            }
            ext.push_str("          </accellera-cdc:clockGroup>\n");
        }
        ext.push_str(
            "        </accellera-cdc:clockGroups>\n      </accellera-cdc:componentCDCDef>\n",
        );
    }
    let mut lost = Vec::new();
    for (g, v) in &m.reset_groups {
        lost.push(format!(
            "set_reset_group -name {g} -resets {{{}}}",
            v.join(" ")
        ));
    }
    for (g, v) in &m.assert_sequences {
        lost.push(format!(
            "set_reset_assertion_sequence -name {g} -assert_sequence {{{}}}",
            v.join(" ")
        ));
    }
    if !ext.is_empty() || !lost.is_empty() {
        s.push_str("  <ipxact:vendorExtensions>\n");
        for l in &lost {
            s.push_str(&format!(
                "    <!-- not in the clause 7 schema: {} -->\n",
                comment(l)
            ));
        }
        if !ext.is_empty() {
            s.push_str(&format!(
                "    <accellera-cdc:component>\n{ext}    </accellera-cdc:component>\n"
            ));
        }
        s.push_str("  </ipxact:vendorExtensions>\n");
    }
    s.push_str("</ipxact:component>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accellera::parse;
    use std::sync::Arc;

    /// Element names in document order, checking that tags nest and close.
    fn elements(xml: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack: Vec<String> = Vec::new();
        let mut rest = xml;
        while let Some(i) = rest.find('<') {
            rest = &rest[i..];
            if rest.starts_with("<!--") {
                let e = rest.find("-->").expect("unclosed comment");
                assert!(!rest[4..e].contains("--"), "-- inside a comment");
                rest = &rest[e + 3..];
                continue;
            }
            if rest.starts_with("<?") {
                rest = &rest[rest.find("?>").unwrap() + 2..];
                continue;
            }
            let e = rest.find('>').expect("unclosed tag");
            let tag = &rest[1..e];
            rest = &rest[e + 1..];
            if let Some(n) = tag.strip_prefix('/') {
                assert_eq!(stack.pop().as_deref(), Some(n.trim()), "mismatched </{n}>");
            } else {
                let name = tag.split_whitespace().next().unwrap().trim_end_matches('/');
                out.push(name.to_string());
                if !tag.ends_with('/') {
                    stack.push(name.to_string());
                }
            }
            if let Some(t) = rest.find('<') {
                let text = &rest[..t];
                assert!(
                    !text.contains('&') || text.contains(';'),
                    "bad entity in {text}"
                );
            }
        }
        assert!(stack.is_empty(), "unclosed {stack:?}");
        out
    }

    const SRC: &str = "\
accellera_cdc::set_module -name ipx
accellera_cdc::set_param -name W -type int -value 8
accellera_cdc::set_port -name clk -direction input -type clock
accellera_cdc::set_port -name vclk -type virtual_clock
accellera_cdc::set_port -name rst_n -direction input -type async_reset -polarity low -associated_to_clocks clk
accellera_cdc::set_port -name {d[W-1:0]} -direction input -type data -associated_from_clocks vclk \\
    -associated_to_clocks clk -cdc_control en -hamming1 true
accellera_cdc::set_port -name en -direction input -type cdc_control -associated_from_clocks vclk \\
    -associated_to_clocks clk -associated_inputs d -cdc_control_setup 2
accellera_cdc::set_port -name rc -direction input -type rdc_control -rdc_data_from_reset rst_n
accellera_cdc::set_port -name mode -direction input -constant 1
accellera_cdc::set_port -name st -direction input -cdc_static {}
accellera_cdc::set_clock_group -name g1 -clocks {clk vclk}
accellera_cdc::set_reset_group -name rg -resets {rst_n}
";

    fn xml() -> String {
        let f: Arc<str> = Arc::from("ipx.tcl");
        let (mods, d) = parse(&f, SRC);
        assert!(
            d.iter().all(|x| x.severity != q3acdc_text::Severity::Error),
            "{d:?}"
        );
        write(&mods[0], &["test".to_string()])
    }

    #[test]
    fn well_formed_and_labelled_draft() {
        let x = xml();
        let els = elements(&x);
        assert_eq!(els[0], "ipxact:component");
        assert!(x.contains(&format!("xmlns:accellera-cdc=\"{DRAFT_NS}\"")));
        assert!(x.contains("DRAFT: Accellera CDC 1.0 clause 7 gives no XML namespace URI"));
        // one port per base name, each wrapped as in figure 31
        assert_eq!(els.iter().filter(|e| *e == "ipxact:port").count(), 8);
        assert_eq!(els.iter().filter(|e| *e == "accellera-cdc:wire").count(), 8);
    }

    /// The document with the indentation and line breaks removed.
    fn flat(x: &str) -> String {
        x.lines().map(str::trim).collect()
    }

    #[test]
    fn port_types_and_references() {
        let x = flat(&xml());
        // clock and virtual clock (phantom)
        assert!(x.contains(
            "<ipxact:name>vclk</ipxact:name><ipxact:wire><ipxact:direction>phantom</ipxact:direction>"
        ));
        assert!(x.contains("<ipxact:isClock>true</ipxact:isClock>"));
        // reset with polarity and clock reference
        assert!(x.contains("<accellera-cdc:polarity>low</accellera-cdc:polarity>"));
        // data: vector with the parameter expression, control reference
        assert!(x.contains("<ipxact:left>W-1</ipxact:left>"));
        assert!(x.contains(
            "<accellera-cdc:control><accellera-cdc:inputPortReference>en</accellera-cdc:inputPortReference>"
        ));
        // hamming1 and setup are kept, in a comment
        assert!(x.contains("<!-- not in the clause 7 schema: -hamming1 true -->"));
        assert!(x.contains("-cdc_control_setup 2"));
        // rdc control
        assert!(
            x.contains("<accellera-cdc:dataFromResets><accellera-cdc:resetPortReference>rst_n")
        );
        // constant and static (no clock: static to any clock)
        assert!(x.contains("<accellera-cdc:constant>1</accellera-cdc:constant>"));
        assert!(x.contains("<accellera-cdc:static/>"));
        // clock group; reset group kept as a comment
        assert!(
            x.contains("<accellera-cdc:clockGroup><accellera-cdc:name>g1</accellera-cdc:name>")
        );
        assert!(x.contains("not in the clause 7 schema: set_reset_group -name rg"));
        assert!(x.contains("<ipxact:parameter parameterId=\"W\" resolve=\"user\">"));
    }

    #[test]
    fn escapes_text() {
        assert_eq!(esc("a<b&\"c\""), "a&lt;b&amp;&quot;c&quot;");
        assert_eq!(comment("a--b"), "a- -b");
    }
}
