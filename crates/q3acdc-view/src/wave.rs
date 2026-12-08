//! Waveform view of a counterexample (brainstorm §7 P3 "waveform witness").

use q3acdc_text::json::Json;

/// A counterexample trace as the report gives it: frame 0 is the reset
/// state; the property fails between the last two frames.
#[derive(Clone, Debug, PartialEq)]
pub struct Witness {
    pub frames: usize,
    /// (signal, value per frame).
    pub signals: Vec<(String, Vec<bool>)>,
}

/// A run of one value, for drawing a waveform row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start: usize,
    pub len: usize,
    pub value: bool,
}

impl Witness {
    pub fn from_json(j: &Json) -> Witness {
        let frames = j.get("frames").and_then(|v| v.as_i64()).unwrap_or(0) as usize;
        let signals = j
            .get("signals")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
            .iter()
            .map(|s| {
                let name = s.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let vals = s.get("values").and_then(|v| v.as_str()).unwrap_or("");
                (name.to_string(), vals.bytes().map(|b| b == b'1').collect())
            })
            .collect();
        Witness { frames, signals }
    }

    /// Step at which the property fails (between this frame and the next).
    pub fn failing_step(&self) -> Option<usize> {
        self.frames.checked_sub(2)
    }

    /// Signals whose value changes from frame `t` to frame `t + 1`.
    pub fn changed_at(&self, t: usize) -> Vec<usize> {
        (0..self.signals.len())
            .filter(|&k| {
                let v = &self.signals[k].1;
                t + 1 < v.len() && v[t] != v[t + 1]
            })
            .collect()
    }

    /// Value runs of one signal.
    pub fn segments(&self, k: usize) -> Vec<Segment> {
        let v = &self.signals[k].1;
        let mut out: Vec<Segment> = Vec::new();
        for (t, &x) in v.iter().enumerate() {
            match out.last_mut() {
                Some(s) if s.value == x => s.len += 1,
                _ => out.push(Segment {
                    start: t,
                    len: 1,
                    value: x,
                }),
            }
        }
        out
    }

    /// Value of a bus (signals `name[i]`) per frame, LSB at index 0, as hex
    /// text: what the GUI shows on a bus row. `None` when no bit is present.
    pub fn bus_values(&self, name: &str) -> Option<Vec<String>> {
        let mut bits: Vec<(u32, &Vec<bool>)> = self
            .signals
            .iter()
            .filter_map(|(n, v)| {
                let i = n.strip_prefix(name)?.strip_prefix('[')?.strip_suffix(']')?;
                Some((i.parse().ok()?, v))
            })
            .collect();
        if bits.is_empty() {
            return None;
        }
        bits.sort_by_key(|b| b.0);
        Some(
            (0..self.frames)
                .map(|t| {
                    let mut digits = Vec::new();
                    for chunk in bits.chunks(4) {
                        let mut d = 0u32;
                        for &(i, v) in chunk {
                            if v.get(t).copied().unwrap_or(false) {
                                d |= 1 << ((i - bits[0].0) % 4);
                            }
                        }
                        digits.push(char::from_digit(d, 16).unwrap());
                    }
                    digits.iter().rev().collect()
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_and_changes() {
        let w = Witness {
            frames: 3,
            signals: vec![
                ("q[0]".into(), vec![false, false, true]),
                ("q[1]".into(), vec![false, true, false]),
                ("x".into(), vec![true, true, true]),
            ],
        };
        assert_eq!(w.failing_step(), Some(1));
        assert_eq!(w.changed_at(1), vec![0, 1]);
        assert_eq!(
            w.segments(0),
            vec![
                Segment {
                    start: 0,
                    len: 2,
                    value: false
                },
                Segment {
                    start: 2,
                    len: 1,
                    value: true
                }
            ]
        );
        assert_eq!(w.bus_values("q").unwrap(), vec!["0", "2", "1"]);
        assert_eq!(w.bus_values("y"), None);
    }
}
