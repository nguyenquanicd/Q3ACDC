//! Recursive-descent parser for the RTL subset, with a precedence-climbing
//! expression parser. Errors are `HDL-E01` (syntax) or `HDL-E02` (construct
//! outside the supported subset); the parser recovers at item level.

use crate::ast::*;
use crate::lex::{Tok, Token};
use q3acdc_netlist::Dir;
use q3acdc_text::{Diag, Loc};

pub struct Parser {
    t: Vec<Token>,
    p: usize,
    pub diags: Vec<Diag>,
    /// pending attributes for the next declaration
    attrs: Vec<(String, String)>,
    /// `import` at file level: applies to every later module of the file
    file_imports: Vec<(String, Option<String>)>,
    /// `import` inside the module being parsed
    local_imports: Vec<(String, Option<String>)>,
    /// `modport` inside the interface being parsed
    modports: Vec<(String, Vec<(Dir, String)>)>,
    /// Name of the function being parsed (kept when its header fails).
    func_name: Option<(String, Loc)>,
}

/// Parse failure marker; the diagnostic is already recorded.
#[derive(Debug)]
pub struct Fail;
type R<T> = Result<T, Fail>;

const ITEM_END: &[&str] = &[
    "endmodule",
    "end",
    "endgenerate",
    "endfunction",
    "endtask",
    "endcase",
];

/// Keywords that end a procedural block (statement recovery stops before one
/// it did not open).
const BLOCK_END: &[&str] = &["end", "endcase", "join", "join_any", "join_none"];

/// Keywords that end a function, module or other container: statement
/// recovery never skips past one.
const HARD_END: &[&str] = &[
    "endfunction",
    "endtask",
    "endmodule",
    "endgenerate",
    "endpackage",
    "endinterface",
    "module",
    "function",
    "task",
];

/// Statement keywords that are not in `is_keyword` (never a type name).
const STMT_KW: &[&str] = &[
    "return", "break", "continue", "while", "repeat", "forever", "fork", "wait", "disable",
    "assert", "assume", "cover", "unique", "unique0", "priority", "foreach", "do", "void",
];

/// The closer recorded on the recovery stack for a block-end keyword.
fn block_closer(kw: &str) -> &'static str {
    match kw {
        "end" => "end",
        "endcase" => "endcase",
        _ => "join",
    }
}

/// Track structures opened and closed by `t` during statement recovery;
/// returns true when `t` closes a `begin`/`case`/`fork` block.
fn track_open(stack: &mut Vec<&'static str>, t: &Tok) -> bool {
    let closer: &'static str = match t {
        Tok::Op("(") => {
            stack.push(")");
            return false;
        }
        Tok::Op("[") => {
            stack.push("]");
            return false;
        }
        Tok::Op("{") => {
            stack.push("}");
            return false;
        }
        Tok::Ident(s) => match s.as_str() {
            "begin" => {
                stack.push("end");
                return false;
            }
            "fork" => {
                stack.push("join");
                return false;
            }
            "case" | "casez" | "casex" | "randcase" => {
                stack.push("endcase");
                return false;
            }
            s if BLOCK_END.contains(&s) => block_closer(s),
            _ => return false,
        },
        Tok::Op(")") => ")",
        Tok::Op("]") => "]",
        Tok::Op("}") => "}",
        _ => return false,
    };
    if let Some(i) = stack.iter().rposition(|c| *c == closer) {
        stack.truncate(i);
        return matches!(closer, "end" | "endcase" | "join");
    }
    false
}

impl Parser {
    pub fn new(t: Vec<Token>) -> Self {
        Parser {
            t,
            p: 0,
            diags: Vec::new(),
            attrs: Vec::new(),
            file_imports: Vec::new(),
            local_imports: Vec::new(),
            modports: Vec::new(),
            func_name: None,
        }
    }

