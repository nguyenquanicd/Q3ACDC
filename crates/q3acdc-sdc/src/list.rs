//! Tcl list helpers.

/// Split a Tcl list into elements (braces and quotes group, no substitution).
pub fn split(s: &str) -> Result<Vec<String>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        while i < c.len() && c[i].is_whitespace() {
            i += 1;
        }
        if i >= c.len() {
            break;
        }
        if c[i] == '{' {
            let mut depth = 1;
            let st = i + 1;
            i += 1;
            while i < c.len() && depth > 0 {
                match c[i] {
                    '\\' => i += 1,
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            if depth != 0 {
                return Err("unmatched open brace in list".into());
            }
            out.push(c[st..i - 1].iter().collect());
        } else if c[i] == '"' {
            let st = i + 1;
            i += 1;
            while i < c.len() && c[i] != '"' {
                if c[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            if i >= c.len() {
                return Err("unmatched quote in list".into());
            }
            out.push(c[st..i].iter().collect());
            i += 1;
        } else {
            let st = i;
            while i < c.len() && !c[i].is_whitespace() {
                if c[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            let i2 = i.min(c.len());
            out.push(c[st..i2].iter().collect());
        }
    }
    Ok(out)
}

/// Quote one element for inclusion in a list.
pub fn quote(e: &str) -> String {
    if e.is_empty() {
        return "{}".into();
    }
    if e.chars()
        .any(|c| c.is_whitespace() || "{}\"[]$;\\".contains(c))
    {
        format!("{{{e}}}")
    } else {
        e.to_string()
    }
}

pub fn join(items: &[String]) -> String {
    items.iter().map(|s| quote(s)).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip() {
        let v = vec!["a".to_string(), "b c".into(), "".into(), "port:x".into()];
        assert_eq!(super::split(&super::join(&v)).unwrap(), v);
    }
}
