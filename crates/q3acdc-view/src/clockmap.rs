//! Clock map: clocks as nodes (one column per clock root, generated clocks
//! under their master) and crossings as edges between clock domains.

use crate::Report;

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub name: String,
    pub root: String,
    pub ratio: String,
    pub period_ps: Option<i64>,
    pub sequential_count: i64,
    /// Layout position in the unit square (x by root column, y by row).
    pub x: f32,
    pub y: f32,
}

/// Crossings from one domain to another. Sources that are not clocks (async
/// input ports, blackboxes, quasi-static nets) get a node of their own.
#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub crossings: usize,
    pub violations: usize,
    /// Relation of the pair as the report states it ("asynchronous", ...).
    pub relation: String,
}

#[derive(Clone, Debug, Default)]
pub struct ClockMap {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

impl ClockMap {
    pub fn build(r: &Report) -> ClockMap {
        let mut m = ClockMap::default();
        for c in &r.clocks {
            m.nodes.push(Node {
                name: c.name.clone(),
                root: c.root.clone(),
                ratio: c.ratio.clone(),
                period_ps: c.period_ps,
                sequential_count: c.sequential_count,
                x: 0.0,
                y: 0.0,
            });
        }
        for x in &r.crossings {
            let a = m.node(&x.source_clock);
            let b = m.node(&x.dest_clock);
            let e = match m.edges.iter().position(|e| e.from == a && e.to == b) {
                Some(e) => e,
                None => {
                    m.edges.push(Edge {
                        from: a,
                        to: b,
                        crossings: 0,
                        violations: 0,
                        relation: r
                            .relation(&x.source_clock, &x.dest_clock)
                            .unwrap_or("asynchronous")
                            .to_string(),
                    });
                    m.edges.len() - 1
                }
            };
            m.edges[e].crossings += 1;
            if x.is_violation() {
                m.edges[e].violations += 1;
            }
        }
        m.layout();
        m
    }

    /// Node of a domain, added (as its own root) when it is not a clock.
    fn node(&mut self, name: &str) -> usize {
        if let Some(k) = self.nodes.iter().position(|n| n.name == name) {
            return k;
        }
        self.nodes.push(Node {
            name: name.to_string(),
            root: name.to_string(),
            ratio: String::new(),
            period_ps: None,
            sequential_count: 0,
            x: 0.0,
            y: 0.0,
        });
        self.nodes.len() - 1
    }

    /// Roots in order of first appearance become columns; the clocks of a
    /// root stack in its column, the root clock first.
    fn layout(&mut self) {
        let mut roots: Vec<String> = Vec::new();
        for n in &self.nodes {
            if !roots.contains(&n.root) {
                roots.push(n.root.clone());
            }
        }
        let cols = roots.len().max(1) as f32;
        for (ci, root) in roots.iter().enumerate() {
            let mut members: Vec<usize> = (0..self.nodes.len())
                .filter(|&k| self.nodes[k].root == *root)
                .collect();
            members.sort_by_key(|&k| (self.nodes[k].name != *root, k));
            let rows = members.len() as f32;
            for (ri, &k) in members.iter().enumerate() {
                self.nodes[k].x = (ci as f32 + 0.5) / cols;
                self.nodes[k].y = (ri as f32 + 0.5) / rows;
            }
        }
    }
}

impl Report {
    /// Relation of two clocks as the report states it (either order).
    pub fn relation(&self, a: &str, b: &str) -> Option<&str> {
        if a == b {
            return Some("same");
        }
        self.relations
            .iter()
            .find(|r| (r.a == a && r.b == b) || (r.a == b && r.b == a))
            .map(|r| r.relation.as_str())
    }
}