    // ------------------------------------------------------------ helpers
    fn tok(&self) -> &Tok {
        &self.t[self.p].tok
    }
    fn tok_at(&self, k: usize) -> &Tok {
        &self.t[(self.p + k).min(self.t.len() - 1)].tok
    }
    fn loc(&self) -> Loc {
        self.t[self.p].loc
    }
    fn bump(&mut self) -> Token {
        let t = self.t[self.p].clone();
        if self.p + 1 < self.t.len() {
            self.p += 1;
        }
        t
    }
    fn is_op(&self, op: &str) -> bool {
        matches!(self.tok(), Tok::Op(o) if *o == op)
    }
    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.tok(), Tok::Ident(s) if s == kw)
    }
    fn eat_op(&mut self, op: &str) -> bool {
        if self.is_op(op) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.is_kw(kw) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn error<T>(&mut self, msg: impl Into<String>) -> R<T> {
        let l = self.loc();
        let found = match self.tok() {
            Tok::Ident(s) => format!("'{s}'"),
            Tok::Op(o) => format!("'{o}'"),
            Tok::Eof => "end of file".into(),
            Tok::Dec(d) => format!("number {d}"),
            other => format!("{other:?}"),
        };
        self.diags.push(Diag::error(
            "HDL-E01",
            l,
            format!("{}, found {found}", msg.into()),
        ));
        Err(Fail)
    }
    fn unsupported<T>(&mut self, what: &str) -> R<T> {
        let l = self.loc();
        self.diags.push(
            Diag::error(
                "HDL-E02",
                l,
                format!("{what} is not supported in this version"),
            )
            .with_objects(vec![what.to_string()]),
        );
        Err(Fail)
    }
    fn expect_op(&mut self, op: &str) -> R<()> {
        if self.eat_op(op) {
            Ok(())
        } else {
            self.error(format!("expected '{op}'"))
        }
    }
    fn expect_kw(&mut self, kw: &str) -> R<()> {
        if self.eat_kw(kw) {
            Ok(())
        } else {
            self.error(format!("expected '{kw}'"))
        }
    }
    fn ident(&mut self) -> R<String> {
        match self.tok().clone() {
            Tok::Ident(s) if !is_keyword(&s) => {
                self.bump();
                Ok(s)
            }
            _ => self.error("expected identifier"),
        }
    }
    /// Skip to just after the next `;` at nesting depth 0 (or stop before an item end keyword).
    fn recover(&mut self) {
        let mut depth = 0i32;
        loop {
            match self.tok() {
                Tok::Eof => return,
                Tok::Op("(" | "[" | "{") => depth += 1,
                Tok::Op(")" | "]" | "}") => depth -= 1,
                Tok::Op(";") if depth <= 0 => {
                    self.bump();
                    return;
                }
                Tok::Ident(s)
                    if depth <= 0 && (ITEM_END.contains(&s.as_str()) || s == "module") =>
                {
                    return;
                }
                _ => {}
            }
            self.bump();
        }
    }

    /// Recover after a failed item, always moving past at least one token:
    /// a stray block-end keyword the loop does not expect would otherwise stop
    /// `recover` in place forever.
    fn recover_item(&mut self, start: usize) {
        self.recover();
        if self.p == start {
            self.bump();
        }
    }

    /// Skip the rest of the statement that started at token `start` and
    /// failed at the current token, keeping the procedural context (F11):
    /// structures opened since `start` (`(`, `begin`, `case`, `fork` ...)
    /// are closed first, then the statement ends at `;` or at the close of
    /// its block. Stops before a block terminator that it did not open, so
    /// the enclosing block resumes there. Records no diagnostic.
    fn skip_stmt(&mut self, start: usize) {
        let mut k = start;
        while matches!(self.t.get(k).map(|t| &t.tok), Some(Tok::Ident(s)) if matches!(s.as_str(), "unique" | "unique0" | "priority"))
        {
            k += 1;
        }
        let is_if = matches!(self.t.get(k).map(|t| &t.tok), Some(Tok::Ident(s)) if s == "if");
        let mut stack: Vec<&'static str> = Vec::new();
        for t in &self.t[start..self.p] {
            track_open(&mut stack, &t.tok);
        }
        loop {
            let t = self.tok().clone();
            match &t {
                Tok::Eof => return,
                Tok::Ident(s) if HARD_END.contains(&s.as_str()) => return,
                Tok::Ident(s)
                    if BLOCK_END.contains(&s.as_str()) && !stack.contains(&block_closer(s)) =>
                {
                    return;
                }
                _ => {}
            }
            if stack.is_empty() {
                match &t {
                    Tok::Op(";") => {
                        self.bump();
                        if is_if && self.eat_kw("else") {
                            continue;
                        }
                        return;
                    }
                    Tok::Ident(s) if s == "else" && !is_if => return,
                    _ => {}
                }
            }
            let closed = track_open(&mut stack, &t);
            self.bump();
            if closed && stack.is_empty() {
                if is_if && self.eat_kw("else") {
                    continue;
                }
                return;
            }
        }
    }

    /// Warn that a simulation-only construct was left out (HDL-W10).
    fn left_out(&mut self, loc: &Loc, what: &str, obj: &str) {
        self.diags.push(
            Diag::warning(
                "HDL-W10",
                *loc,
                format!("{what} left out: simulation only, no hardware"),
            )
            .with_objects(vec![obj.to_string()]),
        );
    }

    // ------------------------------------------------------------ file / module
    pub fn parse_file(&mut self) -> RtlFile {
        let mut f = RtlFile::default();
        loop {
            match self.tok() {
                Tok::Eof => break,
                Tok::Ident(s) if s == "module" || s == "macromodule" => match self.module() {
                    Ok(mut m) => {
                        let mut imps = self.file_imports.clone();
                        imps.append(&mut m.imports);
                        m.imports = imps;
                        f.modules.push(m)
                    }
                    Err(Fail) => {
                        while !matches!(self.tok(), Tok::Eof) && !self.is_kw("endmodule") {
                            self.bump();
                        }
                        self.eat_kw("endmodule");
                    }
                },
                Tok::Op("(") if matches!(self.tok_at(1), Tok::Op("*")) => {
                    let _ = self.attributes();
                }
                Tok::Ident(s) if s == "timeunit" || s == "timeprecision" => self.recover(),
                Tok::Ident(s) if s == "interface" => match self.module() {
                    Ok(mut m) => {
                        m.imports.splice(0..0, self.file_imports.clone());
                        f.interfaces.push(m)
                    }
                    Err(Fail) => {
                        while !matches!(self.tok(), Tok::Eof) && !self.is_kw("endinterface") {
                            self.bump();
                        }
                        self.eat_kw("endinterface");
                    }
                },
                Tok::Ident(s) if s == "package" => match self.package() {
                    Ok(pk) => f.packages.push(pk),
                    Err(Fail) => {
                        while !matches!(self.tok(), Tok::Eof) && !self.is_kw("endpackage") {
                            self.bump();
                        }
                        self.eat_kw("endpackage");
                    }
                },
                Tok::Ident(s) if s == "import" => match self.import_list() {
                    Ok(mut v) => self.file_imports.append(&mut v),
                    Err(Fail) => self.recover(),
                },
                _ => {
                    let _: R<()> = self.error("expected 'module'");
                    self.bump();
                    while !matches!(self.tok(), Tok::Eof) && !self.is_kw("module") {
                        self.bump();
                    }
                }
            }
        }
        f
    }

    fn attributes(&mut self) -> R<()> {
        // (* name [= value] {, ...} *)
        self.expect_op("(")?;
        self.expect_op("*")?;
        loop {
            let name = self.ident()?;
            let mut val = String::new();
            if self.eat_op("=") {
                let e = self.expr()?;
                val = match e {
                    Expr::Str(s, _) => s,
                    Expr::Id(s, _) => s,
                    Expr::Num { bits, .. } => {
                        let v: u64 = bits
                            .iter()
                            .enumerate()
                            .map(|(i, b)| if *b == b'1' && i < 64 { 1u64 << i } else { 0 })
                            .sum();
                        v.to_string()
                    }
                    _ => String::new(),
                };
            }
            self.attrs.push((name, val));
            if !self.eat_op(",") {
                break;
            }
        }
        self.expect_op("*")?;
        self.expect_op(")")
    }

    /// `import p::*;` / `import p::a, q::b;`
    fn import_list(&mut self) -> R<Vec<(String, Option<String>)>> {
        self.expect_kw("import")?;
        let mut v = Vec::new();
        loop {
            let pkg = self.ident()?;
            self.expect_op("::")?;
            if self.eat_op("*") {
                v.push((pkg, None));
            } else {
                let n = self.ident()?;
                v.push((pkg, Some(n)));
            }
            if !self.eat_op(",") {
                break;
            }
        }
        self.expect_op(";")?;
        Ok(v)
    }

    fn package(&mut self) -> R<Package> {
        let loc = self.loc();
        self.bump(); // package
        let _ = self.eat_kw("automatic") || self.eat_kw("static");
        let name = self.ident()?;
        self.expect_op(";")?;
        let mut items = Vec::new();
        let mut attrs = Vec::new();
        loop {
            if self.eat_kw("endpackage") {
                break;
            }
            if matches!(self.tok(), Tok::Eof) {
                return self.error("expected 'endpackage'");
            }
            let start = self.p;
            let l = self.loc();
            match self.item(&mut attrs) {
                Ok(v) => {
                    for it in v {
                        match it {
                            Item::Param(_) | Item::Typedef(..) | Item::Function(_) => items.push(it),
                            _ => self.diags.push(Diag::error(
                                "HDL-E02",
                                l,
                                "only parameters, typedefs and functions are supported in a package",
                            )),
                        }
                    }
                }
                Err(Fail) => self.recover_item(start),
            }
        }
        // a package's own imports are not tracked: its names must be qualified
        self.local_imports.clear();
        if self.eat_op(":") {
            let _ = self.ident();
        }
        Ok(Package { name, items, loc })
    }

    /// A packed data type.
    fn type_spec(&mut self) -> R<TypeSpec> {
        let l = self.loc();
        if self.eat_kw("enum") {
            let base = if self.is_op("{") {
                TypeSpec::Vector {
                    signed: true,
                    dims: vec![(num(31, &l), num(0, &l))],
                }
            } else {
                self.type_spec()?
            };
            self.expect_op("{")?;
            let mut members = Vec::new();
            loop {
                let ml = self.loc();
                let n = self.ident()?;
                let v = if self.eat_op("=") {
                    Some(self.expr()?)
                } else {
                    None
                };
                members.push((n, v, ml));
                if !self.eat_op(",") {
                    break;
                }
            }
            self.expect_op("}")?;
            return Ok(TypeSpec::Enum {
                base: Box::new(base),
                members,
            });
        }
        if self.eat_kw("struct") {
            if !self.eat_kw("packed") {
                return self.unsupported("unpacked struct");
            }
            self.eat_kw("signed");
            self.eat_kw("unsigned");
            self.expect_op("{")?;
            let mut fields = Vec::new();
            while !self.eat_op("}") {
                let ft = self.type_spec()?;
                loop {
                    let n = self.ident()?;
                    fields.push((n, ft.clone()));
                    if !self.eat_op(",") {
                        break;
                    }
                }
                self.expect_op(";")?;
            }
            return Ok(TypeSpec::Struct(fields));
        }
        if self.is_kw("union") {
            return self.unsupported("union");
        }
        let Tok::Ident(kw) = self.tok().clone() else {
            return self.error("expected a data type");
        };
        let fixed = |w: i64, signed: bool| TypeSpec::Vector {
            signed,
            dims: vec![(num(w - 1, &l), num(0, &l))],
        };
        let t = match kw.as_str() {
            "logic" | "bit" | "reg" => {
                self.bump();
                let signed = self.eat_kw("signed");
                self.eat_kw("unsigned");
                let mut dims = Vec::new();
                while self.is_op("[") {
                    dims.push(self.range()?);
                }
                return Ok(TypeSpec::Vector { signed, dims });
            }
            "int" | "integer" => fixed(32, true),
            "string" => {
                // simulation-only type: a byte placeholder (see lower::resolve_type)
                self.bump();
                return Ok(TypeSpec::Named(kw.clone(), Vec::new(), l));
            }
            "shortint" => fixed(16, true),
            "longint" => fixed(64, true),
            "byte" => fixed(8, true),
            _ if !is_keyword(&kw) => {
                self.bump();
                let mut name = kw.clone();
                if self.eat_op("::") {
                    name = format!("{name}::{}", self.ident()?);
                }
                let mut dims = Vec::new();
                while self.is_op("[") {
                    dims.push(self.range()?);
                }
                return Ok(TypeSpec::Named(name, dims, l));
            }
            _ => return self.error("expected a data type"),
        };
        self.bump();
        if self.eat_kw("unsigned")
            && let TypeSpec::Vector { dims, .. } = t
        {
            return Ok(TypeSpec::Vector {
                signed: false,
                dims,
            });
        }
        self.eat_kw("signed");
        Ok(t)
    }

    /// At a module item: does a user-type declaration (`T x;`, `p::T x;`,
    /// `T [3:0] x;`) start here, rather than an instantiation?
    fn is_type_decl(&self) -> bool {
        let Tok::Ident(t) = self.tok() else {
            return false;
        };
        if is_keyword(t) {
            return false;
        }
        match self.tok_at(1) {
            Tok::Op("::") | Tok::Op("[") => true,
            Tok::Ident(_) => {
                let mut k = 2;
                loop {
                    match self.tok_at(k) {
                        Tok::Op("[") => {
                            let mut depth = 0;
                            loop {
                                match self.tok_at(k) {
                                    Tok::Op("[") => depth += 1,
                                    Tok::Op("]") => {
                                        depth -= 1;
                                        if depth == 0 {
                                            break;
                                        }
                                    }
                                    Tok::Eof => return false,
                                    _ => {}
                                }
                                k += 1;
                            }
                            k += 1;
                        }
                        Tok::Op(";") | Tok::Op(",") | Tok::Op("=") => return true,
                        _ => return false,
                    }
                }
            }
            _ => false,
        }
    }

    fn module(&mut self) -> R<RtlModule> {
        let loc = self.loc();
        let end_kw = if self.is_kw("interface") {
            "endinterface"
        } else {
            "endmodule"
        };
        self.bump(); // module / interface
        let _ = self.eat_kw("automatic") || self.eat_kw("static");
        let name = self.ident()?;
        let mut m = RtlModule {
            name,
            loc,
            params: Vec::new(),
            port_order: Vec::new(),
            items: Vec::new(),
            attrs: Vec::new(),
            imports: Vec::new(),
            modports: Vec::new(),
        };
        self.local_imports.clear();
        self.modports.clear();
        while self.is_kw("import") {
            let mut v = self.import_list()?;
            m.imports.append(&mut v);
        }
        if self.eat_op("#") {
            self.expect_op("(")?;
            if !self.is_op(")") {
                let mut local = false;
                loop {
                    if self.eat_kw("parameter") {
                        local = false;
                    } else if self.eat_kw("localparam") {
                        local = true;
                    }
                    let mut p = self.param_one(local)?;
                    p.local = local;
                    m.params.push(p);
                    if !self.eat_op(",") {
                        break;
                    }
                }
            }
            self.expect_op(")")?;
        }
        if self.eat_op("(") {
            if !self.is_op(")") {
                self.port_list(&mut m)?;
            }
            self.expect_op(")")?;
        }
        self.expect_op(";")?;
        loop {
            if self.eat_kw(end_kw) {
                break;
            }
            if matches!(self.tok(), Tok::Eof) {
                return self.error(format!("expected '{end_kw}'"));
            }
            let start = self.p;
            match self.item(&mut m.attrs) {
                Ok(mut v) => m.items.append(&mut v),
                Err(Fail) => self.recover_item(start),
            }
        }
        m.imports.append(&mut self.local_imports);
        m.modports.append(&mut self.modports);
        if self.eat_op(":") {
            let _ = self.ident();
        }
        Ok(m)
    }

    /// `Iface.modport name` or `Iface name` at a port: an interface (or
    /// user-type) port without a direction keyword.
    fn at_typed_port(&self) -> bool {
        matches!(self.tok(), Tok::Ident(t) if !is_keyword(t))
            && (matches!(self.tok_at(1), Tok::Ident(_))
                || (matches!(self.tok_at(1), Tok::Op("."))
                    && matches!(self.tok_at(2), Tok::Ident(_))
                    && matches!(self.tok_at(3), Tok::Ident(_))))
    }

    fn port_list(&mut self, m: &mut RtlModule) -> R<()> {
        let ansi = matches!(self.tok(), Tok::Ident(s) if ["input", "output", "inout"].contains(&s.as_str()))
            || self.at_typed_port();
        if !ansi {
            loop {
                if self.is_op(".") {
                    return self.unsupported(
                        "explicit port expression '.name(expr)' in the module header",
                    );
                }
                let n = self.ident()?;
                m.port_order.push(n);
                if !self.eat_op(",") {
                    return Ok(());
                }
            }
        }
        let mut dir = Dir::Input;
        let mut kind = VarKind::Wire;
        let mut signed = false;
        let mut range: Option<(Expr, Expr)> = None;
        let mut ty: Option<TypeSpec> = None;
        loop {
            while self.is_op("(") && matches!(self.tok_at(1), Tok::Op("*")) {
                self.attributes()?;
            }
            let loc = self.loc();
            if self.at_typed_port() {
                // interface port `bus_if.mp s` / `bus_if s` (resolved during lowering)
                let tl = self.loc();
                let mut tn = self.ident()?;
                if self.eat_op(".") {
                    tn = format!("{tn}.{}", self.ident()?);
                }
                dir = Dir::Inout;
                kind = VarKind::Wire;
                signed = false;
                range = None;
                ty = Some(TypeSpec::Named(tn, Vec::new(), tl));
            } else if let Some(d) = self.direction() {
                dir = d;
                kind = VarKind::Wire;
                signed = false;
                range = None;
                ty = None;
                if let Some(k) = self.var_kind() {
                    kind = k;
                }
                let user_type = matches!(self.tok(), Tok::Ident(t) if !is_keyword(t))
                    && matches!(self.tok_at(1), Tok::Ident(_) | Tok::Op("::"));
                if user_type || self.is_kw("enum") || self.is_kw("struct") {
                    ty = Some(self.type_spec()?);
                    kind = VarKind::Reg;
                } else {
                    if self.eat_kw("signed") {
                        signed = true;
                    }
                    self.eat_kw("unsigned");
                    if self.is_op("[") {
                        range = Some(self.range()?);
                    }
                    if self.is_op("[") {
                        let mut dims = vec![range.take().unwrap()];
                        while self.is_op("[") {
                            dims.push(self.range()?);
                        }
                        ty = Some(TypeSpec::Vector { signed, dims });
                    }
                }
            }
            let name = self.ident()?;
            let array = if self.is_op("[") {
                Some(self.udim()?)
            } else {
                None
            };
            m.port_order.push(name.clone());
            self.take_attrs(&name, &mut m.attrs);
            m.items.push(Item::Var(VarDecl {
                name,
                kind,
                dir: Some(dir),
                signed,
                range: range.clone(),
                array,
                init: None,
                ty: ty.clone(),
                loc,
            }));
            if !self.eat_op(",") {
                return Ok(());
            }
        }
    }

    fn take_attrs(&mut self, name: &str, out: &mut Vec<(String, String, String)>) {
        for (k, v) in self.attrs.drain(..) {
            out.push((name.to_string(), k, v));
        }
    }

    fn direction(&mut self) -> Option<Dir> {
        let d = match self.tok() {
            Tok::Ident(s) if s == "input" => Dir::Input,
            Tok::Ident(s) if s == "output" => Dir::Output,
            Tok::Ident(s) if s == "inout" => Dir::Inout,
            _ => return None,
        };
        self.bump();
        Some(d)
    }

    fn var_kind(&mut self) -> Option<VarKind> {
        let k = match self.tok() {
            Tok::Ident(s) => match s.as_str() {
                "wire" | "tri" | "wand" | "wor" | "tri0" | "tri1" | "uwire" => VarKind::Wire,
                "reg" | "logic" | "bit" | "var" => VarKind::Reg,
                "integer" | "int" => VarKind::Integer,
                _ => return None,
            },
            _ => return None,
        };
        self.bump();
        // `var logic`, `wire logic`
        if matches!(self.tok(), Tok::Ident(s) if s == "logic" || s == "reg") {
            self.bump();
        }
        Some(k)
    }

    fn range(&mut self) -> R<(Expr, Expr)> {
        self.expect_op("[")?;
        let a = self.expr()?;
        self.expect_op(":")?;
        let b = self.expr()?;
        self.expect_op("]")?;
        Ok((a, b))
    }

    /// An unpacked dimension: `[lo:hi]`, or `[N]` meaning `[0:N-1]`
    /// (IEEE 1800-2017 §7.4.2).
    fn udim(&mut self) -> R<(Expr, Expr)> {
        self.expect_op("[")?;
        let a = self.expr()?;
        if self.eat_op(":") {
            let b = self.expr()?;
            self.expect_op("]")?;
            return Ok((a, b));
        }
        self.expect_op("]")?;
        let l = *a.loc();
        Ok((
            num(0, &l),
            Expr::Binary("-", Box::new(a), Box::new(num(1, &l)), l),
        ))
    }

    fn param_one(&mut self, local: bool) -> R<ParamDecl> {
        // [type] [signed] [range] name [unpacked dim] = value
        let mut typed = false;
        for kw in [
            "integer", "int", "logic", "bit", "reg", "real", "string", "byte", "shortint",
            "longint", "time",
        ] {
            if self.eat_kw(kw) {
                typed = true;
                break;
            }
        }
        if !typed
            && matches!(self.tok(), Tok::Ident(t) if !is_keyword(t))
            && matches!(self.tok_at(1), Tok::Ident(_) | Tok::Op("::"))
        {
            // a typedef-typed parameter `my_t P = ...`: the width is not tracked
            self.bump();
            if self.eat_op("::") {
                self.ident()?;
            }
        }
        self.eat_kw("signed");
        self.eat_kw("unsigned");
        let range = if self.is_op("[") {
            let r = self.range()?;
            while self.is_op("[") {
                self.range()?;
            }
            Some(r)
        } else {
            None
        };
        let loc = self.loc();
        let name = self.ident()?;
        let array = if self.is_op("[") {
            Some(self.udim()?)
        } else {
            None
        };
        self.expect_op("=")?;
        let value = self.expr()?;
        Ok(ParamDecl {
            name,
            range,
            array,
            value,
            local,
            loc,
        })
    }

    // ------------------------------------------------------------ items
    fn item(&mut self, attrs: &mut Vec<(String, String, String)>) -> R<Vec<Item>> {
        let r = self.item_inner(attrs);
        // attributes on an item that is not a declaration apply to nothing
        self.attrs.clear();
        r
    }

    fn item_inner(&mut self, attrs: &mut Vec<(String, String, String)>) -> R<Vec<Item>> {
        while self.is_op("(") && matches!(self.tok_at(1), Tok::Op("*")) {
            self.attributes()?;
        }
        let loc = self.loc();
        if self.eat_op(";") {
            return Ok(vec![]);
        }
        if let Tok::Sys(n) = self.tok()
            && matches!(n.as_str(), "fatal" | "error" | "warning" | "info")
        {
            // elaboration system task (IEEE 1800-2017 §20.11)
            let e = self.primary()?;
            self.expect_op(";")?;
            let Expr::Call(name, args, _) = e else {
                return self.error("expected an elaboration task");
            };
            return Ok(vec![Item::ElabTask { name, args, loc }]);
        }
        let Tok::Ident(kw) = self.tok().clone() else {
            return self.error("expected a module item");
        };
        match kw.as_str() {
            "input" | "output" | "inout" => {
                let dir = self.direction().unwrap();
                let kind = self.var_kind().unwrap_or(VarKind::Wire);
                self.decl_list(kind, Some(dir), attrs)
            }
            "wire" | "tri" | "wand" | "wor" | "tri0" | "tri1" | "uwire" | "reg" | "logic"
            | "bit" | "var" | "integer" | "int" => {
                let kind = self.var_kind().unwrap();
                self.decl_list(kind, None, attrs)
            }
            "enum" | "struct" => {
                let ty = self.type_spec()?;
                self.decl_names(VarKind::Reg, None, false, None, Some(ty), attrs)
            }
            "typedef" => {
                self.bump();
                let ty = self.type_spec()?;
                let name = self.ident()?;
                self.expect_op(";")?;
                Ok(vec![Item::Typedef(name, ty, loc)])
            }
            "import" => {
                let mut v = self.import_list()?;
                self.local_imports.append(&mut v);
                Ok(vec![])
            }
            "modport" => {
                self.bump();
                loop {
                    let name = self.ident()?;
                    self.expect_op("(")?;
                    let mut sigs = Vec::new();
                    let mut d = Dir::Inout;
                    loop {
                        if let Some(nd) = self.direction() {
                            d = nd;
                        }
                        sigs.push((d, self.ident()?));
                        if !self.eat_op(",") {
                            break;
                        }
                    }
                    self.expect_op(")")?;
                    self.modports.push((name, sigs));
                    if !self.eat_op(",") {
                        break;
                    }
                }
                self.expect_op(";")?;
                Ok(vec![])
            }
            "supply0" | "supply1" => {
                self.bump();
                let v = if kw == "supply1" { b'1' } else { b'0' };
                let mut out = Vec::new();
                loop {
                    let l = self.loc();
                    let n = self.ident()?;
                    out.push(Item::Var(VarDecl {
                        name: n.clone(),
                        kind: VarKind::Wire,
                        dir: None,
                        signed: false,
                        range: None,
                        array: None,
                        init: None,
                        ty: None,
                        loc: l,
                    }));
                    out.push(Item::Assign(
                        Expr::Id(n, l),
                        Expr::Num {
                            bits: vec![v],
                            width: Some(1),
                            signed: false,
                            loc: l,
                        },
                        l,
                    ));
                    if !self.eat_op(",") {
                        break;
                    }
                }
                self.expect_op(";")?;
                Ok(out)
            }
            "genvar" => {
                self.bump();
                loop {
                    self.ident()?;
                    if !self.eat_op(",") {
                        break;
                    }
                }
                self.expect_op(";")?;
                Ok(vec![])
            }
            "parameter" | "localparam" => {
                self.bump();
                let local = kw == "localparam";
                let mut out = Vec::new();
                let first = self.param_one(local)?;
                out.push(Item::Param(first));
                while self.eat_op(",") {
                    let loc = self.loc();
                    let name = self.ident()?;
                    let array = if self.is_op("[") {
                        Some(self.udim()?)
                    } else {
                        None
                    };
                    self.expect_op("=")?;
                    let value = self.expr()?;
                    out.push(Item::Param(ParamDecl {
                        name,
                        range: None,
                        array,
                        value,
                        local,
                        loc,
                    }));
                }
                self.expect_op(";")?;
                Ok(out)
            }
            "assign" => {
                self.bump();
                self.skip_delay()?;
                let mut out = Vec::new();
                loop {
                    let l = self.loc();
                    let lhs = self.lvalue()?;
                    self.expect_op("=")?;
                    let rhs = self.expr()?;
                    out.push(Item::Assign(lhs, rhs, l));
                    if !self.eat_op(",") {
                        break;
                    }
                }
                self.expect_op(";")?;
                Ok(out)
            }
            "always" | "always_ff" | "always_comb" | "always_latch" => {
                self.bump();
                let kind = match kw.as_str() {
                    "always_ff" => AlwaysKind::Ff,
                    "always_comb" => AlwaysKind::Comb,
                    "always_latch" => AlwaysKind::Latch,
                    _ => AlwaysKind::Always,
                };
                let sens = if self.eat_op("@") {
                    self.sensitivity()?
                } else if kind == AlwaysKind::Always {
                    // a clock generator or other simulation process (F10)
                    let start = self.p;
                    self.skip_stmt(start);
                    self.left_out(&loc, "'always' block without an event control", "always");
                    return Ok(vec![]);
                } else {
                    Sens::Star
                };
                let body = self.stmt()?;
                Ok(vec![Item::Always(Always {
                    kind,
                    sens,
                    body,
                    loc,
                })])
            }
            "initial" | "final" => {
                self.bump();
                let start = self.p;
                self.skip_stmt(start);
                self.left_out(&loc, &format!("'{kw}' block"), &kw);
                Ok(vec![])
            }
            "generate" => {
                self.bump();
                let mut out = Vec::new();
                while !self.eat_kw("endgenerate") {
                    if matches!(self.tok(), Tok::Eof) {
                        return self.error("expected 'endgenerate'");
                    }
                    let start = self.p;
                    match self.item(attrs) {
                        Ok(mut v) => out.append(&mut v),
                        Err(Fail) => self.recover_item(start),
                    }
                }
                Ok(out)
            }
            "for" => self.gen_for(attrs).map(|i| vec![i]),
            "if" => self.gen_if(attrs).map(|i| vec![i]),
            "begin" => {
                let (label, items) = self.gen_block(attrs)?;
                Ok(vec![Item::GenBlock { label, items }])
            }
            "function" | "task" => self
                .function_item(kw == "task")
                .map(|f| vec![Item::Function(f)]),
            "defparam" => self.unsupported("defparam"),
            "case" => self.gen_case(attrs).map(|i| vec![i]),
            "specify" => {
                while !matches!(self.tok(), Tok::Eof) && !self.is_kw("endspecify") {
                    self.bump();
                }
                self.eat_kw("endspecify");
                Ok(vec![])
            }
            "interface" | "class" | "package" | "property" | "sequence" | "assert" | "assume"
            | "cover" => {
                if matches!(
                    kw.as_str(),
                    "assert" | "assume" | "cover" | "property" | "sequence"
                ) {
                    // verification constructs have no hardware: skip silently
                    let end = match kw.as_str() {
                        "property" => Some("endproperty"),
                        "sequence" => Some("endsequence"),
                        _ => None,
                    };
                    match end {
                        Some(e) => {
                            while !matches!(self.tok(), Tok::Eof) && !self.is_kw(e) {
                                self.bump();
                            }
                            self.eat_kw(e);
                        }
                        None => self.recover(),
                    }
                    return Ok(vec![]);
                }
                self.unsupported(&format!("SystemVerilog '{kw}'"))
            }
            _ if self.is_type_decl() => {
                let ty = self.type_spec()?;
                self.decl_names(VarKind::Reg, None, false, None, Some(ty), attrs)
            }
            _ => self
                .instance_list()
                .map(|v| v.into_iter().map(Item::Inst).collect()),
        }
    }

    fn skip_delay(&mut self) -> R<()> {
        if self.eat_op("#") {
            if self.eat_op("(") {
                let mut d = 1;
                while d > 0 {
                    match self.bump().tok {
                        Tok::Op("(") => d += 1,
                        Tok::Op(")") => d -= 1,
                        Tok::Eof => return self.error("unterminated delay"),
                        _ => {}
                    }
                }
            } else {
                self.bump();
            }
        }
        Ok(())
    }

    fn decl_list(
        &mut self,
        mut kind: VarKind,
        dir: Option<Dir>,
        attrs: &mut Vec<(String, String, String)>,
    ) -> R<Vec<Item>> {
        let signed = self.eat_kw("signed");
        let mut unsigned = self.eat_kw("unsigned");
        if dir.is_some()
            && let Some(k) = self.var_kind()
        {
            kind = k;
        }
        let signed = signed || self.eat_kw("signed");
        unsigned |= self.eat_kw("unsigned");
        // `int` / `integer` are signed unless declared `unsigned`
        let signed = signed || (kind == VarKind::Integer && !unsigned);
        let mut range = if self.is_op("[") {
            Some(self.range()?)
        } else if kind == VarKind::Integer {
            let l = self.loc();
            Some((num(31, &l), num(0, &l)))
        } else {
            None
        };
        // more packed dimensions: an SV packed array
        let mut ty = None;
        if self.is_op("[") && range.is_some() && kind != VarKind::Integer {
            let mut dims = vec![range.take().unwrap()];
            while self.is_op("[") {
                dims.push(self.range()?);
            }
            ty = Some(TypeSpec::Vector { signed, dims });
        }
        self.decl_names(kind, dir, signed, range, ty, attrs)
    }

    /// The declarator list after a data type: `a [lo:hi] = init, b, ... ;`
    fn decl_names(
        &mut self,
        kind: VarKind,
        dir: Option<Dir>,
        signed: bool,
        range: Option<(Expr, Expr)>,
        ty: Option<TypeSpec>,
        attrs: &mut Vec<(String, String, String)>,
    ) -> R<Vec<Item>> {
        let mut out = Vec::new();
        loop {
            let loc = self.loc();
            let name = self.ident()?;
            let array = if self.is_op("[") {
                Some(self.udim()?)
            } else {
                None
            };
            let init = if self.eat_op("=") {
                Some(self.expr()?)
            } else {
                None
            };
            self.take_attrs(&name, attrs);
            out.push(Item::Var(VarDecl {
                name,
                kind,
                dir,
                signed,
                range: range.clone(),
                array,
                init,
                ty: ty.clone(),
                loc,
            }));
            if !self.eat_op(",") {
                break;
            }
        }
        self.expect_op(";")?;
        Ok(out)
    }

    fn gen_block(
        &mut self,
        attrs: &mut Vec<(String, String, String)>,
    ) -> R<(Option<String>, Vec<Item>)> {
        self.expect_kw("begin")?;
        let label = if self.eat_op(":") {
            Some(self.ident()?)
        } else {
            None
        };
        let mut items = Vec::new();
        while !self.eat_kw("end") {
            if matches!(self.tok(), Tok::Eof) {
                return self.error("expected 'end'");
            }
            let start = self.p;
            match self.item(attrs) {
                Ok(mut v) => items.append(&mut v),
                Err(Fail) => self.recover_item(start),
            }
        }
        if self.eat_op(":") {
            let _ = self.ident();
        }
        Ok((label, items))
    }

    fn gen_body(
        &mut self,
        attrs: &mut Vec<(String, String, String)>,
    ) -> R<(Option<String>, Vec<Item>)> {
        if self.is_kw("begin") {
            self.gen_block(attrs)
        } else {
            Ok((None, self.item(attrs)?))
        }
    }

    fn gen_for(&mut self, attrs: &mut Vec<(String, String, String)>) -> R<Item> {
        let loc = self.loc();
        self.expect_kw("for")?;
        self.expect_op("(")?;
        self.loop_var_type()?;
        let var = self.ident()?;
        self.expect_op("=")?;
        let init = self.expr()?;
        self.expect_op(";")?;
        let cond = self.expr()?;
        self.expect_op(";")?;
        let v2 = self.ident()?;
        if v2 != var {
            return self.error(format!("generate loop must update '{var}'"));
        }
        let step = self.step_expr(&var)?;
        self.expect_op(")")?;
        let (label, items) = self.gen_body(attrs)?;
        Ok(Item::GenFor {
            var,
            init,
            cond,
            step,
            label,
            items,
            loc,
        })
    }

    /// Optional data type of a loop variable: `genvar`, `int [unsigned]`,
    /// `integer`, `bit [3:0]`, `logic` ... (the value is tracked exactly).
    fn loop_var_type(&mut self) -> R<()> {
        let typed = matches!(self.tok(), Tok::Ident(s) if matches!(
            s.as_str(),
            "genvar" | "int" | "integer" | "bit" | "logic" | "reg" | "byte" | "shortint" | "longint"
        ));
        if typed {
            self.bump();
            let _ = self.eat_kw("signed") || self.eat_kw("unsigned");
            while self.is_op("[") {
                self.range()?;
            }
        }
        Ok(())
    }

    /// Generate `case (sel) labels: item ... endcase` (IEEE 1800-2017 §27.5).
    fn gen_case(&mut self, attrs: &mut Vec<(String, String, String)>) -> R<Item> {
        let loc = self.loc();
        self.expect_kw("case")?;
        self.expect_op("(")?;
        let sel = self.expr()?;
        self.expect_op(")")?;
        let mut items = Vec::new();
        while !self.eat_kw("endcase") {
            if matches!(self.tok(), Tok::Eof) {
                return self.error("expected 'endcase'");
            }
            let mut labels = Vec::new();
            if self.eat_kw("default") {
                self.eat_op(":");
            } else {
                loop {
                    labels.push(self.expr()?);
                    if !self.eat_op(",") {
                        break;
                    }
                }
                self.expect_op(":")?;
            }
            let (label, its) = self.gen_body(attrs)?;
            items.push(GenCaseItem {
                labels,
                label,
                items: its,
            });
        }
        Ok(Item::GenCase { sel, items, loc })
    }

    /// After the loop variable: `= expr`, `++`, `--`, `+= e`, `-= e`. Returns the new-value expression.
    fn step_expr(&mut self, var: &str) -> R<Expr> {
        let l = self.loc();
        let id = Expr::Id(var.to_string(), l);
        if self.eat_op("=") {
            return self.expr();
        }
        if self.eat_op("++") {
            return Ok(Expr::Binary("+", Box::new(id), Box::new(num(1, &l)), l));
        }
        if self.eat_op("--") {
            return Ok(Expr::Binary("-", Box::new(id), Box::new(num(1, &l)), l));
        }
        for (op, bin) in [("+=", "+"), ("-=", "-"), ("*=", "*")] {
            if self.eat_op(op) {
                let e = self.expr()?;
                return Ok(Expr::Binary(bin, Box::new(id), Box::new(e), l));
            }
        }
        self.error("expected loop step")
    }

    fn gen_if(&mut self, attrs: &mut Vec<(String, String, String)>) -> R<Item> {
        let loc = self.loc();
        self.expect_kw("if")?;
        self.expect_op("(")?;
        let cond = self.expr()?;
        self.expect_op(")")?;
        let (label, then_items) = self.gen_body(attrs)?;
        let else_items = if self.eat_kw("else") {
            if self.is_kw("if") {
                vec![self.gen_if(attrs)?]
            } else {
                let (l2, items) = self.gen_body(attrs)?;
                vec![Item::GenBlock { label: l2, items }]
            }
        } else {
            Vec::new()
        };
        Ok(Item::GenIf {
            cond,
            then_items,
            else_items,
            label,
            loc,
        })
    }

    /// A function declaration. Syntax errors in it are kept in the function
    /// (`errors`) instead of the parse diagnostics: they are reported only if
    /// synthesizable code calls the function (F10).
    fn function_item(&mut self, is_task: bool) -> R<Function> {
        let d0 = self.diags.len();
        let p0 = self.p;
        self.func_name = None;
        let end_kw = if is_task { "endtask" } else { "endfunction" };
        let r = self.function(is_task);
        let mut errors = Vec::new();
        let mut keep = Vec::new();
        for d in self.diags.drain(d0..) {
            if d.severity == q3acdc_text::Severity::Error {
                errors.push(d);
            } else {
                keep.push(d);
            }
        }
        self.diags.extend(keep);
        // timing control in the body (`#`, `@`, `wait`): simulation only
        let timing = |t: &[Token]| {
            t.iter().any(|t| {
                matches!(&t.tok, Tok::Op("#" | "@"))
                    || matches!(&t.tok, Tok::Ident(s) if s == "wait")
            })
        };
        match r {
            Ok(mut f) => {
                f.errors = errors;
                f.timing = timing(&self.t[p0..self.p]);
                Ok(f)
            }
            Err(Fail) => {
                let Some((name, loc)) = self.func_name.take() else {
                    self.diags.extend(errors);
                    return Err(Fail);
                };
                while !matches!(self.tok(), Tok::Eof) && !self.is_kw(end_kw) {
                    if self.is_kw("endmodule") || self.is_kw("endpackage") {
                        self.diags.extend(errors);
                        return Err(Fail);
                    }
                    self.bump();
                }
                self.eat_kw(end_kw);
                if self.eat_op(":") {
                    let _ = self.ident();
                }
                Ok(Function {
                    name,
                    is_task,
                    timing: timing(&self.t[p0..self.p]),
                    range: None,
                    ty: None,
                    args: Vec::new(),
                    locals: Vec::new(),
                    body: Stmt::Null,
                    loc,
                    errors,
                    uses_string: false,
                })
            }
        }
    }

    /// At a data type keyword or a user type that starts a typed name?
    fn at_sv_type(&self) -> bool {
        match self.tok() {
            Tok::Ident(s) => {
                matches!(
                    s.as_str(),
                    "int"
                        | "integer"
                        | "byte"
                        | "shortint"
                        | "longint"
                        | "string"
                        | "enum"
                        | "struct"
                ) || (!is_keyword(s) && matches!(self.tok_at(1), Tok::Ident(_) | Tok::Op("::")))
            }
            _ => false,
        }
    }

    fn function(&mut self, is_task: bool) -> R<Function> {
        let loc = self.loc();
        let end_kw = if is_task { "endtask" } else { "endfunction" };
        self.expect_kw(if is_task { "task" } else { "function" })?;
        let _ = self.eat_kw("automatic") || self.eat_kw("static");
        let mut range = None;
        let mut ty = None;
        let mut uses_string = false;
        if is_task || self.eat_kw("void") {
        } else if self.is_kw("logic")
            || self.is_kw("reg")
            || self.is_kw("bit")
            || self.is_kw("signed")
            || self.is_kw("unsigned")
            || self.is_op("[")
        {
            let _ = self.eat_kw("logic") || self.eat_kw("reg") || self.eat_kw("bit");
            let signed = self.eat_kw("signed");
            self.eat_kw("unsigned");
            if self.is_op("[") {
                let r = self.range()?;
                if self.is_op("[") {
                    let mut dims = vec![r];
                    while self.is_op("[") {
                        dims.push(self.range()?);
                    }
                    ty = Some(TypeSpec::Vector { signed, dims });
                } else {
                    range = Some(r);
                }
            }
        } else if self.at_sv_type() {
            let t = self.type_spec()?;
            uses_string |= is_string(&t);
            ty = Some(t);
        }
        let name = self.ident()?;
        self.func_name = Some((name.clone(), loc));
        let mut args = Vec::new();
        let mut locals = Vec::new();
        if self.eat_op("(") {
            if !self.is_op(")") {
                let mut r: Option<(Expr, Expr)> = None;
                let mut t: Option<TypeSpec> = None;
                let mut signed = false;
                let mut dir = Dir::Input;
                loop {
                    let l = self.loc();
                    let mut given = false;
                    // `const ref` cannot be written: an input
                    let is_const = self.eat_kw("const");
                    let d = match self.tok() {
                        Tok::Ident(s) if s == "input" => Some(Dir::Input),
                        Tok::Ident(s) if s == "output" => Some(Dir::Output),
                        Tok::Ident(s) if s == "inout" || s == "ref" => {
                            Some(if is_const { Dir::Input } else { Dir::Inout })
                        }
                        _ => None,
                    };
                    if let Some(d) = d {
                        self.bump();
                        dir = d;
                        given = true;
                        r = None;
                        t = None;
                        signed = false;
                    }
                    if self.at_sv_type() && !matches!(self.tok_at(1), Tok::Op(",") | Tok::Op(")")) {
                        let ts = self.type_spec()?;
                        uses_string |= is_string(&ts);
                        t = Some(ts);
                        r = None;
                        signed = false;
                    } else if self.is_kw("logic")
                        || self.is_kw("reg")
                        || self.is_kw("bit")
                        || self.is_kw("wire")
                        || self.is_kw("var")
                        || self.is_kw("signed")
                        || self.is_kw("unsigned")
                        || self.is_op("[")
                    {
                        let _ = self.var_kind();
                        signed = self.eat_kw("signed");
                        self.eat_kw("unsigned");
                        t = None;
                        r = None;
                        if self.is_op("[") {
                            let r0 = self.range()?;
                            if self.is_op("[") {
                                let mut dims = vec![r0];
                                while self.is_op("[") {
                                    dims.push(self.range()?);
                                }
                                t = Some(TypeSpec::Vector { signed, dims });
                            } else {
                                r = Some(r0);
                            }
                        }
                    } else if given {
                        r = None;
                        t = None;
                    }
                    let n = self.ident()?;
                    if self.is_op("[") {
                        return self.unsupported("unpacked array function argument");
                    }
                    // default argument value
                    let init = if self.eat_op("=") {
                        Some(self.expr()?)
                    } else {
                        None
                    };
                    args.push(VarDecl {
                        name: n,
                        kind: VarKind::Reg,
                        dir: Some(dir),
                        signed,
                        range: r.clone(),
                        array: None,
                        init,
                        ty: t.clone(),
                        loc: l,
                    });
                    if !self.eat_op(",") {
                        break;
                    }
                }
            }
            self.expect_op(")")?;
        }
        self.expect_op(";")?;
        let mut body = Vec::new();
        loop {
            if self.eat_kw(end_kw) {
                break;
            }
            if matches!(self.tok(), Tok::Eof) {
                return self.error(format!("expected '{end_kw}'"));
            }
            let start = self.p;
            if self.is_kw("input") || self.is_kw("output") || self.is_kw("inout") {
                // Verilog-style argument declaration
                let dir = self.direction();
                let kind = self.var_kind().unwrap_or(VarKind::Reg);
                let mut sink = Vec::new();
                match self.decl_list(kind, dir, &mut sink) {
                    Ok(v) => args.extend(v.into_iter().filter_map(|it| match it {
                        Item::Var(v) => Some(v),
                        _ => None,
                    })),
                    Err(Fail) => {
                        self.skip_stmt(start);
                        if self.p == start {
                            return Err(Fail);
                        }
                    }
                }
                continue;
            }
            if self.at_block_decl() {
                match self.block_decl() {
                    Ok(v) => {
                        uses_string |= v.iter().any(|d| d.ty.as_ref().is_some_and(is_string));
                        locals.extend(v);
                    }
                    Err(Fail) => {
                        self.skip_stmt(start);
                        if self.p == start {
                            return Err(Fail);
                        }
                    }
                }
                continue;
            }
            body.push(self.stmt()?);
        }
        if self.eat_op(":") {
            let _ = self.ident();
        }
        Ok(Function {
            name,
            is_task,
            timing: false,
            range,
            ty,
            args,
            locals,
            body: Stmt::Block(None, body),
            loc,
            errors: Vec::new(),
            uses_string,
        })
    }

    /// At a block-local declaration (`logic [3:0] t;`, `int i;`, `my_t v;`)?
    fn at_block_decl(&self) -> bool {
        let Tok::Ident(s) = self.tok() else {
            return false;
        };
        if matches!(
            s.as_str(),
            "logic"
                | "reg"
                | "bit"
                | "int"
                | "integer"
                | "byte"
                | "shortint"
                | "longint"
                | "automatic"
                | "static"
                | "var"
                | "string"
                | "enum"
                | "struct"
                | "const"
        ) {
            return true;
        }
        if is_keyword(s) || STMT_KW.contains(&s.as_str()) {
            return false;
        }
        // user type: `T x`, `p::T x`, `T [3:0] x` (but not `r[0] = ...`)
        let mut k = 1;
        if matches!(self.tok_at(1), Tok::Op("::")) {
            if !matches!(self.tok_at(2), Tok::Ident(_)) {
                return false;
            }
            k = 3;
        }
        loop {
            match self.tok_at(k) {
                Tok::Op("[") => {
                    let mut depth = 0;
                    loop {
                        match self.tok_at(k) {
                            Tok::Op("[") => depth += 1,
                            Tok::Op("]") => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            Tok::Eof => return false,
                            _ => {}
                        }
                        k += 1;
                    }
                    k += 1;
                }
                Tok::Ident(n) => {
                    return !is_keyword(n)
                        && matches!(
                            self.tok_at(k + 1),
                            Tok::Op(";") | Tok::Op(",") | Tok::Op("=") | Tok::Op("[")
                        );
                }
                _ => return false,
            }
        }
    }

    /// A block-local declaration list.
    fn block_decl(&mut self) -> R<Vec<VarDecl>> {
        while self.eat_kw("automatic") || self.eat_kw("static") || self.eat_kw("const") {}
        let mut sink = Vec::new();
        let items = match self.var_kind() {
            Some(kind) => self.decl_list(kind, None, &mut sink)?,
            None => {
                let ty = self.type_spec()?;
                self.decl_names(VarKind::Reg, None, false, None, Some(ty), &mut sink)?
            }
        };
        Ok(items
            .into_iter()
            .filter_map(|i| match i {
                Item::Var(v) => Some(v),
                _ => None,
            })
            .collect())
    }

    fn instance_list(&mut self) -> R<Vec<Inst>> {
        let loc = self.loc();
        let type_name = self.ident()?;
        let mut params = Vec::new();
        if self.eat_op("#") {
            if self.eat_op("(") {
                if !self.is_op(")") {
                    loop {
                        if self.eat_op(".") {
                            let n = self.ident()?;
                            self.expect_op("(")?;
                            let e = self.expr()?;
                            self.expect_op(")")?;
                            params.push((Some(n), e));
                        } else {
                            params.push((None, self.expr()?));
                        }
                        if !self.eat_op(",") {
                            break;
                        }
                    }
                }
                self.expect_op(")")?;
            } else {
                params.push((None, self.primary()?));
            }
        }
        let mut out = Vec::new();
        loop {
            let iloc = self.loc();
            let name = self.ident()?;
            let array = if self.is_op("[") {
                Some(self.udim()?)
            } else {
                None
            };
            self.expect_op("(")?;
            let mut conns = Vec::new();
            if !self.is_op(")") {
                loop {
                    let cl = self.loc();
                    if self.eat_op(".") {
                        if self.eat_op("*") {
                            return self.unsupported("'.*' implicit port connections");
                        }
                        let pin = self.ident()?;
                        if self.eat_op("(") {
                            let e = if self.is_op(")") {
                                None
                            } else {
                                Some(self.expr()?)
                            };
                            self.expect_op(")")?;
                            conns.push((Some(pin), e, cl));
                        } else {
                            // SV `.name` shorthand
                            conns.push((Some(pin.clone()), Some(Expr::Id(pin, cl)), cl));
                        }
                    } else if self.is_op(",") {
                        conns.push((None, None, cl));
                    } else {
                        let e = self.expr()?;
                        conns.push((None, Some(e), cl));
                    }
                    if !self.eat_op(",") {
                        break;
                    }
                }
            }
            self.expect_op(")")?;
            out.push(Inst {
                type_name: type_name.clone(),
                params: params.clone(),
                name,
                array,
                conns,
                loc: if out.is_empty() { loc } else { iloc },
            });
            if !self.eat_op(",") {
                break;
            }
        }
        self.expect_op(";")?;
        Ok(out)
    }

    fn sensitivity(&mut self) -> R<Sens> {
        if self.eat_op("*") {
            return Ok(Sens::Star);
        }
        self.expect_op("(")?;
        if self.eat_op("*") {
            self.expect_op(")")?;
            return Ok(Sens::Star);
        }
        let mut v = Vec::new();
        loop {
            let edge = if self.eat_kw("posedge") {
                Edge::Pos
            } else if self.eat_kw("negedge") {
                Edge::Neg
            } else {
                Edge::Any
            };
            let e = self.expr()?;
            v.push((edge, e));
            if !(self.eat_kw("or") || self.eat_op(",")) {
                break;
            }
        }
        self.expect_op(")")?;
        Ok(Sens::List(v))
    }

    // ------------------------------------------------------------ statements
    /// One statement. A statement that fails to parse is skipped to its end
    /// (its first error stays the only one) and reads as `Stmt::Null`, so the
    /// enclosing block goes on in procedural context (F11). Fails only when
    /// nothing could be skipped (at a terminator such as `endmodule`).
    fn stmt(&mut self) -> R<Stmt> {
        let start = self.p;
        match self.stmt_inner() {
            Ok(s) => Ok(s),
            Err(Fail) => {
                self.skip_stmt(start);
                if self.p == start {
                    Err(Fail)
                } else {
                    Ok(Stmt::Null)
                }
            }
        }
    }

    fn stmt_inner(&mut self) -> R<Stmt> {
        while self.is_op("(") && matches!(self.tok_at(1), Tok::Op("*")) {
            self.attributes()?;
            self.attrs.clear();
        }
        let loc = self.loc();
        if self.eat_op(";") {
            return Ok(Stmt::Null);
        }
        if self.is_op("#") {
            self.skip_delay()?;
            return self.stmt();
        }
        if self.is_op("@") {
            return self.unsupported("event control inside a procedural block");
        }
        if let Tok::Sys(_) = self.tok() {
            // system task: $display(...); etc.
            self.recover();
            return Ok(Stmt::Null);
        }
        let Tok::Ident(kw) = self.tok().clone() else {
            if self.is_op("{") {
                return self.assign_stmt();
            }
            return self.error("expected a statement");
        };
        match kw.as_str() {
            "begin" => {
                self.bump();
                let label = if self.eat_op(":") {
                    Some(self.ident()?)
                } else {
                    None
                };
                let mut v = Vec::new();
                while !self.eat_kw("end") {
                    if matches!(self.tok(), Tok::Eof) {
                        return self.error("expected 'end'");
                    }
                    if self.at_block_decl() {
                        // block-local variables (lowered as `<block>.<name>`)
                        let start = self.p;
                        match self.block_decl() {
                            Ok(ds) => v.extend(ds.into_iter().map(|d| Stmt::Decl(Box::new(d)))),
                            Err(Fail) => {
                                self.skip_stmt(start);
                                if self.p == start {
                                    return Err(Fail);
                                }
                            }
                        }
                        continue;
                    }
                    v.push(self.stmt()?);
                }
                if self.eat_op(":") {
                    let _ = self.ident();
                }
                Ok(Stmt::Block(label, v))
            }
            "unique" | "unique0" | "priority" => {
                self.bump();
                self.stmt()
            }
            "if" => {
                self.bump();
                self.expect_op("(")?;
                let c = self.expr()?;
                self.expect_op(")")?;
                let t = self.stmt()?;
                let e = if self.eat_kw("else") {
                    Some(Box::new(self.stmt()?))
                } else {
                    None
                };
                Ok(Stmt::If(c, Box::new(t), e))
            }
            "case" | "casez" | "casex" => {
                self.bump();
                let kind = match kw.as_str() {
                    "casez" => CaseKind::Casez,
                    "casex" => CaseKind::Casex,
                    _ => CaseKind::Case,
                };
                self.expect_op("(")?;
                let sel = self.expr()?;
                self.expect_op(")")?;
                if self.eat_kw("inside") {
                    return self.unsupported("case inside");
                }
                let mut items = Vec::new();
                while !self.eat_kw("endcase") {
                    if matches!(self.tok(), Tok::Eof) {
                        return self.error("expected 'endcase'");
                    }
                    let istart = self.p;
                    let mut labels = Vec::new();
                    if self.eat_kw("default") {
                        self.eat_op(":");
                    } else {
                        let r: R<()> = (|| {
                            loop {
                                labels.push(self.expr()?);
                                if !self.eat_op(",") {
                                    break;
                                }
                            }
                            self.expect_op(":")
                        })();
                        if r.is_err() {
                            // a bad item: skip it, the case goes on
                            self.skip_stmt(istart);
                            if self.p == istart {
                                return Err(Fail);
                            }
                            continue;
                        }
                    }
                    let body = self.stmt()?;
                    items.push(CaseItem { labels, body });
                }
                Ok(Stmt::Case(kind, sel, items, loc))
            }
            "for" => {
                self.bump();
                self.expect_op("(")?;
                self.loop_var_type()?;
                let init = self.assign_core(true)?;
                self.expect_op(";")?;
                let cond = self.expr()?;
                self.expect_op(";")?;
                let sl = self.loc();
                let var = self.ident()?;
                let step_e = self.step_expr(&var)?;
                let step = Stmt::Assign(true, Expr::Id(var, sl), step_e, sl);
                self.expect_op(")")?;
                let body = self.stmt()?;
                Ok(Stmt::For(
                    Box::new(init),
                    cond,
                    Box::new(step),
                    Box::new(body),
                    loc,
                ))
            }
            "return" => {
                self.bump();
                if self.eat_op(";") {
                    return Ok(Stmt::Return(None, loc));
                }
                let e = self.expr()?;
                self.expect_op(";")?;
                Ok(Stmt::Return(Some(e), loc))
            }
            "while" | "repeat" => {
                self.bump();
                self.expect_op("(")?;
                let c = self.expr()?;
                self.expect_op(")")?;
                let body = Box::new(self.stmt()?);
                Ok(if kw == "while" {
                    Stmt::While(c, body, loc)
                } else {
                    Stmt::Repeat(c, body, loc)
                })
            }
            "do" => {
                self.bump();
                let body = Box::new(self.stmt()?);
                self.expect_kw("while")?;
                self.expect_op("(")?;
                let c = self.expr()?;
                self.expect_op(")")?;
                self.expect_op(";")?;
                Ok(Stmt::DoWhile(body, c, loc))
            }
            "forever" => {
                self.bump();
                Ok(Stmt::Forever(Box::new(self.stmt()?), loc))
            }
            "break" | "continue" => {
                self.bump();
                self.expect_op(";")?;
                Ok(if kw == "break" {
                    Stmt::Break(loc)
                } else {
                    Stmt::Continue(loc)
                })
            }
            "void" if matches!(self.tok_at(1), Tok::Op("'")) => {
                // void'(f(x));
                self.bump();
                self.bump();
                self.expect_op("(")?;
                let e = self.expr()?;
                self.expect_op(")")?;
                self.expect_op(";")?;
                match e {
                    Expr::Call(n, a, _) => Ok(Stmt::Call(n, a, loc)),
                    _ => Ok(Stmt::Null),
                }
            }
            "fork" | "wait" | "disable" => self.unsupported(&format!("'{kw}' statement")),
            _ if !is_keyword(&kw) && self.at_call_stmt() => {
                let e = self.primary()?;
                self.expect_op(";")?;
                match e {
                    Expr::Call(n, a, _) => Ok(Stmt::Call(n, a, loc)),
                    Expr::Id(n, _) => Ok(Stmt::Call(n, Vec::new(), loc)),
                    _ => self.error("expected a task call"),
                }
            }
            _ => self.assign_stmt(),
        }
    }

    fn assign_stmt(&mut self) -> R<Stmt> {
        let s = self.assign_core(false)?;
        self.expect_op(";")?;
        Ok(s)
    }

    fn assign_core(&mut self, for_init: bool) -> R<Stmt> {
        let loc = self.loc();
        let lhs = self.lvalue()?;
        if self.eat_op("<=") {
            self.skip_delay()?;
            let rhs = self.expr()?;
            return Ok(Stmt::Assign(false, lhs, rhs, loc));
        }
        if self.eat_op("=") {
            self.skip_delay()?;
            let rhs = self.expr()?;
            return Ok(Stmt::Assign(true, lhs, rhs, loc));
        }
        if !for_init {
            for (op, bin) in [
                ("+=", "+"),
                ("-=", "-"),
                ("&=", "&"),
                ("|=", "|"),
                ("^=", "^"),
                ("<<=", "<<"),
                (">>=", ">>"),
            ] {
                if self.eat_op(op) {
                    let rhs = self.expr()?;
                    return Ok(Stmt::Assign(
                        true,
                        lhs.clone(),
                        Expr::Binary(bin, Box::new(lhs), Box::new(rhs), loc),
                        loc,
                    ));
                }
            }
            if self.eat_op("++") {
                return Ok(Stmt::Assign(
                    true,
                    lhs.clone(),
                    Expr::Binary("+", Box::new(lhs), Box::new(num(1, &loc)), loc),
                    loc,
                ));
            }
            if self.eat_op("--") {
                return Ok(Stmt::Assign(
                    true,
                    lhs.clone(),
                    Expr::Binary("-", Box::new(lhs), Box::new(num(1, &loc)), loc),
                    loc,
                ));
            }
        }
        self.error("expected '=' or '<='")
    }

    fn lvalue(&mut self) -> R<Expr> {
        if self.is_op("{") {
            let l = self.loc();
            self.bump();
            let mut v = Vec::new();
            loop {
                v.push(self.lvalue()?);
                if !self.eat_op(",") {
                    break;
                }
            }
            self.expect_op("}")?;
            return Ok(Expr::Concat(v, l));
        }
        let l = self.loc();
        let n = self.ident()?;
        self.postfix(Expr::Id(n, l))
    }

    fn postfix(&mut self, mut e: Expr) -> R<Expr> {
        while self.is_op("[") {
            let l = self.loc();
            self.bump();
            let a = self.expr()?;
            if self.eat_op(":") {
                let b = self.expr()?;
                self.expect_op("]")?;
                e = Expr::Range(Box::new(e), Box::new(a), Box::new(b), l);
            } else if self.eat_op("+:") {
                let w = self.expr()?;
                self.expect_op("]")?;
                e = Expr::Part(Box::new(e), Box::new(a), Box::new(w), true, l);
            } else if self.eat_op("-:") {
                let w = self.expr()?;
                self.expect_op("]")?;
                e = Expr::Part(Box::new(e), Box::new(a), Box::new(w), false, l);
            } else {
                self.expect_op("]")?;
                e = Expr::Index(Box::new(e), Box::new(a), l);
            }
        }
        if self.is_op(".") && matches!(self.tok_at(1), Tok::Ident(_)) {
            let l = self.loc();
            self.bump();
            let f = self.ident()?;
            // packed-struct member (resolved during lowering); may be indexed further
            return self.postfix(Expr::Member(Box::new(e), f, l));
        }
        Ok(e)
    }

    // ------------------------------------------------------------ expressions
    pub fn expr(&mut self) -> R<Expr> {
        let c = self.binary(0)?;
        if self.is_op("?") {
            let l = self.loc();
            self.bump();
            let a = self.expr()?;
            self.expect_op(":")?;
            let b = self.expr()?;
            return Ok(Expr::Ternary(Box::new(c), Box::new(a), Box::new(b), l));
        }
        Ok(c)
    }

    fn binary(&mut self, min_prec: u8) -> R<Expr> {
        let mut lhs = self.unary()?;
        loop {
            if self.is_kw("inside") && 7 >= min_prec {
                lhs = self.inside(lhs)?;
                continue;
            }
            let Tok::Op(op) = *self.tok() else { break };
            let Some(prec) = bin_prec(op) else { break };
            if op == "*" && matches!(self.tok_at(1), Tok::Op(")")) {
                // the end of an attribute `(* name = value *)`
                break;
            }
            if prec < min_prec {
                break;
            }
            let l = self.loc();
            self.bump();
            // ** is right-associative; others left
            let next = if op == "**" { prec } else { prec + 1 };
            let rhs = self.binary(next)?;
            let op = if op == "^~" { "~^" } else { op };
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs), l);
        }
        Ok(lhs)
    }

    /// `e inside {a, [lo:hi], ...}` as `(e == a) || (e >= lo && e <= hi) || ...`
    fn inside(&mut self, e: Expr) -> R<Expr> {
        let l = self.loc();
        self.bump(); // inside
        self.expect_op("{")?;
        let b = |x: Expr| Box::new(x);
        let mut acc: Option<Expr> = None;
        loop {
            let t = if self.eat_op("[") {
                let lo = self.expr()?;
                self.expect_op(":")?;
                let hi = self.expr()?;
                self.expect_op("]")?;
                Expr::Binary(
                    "&&",
                    b(Expr::Binary(">=", b(e.clone()), b(lo), l)),
                    b(Expr::Binary("<=", b(e.clone()), b(hi), l)),
                    l,
                )
            } else {
                let v = self.expr()?;
                Expr::Binary("==", b(e.clone()), b(v), l)
            };
            acc = Some(match acc {
                None => t,
                Some(a) => Expr::Binary("||", b(a), b(t), l),
            });
            if !self.eat_op(",") {
                break;
            }
        }
        self.expect_op("}")?;
        Ok(acc.unwrap())
    }

    fn unary(&mut self) -> R<Expr> {
        let l = self.loc();
        if let Tok::Op(op @ ("+" | "-" | "!" | "~" | "&" | "~&" | "|" | "~|" | "^" | "~^" | "^~")) =
            *self.tok()
        {
            self.bump();
            let e = self.unary()?;
            let op = if op == "^~" { "~^" } else { op };
            return Ok(Expr::Unary(op, Box::new(e), l));
        }
        self.primary()
    }

    fn primary(&mut self) -> R<Expr> {
        let l = self.loc();
        match self.tok().clone() {
            Tok::Dec(d) => {
                self.bump();
                if let Tok::Based(s, b, digits) = self.tok().clone() {
                    self.bump();
                    let w: u32 = d.parse().map_err(|_| Fail)?;
                    return Ok(based(&digits, b, Some(w), s, &l));
                }
                if self.is_op("'") && matches!(self.tok_at(1), Tok::Op("(")) {
                    // size cast N'(e)
                    self.bump();
                    self.bump();
                    let e = self.expr()?;
                    self.expect_op(")")?;
                    let v: i64 = d.parse().unwrap_or(0);
                    return Ok(Expr::Cast(Box::new(num(v, &l)), Box::new(e), l));
                }
                let v: u128 = d.parse().unwrap_or(0);
                let bits: Vec<u8> = (0..32)
                    .map(|i| if (v >> i) & 1 == 1 { b'1' } else { b'0' })
                    .collect();
                Ok(Expr::Num {
                    bits,
                    width: None,
                    signed: true,
                    loc: l,
                })
            }
            Tok::Based(s, b, digits) => {
                self.bump();
                Ok(based(&digits, b, None, s, &l))
            }
            Tok::Fill(c) => {
                self.bump();
                Ok(Expr::Fill(c as u8, l))
            }
            Tok::Str(s) => {
                self.bump();
                Ok(Expr::Str(s, l))
            }
            Tok::Sys(name) => {
                self.bump();
                let mut args = Vec::new();
                if self.eat_op("(") {
                    if !self.is_op(")") {
                        loop {
                            args.push(self.expr()?);
                            if !self.eat_op(",") {
                                break;
                            }
                        }
                    }
                    self.expect_op(")")?;
                }
                let call = Expr::Call(format!("${name}"), args, l);
                // `$bits(x)'(e)`: size cast by a constant function
                self.size_cast(call, l)
            }
            Tok::Ident(n)
                if (n == "signed" || n == "unsigned")
                    && matches!(self.tok_at(1), Tok::Op("'"))
                    && matches!(self.tok_at(2), Tok::Op("(")) =>
            {
                // signed'(e) / unsigned'(e)
                self.bump();
                self.bump();
                self.bump();
                let e = self.expr()?;
                self.expect_op(")")?;
                Ok(Expr::Call(format!("${n}"), vec![e], l))
            }
            Tok::Ident(n) if !is_keyword(&n) => {
                self.bump();
                let mut n = n;
                if self.is_op("::") && matches!(self.tok_at(1), Tok::Ident(_)) {
                    // package scope: kept as one name `pkg::name`
                    self.bump();
                    let m = self.ident()?;
                    n = format!("{n}::{m}");
                }
                if self.is_op("'") && matches!(self.tok_at(1), Tok::Op("(")) {
                    // size cast by a parameter: W'(e)
                    self.bump();
                    self.bump();
                    let e = self.expr()?;
                    self.expect_op(")")?;
                    return Ok(Expr::Cast(Box::new(Expr::Id(n, l)), Box::new(e), l));
                }
                if self.is_op("(") {
                    self.bump();
                    let mut args = Vec::new();
                    if !self.is_op(")") {
                        loop {
                            args.push(self.expr()?);
                            if !self.eat_op(",") {
                                break;
                            }
                        }
                    }
                    self.expect_op(")")?;
                    return Ok(Expr::Call(n, args, l));
                }
                self.postfix(Expr::Id(n, l))
            }
            Tok::Op("(") => {
                self.bump();
                let e = self.expr()?;
                // min:typ:max
                if self.eat_op(":") {
                    let _ = self.expr()?;
                    self.expect_op(":")?;
                    let _ = self.expr()?;
                }
                self.expect_op(")")?;
                if self.is_op("'") && matches!(self.tok_at(1), Tok::Op("(")) {
                    // `(W + 1)'(e)`: size cast by a constant expression
                    return self.size_cast(e, l);
                }
                self.postfix(e)
            }
            Tok::Op("{") => {
                self.bump();
                let first = self.expr()?;
                if self.is_op("{") {
                    // replication {n{a, b}}
                    self.bump();
                    let mut v = Vec::new();
                    loop {
                        v.push(self.expr()?);
                        if !self.eat_op(",") {
                            break;
                        }
                    }
                    self.expect_op("}")?;
                    self.expect_op("}")?;
                    let e = Expr::Repl(Box::new(first), v, l);
                    return self.postfix(e);
                }
                let mut v = vec![first];
                while self.eat_op(",") {
                    v.push(self.expr()?);
                }
                self.expect_op("}")?;
                self.postfix(Expr::Concat(v, l))
            }
            Tok::Op("'") if matches!(self.tok_at(1), Tok::Op("{")) => {
                self.bump();
                self.bump();
                self.pattern(l)
            }
            Tok::Op("'") => self.unsupported("cast"),
            _ => self.error("expected an expression"),
        }
    }
}

