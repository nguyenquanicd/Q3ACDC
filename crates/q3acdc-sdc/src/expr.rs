//! `expr` evaluator: integers and reals, `+ - * / %`, comparisons, `&& || !`, parentheses,
//! and string operands (quoted or bare words) for `==`, `!=`, `eq`, `ne`.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Num {
    I(i64),
    F(f64),
}

impl Num {
    fn f(self) -> f64 {
        match self {
            Num::I(i) => i as f64,
            Num::F(f) => f,
        }
    }
    fn truth(self) -> bool {
        self.f() != 0.0
    }
    pub fn render(self) -> String {
        match self {
            Num::I(i) => i.to_string(),
            Num::F(f) => {
                if f.fract() == 0.0 && f.abs() < 1e15 {
                    format!("{:.1}", f)
                } else {
                    format!("{}", f)
                }
            }
        }
    }
}

pub fn parse_num(s: &str) -> Option<Num> {
    let s = s.trim();
    if let Ok(i) = s.parse::<i64>() {
        return Some(Num::I(i));
    }
    s.parse::<f64>().ok().filter(|f| f.is_finite()).map(Num::F)
}

#[derive(Debug, Clone, PartialEq)]
enum T {
    N(Num),
    /// String operand (quoted or bare word); only valid around `==`/`!=`.
    S(String),
    Op(&'static str),
}

fn tokenize(s: &str) -> Result<Vec<T>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    const OPS: [&str; 16] = [
        "&&", "||", "==", "!=", "<=", ">=", "<", ">", "+", "-", "*", "/", "%", "(", ")", "!",
    ];
    while i < c.len() {
        if c[i].is_whitespace() {
            i += 1;
            continue;
        }
        if c[i].is_ascii_digit() || (c[i] == '.' && i + 1 < c.len() && c[i + 1].is_ascii_digit()) {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '.') {
                if (c[i] == 'e' || c[i] == 'E')
                    && i + 1 < c.len()
                    && (c[i + 1] == '-' || c[i + 1] == '+')
                {
                    i += 1;
                }
                i += 1;
            }
            let t: String = c[st..i].iter().collect();
            out.push(T::N(parse_num(&t).ok_or(format!("bad number '{t}'"))?));
            continue;
        }
        if c[i] == '"' {
            let st = i + 1;
            i += 1;
            while i < c.len() && c[i] != '"' {
                i += 1;
            }
            if i >= c.len() {
                return Err("unterminated string in expr".into());
            }
            let s: String = c[st..i].iter().collect();
            i += 1;
            out.push(match parse_num(&s) {
                Some(n) => T::N(n),
                None => T::S(s),
            });
            continue;
        }
        if c[i].is_ascii_alphabetic() || c[i] == '_' {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            let w: String = c[st..i].iter().collect();
            out.push(match w.as_str() {
                "eq" => T::Op("=="),
                "ne" => T::Op("!="),
                _ => T::S(w),
            });
            continue;
        }
        let rest: String = c[i..c.len().min(i + 2)].iter().collect();
        if let Some(op) = OPS.iter().find(|o| rest.starts_with(**o)) {
            out.push(T::Op(op));
            i += op.len();
            continue;
        }
        return Err(format!(
            "unsupported token in expr near '{}'",
            c[i..].iter().collect::<String>()
        ));
    }
    Ok(out)
}

pub fn eval(s: &str) -> Result<Num, String> {
    let t = tokenize(s)?;
    let mut i = 0;
    let v = or(&t, &mut i)?;
    if i != t.len() {
        return Err(format!("syntax error in expression '{s}'"));
    }
    Ok(v)
}

fn or(t: &[T], i: &mut usize) -> Result<Num, String> {
    let mut a = and(t, i)?;
    while *i < t.len() && t[*i] == T::Op("||") {
        *i += 1;
        let b = and(t, i)?;
        a = Num::I((a.truth() || b.truth()) as i64);
    }
    Ok(a)
}
fn and(t: &[T], i: &mut usize) -> Result<Num, String> {
    let mut a = cmp(t, i)?;
    while *i < t.len() && t[*i] == T::Op("&&") {
        *i += 1;
        let b = cmp(t, i)?;
        a = Num::I((a.truth() && b.truth()) as i64);
    }
    Ok(a)
}
/// Either a number or a string operand.
fn operand(t: &[T], i: &mut usize) -> Result<Result<Num, String>, String> {
    if let Some(T::S(s)) = t.get(*i) {
        *i += 1;
        return Ok(Err(s.clone()));
    }
    add(t, i).map(Ok)
}

fn as_text(v: Result<Num, String>) -> String {
    match v {
        Ok(n) => n.render(),
        Err(s) => s,
    }
}

