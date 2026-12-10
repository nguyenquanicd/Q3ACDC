//! Cone schematic (brainstorm §7 P3): lays out the JSON of `q3acdc cone`
//! as columns from the sources (left) to the destination (right).

use q3acdc_text::json::{Json, parse};

#[derive(Clone, Debug, PartialEq)]
pub struct SchNode {
    pub name: String,
    pub cell_type: String,
    /// "dest", "logic" or "source".
    pub role: String,
    /// "clock", "async_input", "unknown", "static", "clock_port", "none" or "".
    pub domain: String,
    pub clocks: Vec<String>,
    pub location: String,
    /// τ of the cell's output ("clean", "settled(k)", "meta"; empty when the
    /// cone was written without taint), for colouring.
    pub taint: String,
    /// A source in another domain than the destination: drawn highlighted.
    pub crossing: bool,
    /// Column (0 = destination) and row within it.
    pub level: usize,
    pub row: usize,
    /// Position in the unit square.
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchEdge {
    pub from: usize,
    pub to: usize,
    pub pin: String,
    pub net: String,
    /// Runs right to left: the destination's own output feeding its cone
    /// (a hold or enable loop), drawn as a return wire.
    pub feedback: bool,
}

#[derive(Clone, Debug)]
pub struct Schematic {
    pub dest: String,
    pub truncated: bool,
    pub nodes: Vec<SchNode>,
    pub edges: Vec<SchEdge>,
    /// Columns (levels + 1).
    pub columns: usize,
}

fn s(j: &Json, k: &str) -> String {
    j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

impl Schematic {
    pub fn parse(text: &str) -> Result<Schematic, String> {
        let j = parse(text).map_err(|e| format!("not a JSON cone: {e}"))?;
        if s(&j, "format") != "q3acdc-cone" {
            return Err("not a q3acdc cone (format is not \"q3acdc-cone\")".into());
        }
        let arr = |k: &str| j.get(k).and_then(|v| v.as_arr()).unwrap_or(&[]).to_vec();
        let mut nodes: Vec<SchNode> = arr("cells")
            .iter()
            .map(|c| SchNode {
                name: s(c, "name"),
                cell_type: s(c, "type"),
                role: s(c, "role"),
                domain: s(c, "domain"),
                clocks: c
                    .get("clocks")
                    .and_then(|v| v.as_arr())
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect(),
                location: s(c, "location"),
                taint: s(c, "taint"),
                crossing: false,
                level: 0,
                row: 0,
                x: 0.0,
                y: 0.0,
            })
            .collect();
        let n = nodes.len();
        let mut edges = Vec::new();
        for e in arr("edges") {
            let id = |k: &str| e.get(k).and_then(|v| v.as_i64()).map(|v| v as usize);
            let (Some(from), Some(to)) = (id("from"), id("to")) else {
                return Err("edge without from/to".into());
            };
            if from >= n || to >= n {
                return Err(format!("edge {from} -> {to} names a missing cell"));
            }
            edges.push(SchEdge {
                from,
                to,
                pin: s(&e, "pin"),
                net: s(&e, "net"),
                feedback: false,
            });
        }
        let dest_clocks = nodes
            .iter()
            .find(|x| x.role == "dest")
            .map(|x| x.clocks.clone())
            .unwrap_or_default();
        for x in nodes.iter_mut().filter(|x| x.role == "source") {
            x.crossing = match x.domain.as_str() {
                "async_input" | "unknown" | "static" => true,
                "clock" => x.clocks != dest_clocks,
                _ => false,
            };
        }
        let mut sch = Schematic {
            dest: s(&j, "dest"),
            truncated: matches!(j.get("truncated"), Some(Json::Bool(true))),
            nodes,
            edges,
            columns: 0,
        };
        sch.layout();
        Ok(sch)
    }

    /// Longest path to the destination gives the column; within a column,
    /// nodes sit at the mean row of the cells they feed (barycentre), which
    /// keeps most wires straight.
    fn layout(&mut self) {
        let n = self.nodes.len();
        if n == 0 {
            return;
        }
        let mut level = vec![0usize; n];
        // relaxation, bounded by n rounds (a combinational loop cannot grow forever);
        // the destination stays in column 0: a wire from its own output back
        // into its cone (e.g. `en = (s2 != ack) && rdy` capturing `ack`) is a
        // return wire, not a reason to move it left
        for _ in 0..n {
            let mut changed = false;
            for e in &self.edges {
                if e.from != e.to
                    && self.nodes[e.from].role != "dest"
                    && level[e.from] < level[e.to] + 1
                    && level[e.to] + 1 < n
                {
                    level[e.from] = level[e.to] + 1;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // sources go to the leftmost column
        let deepest_logic = (0..n)
            .filter(|&k| self.nodes[k].role != "source")
            .map(|k| level[k])
            .max()
            .unwrap_or(0);
        for k in 0..n {
            if self.nodes[k].role == "source" {
                level[k] = deepest_logic + 1;
            }
        }
        let maxl = level.iter().copied().max().unwrap_or(0);
        self.columns = maxl + 1;
        let mut row = vec![0f32; n];
        let mut per_col: Vec<Vec<usize>> = vec![Vec::new(); maxl + 1];
        for (k, &l) in level.iter().enumerate() {
            per_col[l].push(k);
        }
        for (l, col) in per_col.iter_mut().enumerate() {
            if l > 0 {
                let bary = |k: usize| {
                    let rs: Vec<f32> = self
                        .edges
                        .iter()
                        .filter(|e| e.from == k && level[e.to] < l)
                        .map(|e| row[e.to])
                        .collect();
                    if rs.is_empty() {
                        f32::MAX
                    } else {
                        rs.iter().sum::<f32>() / rs.len() as f32
                    }
                };
                col.sort_by(|&a, &b| bary(a).total_cmp(&bary(b)).then(a.cmp(&b)));
            }
            for (r, &k) in col.iter().enumerate() {
                row[k] = r as f32;
                self.nodes[k].level = l;
                self.nodes[k].row = r;
                self.nodes[k].x = 1.0 - (l as f32 + 0.5) / (maxl + 1) as f32;
                self.nodes[k].y = (r as f32 + 0.5) / col.len() as f32;
            }
        }
        for e in &mut self.edges {
            e.feedback = self.nodes[e.from].level <= self.nodes[e.to].level;
        }
    }

    /// Pairs of edges that cross between adjacent columns (a quality measure
    /// for the layout; the GUI may show it in debug builds).
    pub fn crossings(&self) -> usize {
        let mut c = 0;
        for (i, a) in self.edges.iter().enumerate() {
            for b in &self.edges[i + 1..] {
                let (fa, ta) = (&self.nodes[a.from], &self.nodes[a.to]);
                let (fb, tb) = (&self.nodes[b.from], &self.nodes[b.to]);
                if !a.feedback
                    && !b.feedback
                    && fa.level == fb.level
                    && ta.level == tb.level
                    && fa.level == ta.level + 1
                    && (fa.row < fb.row) != (ta.row < tb.row)
                    && fa.row != fb.row
                    && ta.row != tb.row
                {
                    c += 1;
                }
            }
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_of_a_small_cone() {
        let text = r#"{"format":"q3acdc-cone","format_version":1,"dest":"d","truncated":false,
          "cells":[
            {"id":0,"name":"d","type":"q3_dff","role":"dest","domain":"clock","clocks":["b"],"location":"t.v:9:1"},
            {"id":1,"name":"g","type":"q3_xor2","role":"logic","domain":"","clocks":[],"location":"t.v:8:1"},
            {"id":2,"name":"s1","type":"q3_dff","role":"source","domain":"clock","clocks":["a"],"location":"t.v:3:1"},
            {"id":3,"name":"s2","type":"q3_dff","role":"source","domain":"clock","clocks":["b"],"location":"t.v:4:1"}],
          "edges":[{"from":1,"to":0,"pin":"D","net":"n"},{"from":2,"to":1,"pin":"A","net":"a"},{"from":3,"to":1,"pin":"B","net":"b"}]}"#;
        let s = Schematic::parse(text).unwrap();
        assert_eq!(s.columns, 3);
        assert_eq!(
            (s.nodes[0].level, s.nodes[1].level, s.nodes[2].level),
            (0, 1, 2)
        );
        assert!(s.nodes[2].crossing && !s.nodes[3].crossing);
        assert!(s.edges.iter().all(|e| s.nodes[e.from].x < s.nodes[e.to].x));
        assert_eq!(s.crossings(), 0);
    }
}