impl Parser {
    /// The rest of an assignment pattern after `'{` (IEEE 1800-2017 §10.9):
    /// positional items, `key: value` items (index, member, type or
    /// `default`), or a replication `N{a, b}`.
    fn pattern(&mut self, l: Loc) -> R<Expr> {
        let mut items = Vec::new();
        loop {
            if self.eat_kw("default") {
                self.expect_op(":")?;
                items.push((PatKey::Default, self.expr()?));
            } else if matches!(self.tok(), Tok::Ident(s) if matches!(s.as_str(),
                "int" | "integer" | "logic" | "bit" | "reg" | "byte" | "shortint" | "longint"))
            {
                let t = self.type_spec()?;
                self.expect_op(":")?;
                items.push((PatKey::Type(t), self.expr()?));
            } else {
                let e = self.expr()?;
                if items.is_empty() && self.is_op("{") {
                    // replication '{N{a, b}}
                    self.bump();
                    let mut v = Vec::new();
                    loop {
                        v.push((PatKey::Pos, self.expr()?));
                        if !self.eat_op(",") {
                            break;
                        }
                    }
                    self.expect_op("}")?;
                    self.expect_op("}")?;
                    return Ok(Expr::Pattern(
                        Box::new(Pattern {
                            items: v,
                            repl: Some(e),
                        }),
                        l,
                    ));
                }
                if self.eat_op(":") {
                    let key = match e {
                        Expr::Id(n, _) => PatKey::Name(n),
                        e => PatKey::Index(e),
                    };
                    items.push((key, self.expr()?));
                } else {
                    items.push((PatKey::Pos, e));
                }
            }
            if !self.eat_op(",") {
                break;
            }
        }
        self.expect_op("}")?;
        Ok(Expr::Pattern(Box::new(Pattern { items, repl: None }), l))
    }