fn cmp(t: &[T], i: &mut usize) -> Result<Num, String> {
    let mut a = match operand(t, i)? {
        Ok(n) => n,
        Err(s) => {
            let op = match t.get(*i) {
                Some(T::Op(o @ ("==" | "!="))) => *o,
                _ => return Err(format!("string '{s}' used as a number")),
            };
            *i += 1;
            let b = as_text(operand(t, i)?);
            Num::I(((s == b) == (op == "==")) as i64)
        }
    };
    while *i < t.len() {
        let op = match t[*i] {
            T::Op(o @ ("==" | "!=" | "<" | "<=" | ">" | ">=")) => o,
            _ => break,
        };
        *i += 1;
        let b = match operand(t, i)? {
            Ok(n) => n,
            Err(s) => {
                if !matches!(op, "==" | "!=") {
                    return Err(format!("string '{s}' used as a number"));
                }
                a = Num::I(((a.render() == s) == (op == "==")) as i64);
                continue;
            }
        };
        let (x, y) = (a.f(), b.f());
        let r = match op {
            "==" => x == y,
            "!=" => x != y,
            "<" => x < y,
            "<=" => x <= y,
            ">" => x > y,
            _ => x >= y,
        };
        a = Num::I(r as i64);
    }
    Ok(a)
}
fn add(t: &[T], i: &mut usize) -> Result<Num, String> {
    let mut a = mul(t, i)?;
    while *i < t.len() && (t[*i] == T::Op("+") || t[*i] == T::Op("-")) {
        let plus = t[*i] == T::Op("+");
        *i += 1;
        let b = mul(t, i)?;
        a = match (a, b) {
            (Num::I(x), Num::I(y)) => Num::I(if plus {
                x.wrapping_add(y)
            } else {
                x.wrapping_sub(y)
            }),
            _ => Num::F(if plus { a.f() + b.f() } else { a.f() - b.f() }),
        };
    }
    Ok(a)
}
fn mul(t: &[T], i: &mut usize) -> Result<Num, String> {
    let mut a = un(t, i)?;
    while *i < t.len() && matches!(t[*i], T::Op("*") | T::Op("/") | T::Op("%")) {
        let op = match t[*i] {
            T::Op(o) => o,
            _ => unreachable!(),
        };
        *i += 1;
        let b = un(t, i)?;
        a = match (op, a, b) {
            ("*", Num::I(x), Num::I(y)) => Num::I(x.wrapping_mul(y)),
            ("/", Num::I(_), Num::I(0)) | ("%", _, Num::I(0)) => {
                return Err("divide by zero".into());
            }
            ("/", Num::I(x), Num::I(y)) => Num::I(x.div_euclid(y)),
            ("%", Num::I(x), Num::I(y)) => Num::I(x.rem_euclid(y)),
            ("*", _, _) => Num::F(a.f() * b.f()),
            ("/", _, _) => Num::F(a.f() / b.f()),
            _ => return Err("'%' needs integers".into()),
        };
    }
    Ok(a)
}
fn un(t: &[T], i: &mut usize) -> Result<Num, String> {
    if *i >= t.len() {
        return Err("unexpected end of expression".into());
    }
    match &t[*i] {
        T::Op("-") => {
            *i += 1;
            Ok(match un(t, i)? {
                Num::I(x) => Num::I(-x),
                Num::F(f) => Num::F(-f),
            })
        }
        T::Op("+") => {
            *i += 1;
            un(t, i)
        }
        T::Op("!") => {
            *i += 1;
            Ok(Num::I(!un(t, i)?.truth() as i64))
        }
        T::Op("(") => {
            *i += 1;
            let v = or(t, i)?;
            if *i >= t.len() || t[*i] != T::Op(")") {
                return Err("missing ')'".into());
            }
            *i += 1;
            Ok(v)
        }
        T::N(n) => {
            *i += 1;
            Ok(*n)
        }
        T::Op(o) => Err(format!("unexpected '{o}'")),
        T::S(s) => Err(format!("string '{s}' used as a number")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exprs() {
        assert_eq!(eval("1 + 2 * 3").unwrap(), Num::I(7));
        assert_eq!(eval("10 / 4.0").unwrap(), Num::F(2.5));
        assert_eq!(eval("(2 > 1) && !0").unwrap(), Num::I(1));
        assert_eq!(eval("!1").unwrap(), Num::I(0));
        assert_eq!(eval("!!2 && !(1 != 1)").unwrap(), Num::I(1));
        assert_eq!(eval("\"clk_a\" == \"clk_a\"").unwrap(), Num::I(1));
        assert_eq!(eval("abc ne \"abd\" && 1").unwrap(), Num::I(1));
        assert_eq!(eval("\"3\" == 3").unwrap(), Num::I(1));
        assert!(eval("abc + 1").is_err());
    }
}
