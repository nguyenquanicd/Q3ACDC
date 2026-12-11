//! Glob matching: [`glob_match`] for Tcl `string match` (`*`, `?`, `[abc]` classes) and
//! [`obj_match`] for SDC object names (brackets literal, `[hi:lo]` ranges).

pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    match_from(&p, &t)
}

fn class_match(p: &[char], c: char) -> Option<(bool, usize)> {
    // p[0] == '['; returns (matched, length of class token)
    let mut i = 1;
    let negate = i < p.len() && (p[i] == '!' || p[i] == '^');
    if negate {
        i += 1;
    }
    let mut matched = false;
    let mut first = true;
    while i < p.len() && (p[i] != ']' || first) {
        first = false;
        if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
            if p[i] <= c && c <= p[i + 2] {
                matched = true;
            }
            i += 3;
        } else {
            if p[i] == c {
                matched = true;
            }
            i += 1;
        }
    }
    if i >= p.len() {
        return None; // unterminated: treat '[' literally
    }
    Some((matched != negate, i + 1))
}

fn match_from(p: &[char], t: &[char]) -> bool {
    // Iterative with single backtrack point for '*'.
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (usize::MAX, 0usize);
    while ti < t.len() {
        if pi < p.len() {
            match p[pi] {
                '*' => {
                    star_p = pi;
                    star_t = ti;
                    pi += 1;
                    continue;
                }
                '?' => {
                    pi += 1;
                    ti += 1;
                    continue;
                }
                '[' => {
                    if let Some((m, len)) = class_match(&p[pi..], t[ti]) {
                        if m {
                            pi += len;
                            ti += 1;
                            continue;
                        }
                    } else if t[ti] == '[' {
                        pi += 1;
                        ti += 1;
                        continue;
                    }
                }
                '\\' if pi + 1 < p.len() => {
                    if p[pi + 1] == t[ti] {
                        pi += 2;
                        ti += 1;
                        continue;
                    }
                }
                c => {
                    if c == t[ti] {
                        pi += 1;
                        ti += 1;
                        continue;
                    }
                }
            }
        }
        if star_p != usize::MAX {
            pi = star_p + 1;
            star_t += 1;
            ti = star_t;
            continue;
        }
        return false;
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn has_wildcard(s: &str) -> bool {
    s.contains(['*', '?', '['])
}

/// One token of an object-name pattern.
#[derive(Clone, Copy, PartialEq)]
enum Tok {
    Char(char),
    Star,
    Any,
    /// `[hi:lo]` or `[lo:hi]`: a bit index `[k]` with k in the range.
    Range(u64, u64),
}

fn tokens(pattern: &str) -> Vec<Tok> {
    let p: Vec<char> = pattern.chars().collect();
    let mut out = Vec::with_capacity(p.len());
    let mut i = 0;
    while i < p.len() {
        match p[i] {
            '*' => out.push(Tok::Star),
            '?' => out.push(Tok::Any),
            '\\' if i + 1 < p.len() => {
                i += 1;
                out.push(Tok::Char(p[i]));
            }
            '[' => {
                // `[digits:digits]` is a range; anything else is a literal '['
                let close = p[i + 1..].iter().position(|&c| c == ']').map(|k| i + 1 + k);
                let range = close.and_then(|e| {
                    let body: String = p[i + 1..e].iter().collect();
                    let (a, b) = body.split_once(':')?;
                    let ok = |s: &str| {
                        !s.is_empty() && s.len() <= 18 && s.bytes().all(|c| c.is_ascii_digit())
                    };
                    if !ok(a) || !ok(b) {
                        return None;
                    }
                    let (a, b): (u64, u64) = (a.parse().ok()?, b.parse().ok()?);
                    Some((a.min(b), a.max(b), e))
                });
                match range {
                    Some((lo, hi, e)) => {
                        out.push(Tok::Range(lo, hi));
                        i = e;
                    }
                    None => out.push(Tok::Char('[')),
                }
            }
            c => out.push(Tok::Char(c)),
        }
        i += 1;
    }
    out
}

/// Match an SDC object name (`get_ports`, `get_cells`, `get_pins`, `get_nets`,
/// waivers): `*` and `?` are the only wildcards, and `[` `]` are literal, so
/// `d[0]` is bit 0 of `d` and `d[*]` every bit. `d[3:0]` (or `d[0:3]`) matches
/// the bits in that range. `\x` matches `x`, so escaped brackets keep working.
/// Character classes are not object-name syntax (see [`glob_match`] for Tcl
/// `string match`).
pub fn obj_match(pattern: &str, text: &str) -> bool {
    let p = tokens(pattern);
    let t: Vec<char> = text.chars().collect();
    // memo[pi * (n + 1) + ti]: 0 unknown, 1 false, 2 true
    let n = t.len();
    let mut memo = vec![0u8; (p.len() + 1) * (n + 1)];
    obj_rec(&p, &t, 0, 0, &mut memo)
}

fn obj_rec(p: &[Tok], t: &[char], pi: usize, ti: usize, memo: &mut [u8]) -> bool {
    let n = t.len();
    let key = pi * (n + 1) + ti;
    if memo[key] != 0 {
        return memo[key] == 2;
    }
    let r = match p.get(pi) {
        None => ti == n,
        Some(Tok::Star) => (ti..=n).any(|k| obj_rec(p, t, pi + 1, k, memo)),
        Some(Tok::Any) => ti < n && obj_rec(p, t, pi + 1, ti + 1, memo),
        Some(Tok::Char(c)) => ti < n && t[ti] == *c && obj_rec(p, t, pi + 1, ti + 1, memo),
        Some(Tok::Range(lo, hi)) => {
            // `[` digits `]` with the value in range
            if ti < n && t[ti] == '[' {
                let d = t[ti + 1..]
                    .iter()
                    .take_while(|c| c.is_ascii_digit())
                    .count();
                let e = ti + 1 + d;
                d > 0
                    && d <= 18
                    && e < n
                    && t[e] == ']'
                    && t[ti + 1..e]
                        .iter()
                        .collect::<String>()
                        .parse::<u64>()
                        .is_ok_and(|v| *lo <= v && v <= *hi)
                    && obj_rec(p, t, pi + 1, e + 1, memo)
            } else {
                false
            }
        }
    };
    memo[key] = if r { 2 } else { 1 };
    r
}

#[cfg(test)]
mod tests {
    use super::{glob_match, obj_match};
    #[test]
    fn globs() {
        assert!(glob_match("clk*", "clk_a"));
        assert!(glob_match("u_*/r?", "u_a/r1"));
        assert!(!glob_match("u_*/r?", "u_a/r12"));
        // Tcl `string match` keeps character classes
        assert!(glob_match("d[0-3]", "d2"));
        assert!(!glob_match("d[0-3]", "d5"));
        assert!(glob_match("*", ""));
        assert!(glob_match("a\\[1\\]", "a[1]"));
    }

    #[test]
    fn object_names() {
        // brackets are literal: bus bits, not character classes
        assert!(obj_match("d[0]", "d[0]"));
        assert!(!obj_match("d[0]", "d0"));
        assert!(!obj_match("d[0-3]", "d2"));
        assert!(obj_match("d[*]", "d[3]"));
        assert!(!obj_match("d[*]", "d"));
        assert!(obj_match("u_x/r_reg[3]/D", "u_x/r_reg[3]/D"));
        assert!(obj_match("mem[2][*]", "mem[2][7]"));
        assert!(!obj_match("mem[2][*]", "mem[3][7]"));
        // escaped brackets still work
        assert!(obj_match("d\\[0\\]", "d[0]"));
        // ranges, either order
        for k in 0..4 {
            assert!(obj_match("d[3:0]", &format!("d[{k}]")));
            assert!(obj_match("d[0:3]", &format!("d[{k}]")));
        }
        assert!(!obj_match("d[3:0]", "d[4]"));
        assert!(!obj_match("d[3:0]", "d0"));
        assert!(obj_match("m[1:0][2]", "m[1][2]"));
        // not a range: literal
        assert!(obj_match("a[x:y]", "a[x:y]"));
        assert!(obj_match("a[", "a["));
        // wildcards
        assert!(obj_match("clk*", "clk_a"));
        assert!(obj_match("u_*/r?", "u_a/r1"));
        assert!(!obj_match("u_*/r?", "u_a/r12"));
        assert!(obj_match("*", ""));
        assert!(obj_match("*a*b*c*", "xxaxxbxxcxx"));
    }
}