    /// At a task call statement `t(...)`, `t;`, `p::t(...)`?
    fn at_call_stmt(&self) -> bool {
        match self.tok_at(1) {
            Tok::Op("(") | Tok::Op(";") => true,
            Tok::Op("::") => {
                matches!(self.tok_at(2), Tok::Ident(_))
                    && matches!(self.tok_at(3), Tok::Op("(") | Tok::Op(";"))
            }
            _ => false,
        }
    }

    /// `size'(e)` after a size expression, else the expression itself.
    fn size_cast(&mut self, size: Expr, l: Loc) -> R<Expr> {
        if self.is_op("'") && matches!(self.tok_at(1), Tok::Op("(")) {
            self.bump();
            self.bump();
            let e = self.expr()?;
            self.expect_op(")")?;
            return Ok(Expr::Cast(Box::new(size), Box::new(e), l));
        }
        Ok(size)
    }
}

fn is_string(t: &TypeSpec) -> bool {
    matches!(t, TypeSpec::Named(n, _, _) if n == "string")
}

fn bin_prec(op: &str) -> Option<u8> {
    Some(match op {
        "||" => 1,
        "&&" => 2,
        "|" | "~|" => 3,
        "^" | "~^" | "^~" => 4,
        "&" | "~&" => 5,
        "==" | "!=" | "===" | "!==" => 6,
        "<" | "<=" | ">" | ">=" => 7,
        "<<" | ">>" | "<<<" | ">>>" => 8,
        "+" | "-" => 9,
        "*" | "/" | "%" => 10,
        "**" => 11,
        _ => return None,
    })
}

pub fn num(v: i64, l: &Loc) -> Expr {
    let bits = (0..32)
        .map(|i| if (v >> i) & 1 == 1 { b'1' } else { b'0' })
        .collect();
    Expr::Num {
        bits,
        width: None,
        signed: true,
        loc: *l,
    }
}

/// Convert based digits to LSB-first 4-state bits, then size.
fn based(digits: &str, base: char, width: Option<u32>, signed: bool, l: &Loc) -> Expr {
    let mut bits: Vec<u8> = Vec::new();
    match base {
        'd' => {
            if digits.chars().all(|c| matches!(c, 'x' | 'z' | '?')) && !digits.is_empty() {
                let c = digits.chars().next().unwrap();
                bits = vec![if c == 'x' { b'x' } else { b'z' }; width.unwrap_or(32) as usize];
            } else {
                let mut v: u128 = 0;
                for c in digits.chars() {
                    if let Some(d) = c.to_digit(10) {
                        v = v.wrapping_mul(10).wrapping_add(d as u128);
                    }
                }
                let n = width.unwrap_or(32).max(1) as usize;
                bits = (0..n)
                    .map(|i| {
                        if i < 128 && (v >> i) & 1 == 1 {
                            b'1'
                        } else {
                            b'0'
                        }
                    })
                    .collect();
            }
        }
        _ => {
            let per = match base {
                'b' => 1,
                'o' => 3,
                _ => 4,
            };
            for c in digits.chars().rev() {
                match c {
                    'x' => bits.extend(std::iter::repeat_n(b'x', per)),
                    'z' | '?' => bits.extend(std::iter::repeat_n(b'z', per)),
                    _ => {
                        let v = c.to_digit(16).unwrap_or(0);
                        for i in 0..per {
                            bits.push(if (v >> i) & 1 == 1 { b'1' } else { b'0' });
                        }
                    }
                }
            }
        }
    }
    if bits.is_empty() {
        bits.push(b'0');
    }
    let n = width.unwrap_or_else(|| (bits.len() as u32).max(32)) as usize;
    let fill = match bits.last() {
        Some(b'x') => b'x',
        Some(b'z') => b'z',
        _ => b'0',
    };
    bits.resize(n.max(1), fill);
    Expr::Num {
        bits,
        width,
        signed,
        loc: *l,
    }
}

fn is_keyword(s: &str) -> bool {
    matches!(
        s,
        "module"
            | "endmodule"
            | "input"
            | "output"
            | "inout"
            | "wire"
            | "reg"
            | "logic"
            | "assign"
            | "always"
            | "always_ff"
            | "always_comb"
            | "always_latch"
            | "begin"
            | "end"
            | "if"
            | "else"
            | "case"
            | "casez"
            | "casex"
            | "endcase"
            | "default"
            | "for"
            | "posedge"
            | "negedge"
            | "or"
            | "parameter"
            | "localparam"
            | "generate"
            | "endgenerate"
            | "function"
            | "endfunction"
            | "initial"
            | "integer"
            | "genvar"
            | "signed"
            | "unsigned"
            | "inside"
            | "typedef"
            | "enum"
            | "struct"
            | "union"
            | "packed"
            | "import"
            | "package"
            | "endpackage"
            | "interface"
            | "endinterface"
            | "modport"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lex::lex_file;

    fn parse(src: &str) -> (RtlFile, Vec<Diag>) {
        let r = |_: &str, _: &str| None;
        let (t, mut d) = lex_file("t.v", src, &[], &r);
        let mut p = Parser::new(t);
        let f = p.parse_file();
        d.extend(p.diags);
        (f, d)
    }

    #[test]
    fn parses_rtl() {
        let (f, d) = parse(
            "module m #(parameter W = 8) (input wire clk, input rst_n, input [W-1:0] d, output reg [W-1:0] q);
               wire [W-1:0] n = ~d;
               always @(posedge clk or negedge rst_n)
                 if (!rst_n) q <= {W{1'b0}};
                 else if (d[0] && (d[3:1] == 3'b101)) q <= n;
               always @* begin case (d[1:0]) 2'd0: ; default: ; endcase end
               sub #(.N(2)) u_s (.a(d[0]), .y());
               genvar i;
               generate for (i = 0; i < W; i = i + 1) begin : g
                 assign n[i] = d[i] ^ q[i];
               end endgenerate
             endmodule",
        );
        assert!(d.is_empty(), "{d:?}");
        let m = &f.modules[0];
        assert_eq!(m.port_order, vec!["clk", "rst_n", "d", "q"]);
        assert!(m.items.iter().any(|i| matches!(i, Item::GenFor { .. })));
        assert!(
            m.items
                .iter()
                .any(|i| matches!(i, Item::Inst(x) if x.name == "u_s"))
        );
    }

    #[test]
    fn reports_line_and_column() {
        let (_, d) = parse("module m;\n  assign a = ;\nendmodule\n");
        assert_eq!(d[0].rule, "HDL-E01");
        assert_eq!((d[0].loc.line, d[0].loc.col), (2, 14));
    }
}
