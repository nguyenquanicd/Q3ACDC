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
                Some(self.range()?)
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

    fn param_one(&mut self, local: bool) -> R<ParamDecl> {
        // [type] [signed] [range] name = value
        for kw in ["integer", "int", "logic", "bit", "reg", "real", "string"] {
            if self.eat_kw(kw) {
                break;
            }
        }
        self.eat_kw("signed");
        self.eat_kw("unsigned");
        let range = if self.is_op("[") {
            Some(self.range()?)
        } else {
            None
        };
        let loc = self.loc();
        let name = self.ident()?;
        self.expect_op("=")?;
        let value = self.expr()?;
        Ok(ParamDecl {
            name,
            range,
            value,
            local,
            loc,
        })
    }

    // ------------------------------------------------------------ items
    fn item(&mut self, attrs: &mut Vec<(String, String, String)>) -> R<Vec<Item>> {
        while self.is_op("(") && matches!(self.tok_at(1), Tok::Op("*")) {
            self.attributes()?;
        }
        let loc = self.loc();
        if self.eat_op(";") {
            return Ok(vec![]);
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
                    self.expect_op("=")?;
                    let value = self.expr()?;
                    out.push(Item::Param(ParamDecl {
                        name,
                        range: None,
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
                    return self.unsupported("'always' without an event control");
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
                let _ = self.stmt();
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
            "function" => self.function().map(|f| vec![Item::Function(f)]),
            "task" => {
                self.unsupported::<()>("task").ok();
                while !matches!(self.tok(), Tok::Eof) && !self.is_kw("endtask") {
                    self.bump();
                }
                self.eat_kw("endtask");
                Err(Fail)
            }
            "defparam" => self.unsupported("defparam"),
            "case" => self.unsupported("generate case"),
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
        self.eat_kw("signed");
        let signed = matches!(self.t[self.p - 1].tok, Tok::Ident(ref s) if s == "signed");
        self.eat_kw("unsigned");
        if dir.is_some()
            && let Some(k) = self.var_kind()
        {
            kind = k;
        }
        let signed = signed || self.eat_kw("signed");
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
                Some(self.range()?)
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
                signed: signed || kind == VarKind::Integer,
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
        self.eat_kw("genvar");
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

    fn function(&mut self) -> R<Function> {
        let loc = self.loc();
        self.expect_kw("function")?;
        let _ = self.eat_kw("automatic") || self.eat_kw("static");
        for kw in ["integer", "int", "logic", "reg", "bit"] {
            if self.eat_kw(kw) {
                break;
            }
        }
        self.eat_kw("signed");
        let range = if self.is_op("[") {
            Some(self.range()?)
        } else {
            None
        };
        let name = self.ident()?;
        let mut inputs = Vec::new();
        let mut locals = Vec::new();
        if self.eat_op("(") {
            if !self.is_op(")") {
                let mut r: Option<(Expr, Expr)> = None;
                loop {
                    let l = self.loc();
                    if self.eat_kw("input") {
                        let _ = self.var_kind();
                        self.eat_kw("signed");
                        r = if self.is_op("[") {
                            Some(self.range()?)
                        } else {
                            None
                        };
                    }
                    let n = self.ident()?;
                    inputs.push(VarDecl {
                        name: n,
                        kind: VarKind::Reg,
                        dir: Some(Dir::Input),
                        signed: false,
                        range: r.clone(),
                        array: None,
                        init: None,
                        ty: None,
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
            if self.eat_kw("endfunction") {
                break;
            }
            if matches!(self.tok(), Tok::Eof) {
                return self.error("expected 'endfunction'");
            }
            let is_decl = matches!(self.tok(), Tok::Ident(s) if ["input", "reg", "integer", "logic", "int", "bit"].contains(&s.as_str()));
            if is_decl {
                let dir = self.direction();
                let kind = self.var_kind().unwrap_or(VarKind::Reg);
                let mut sink = Vec::new();
                for it in self.decl_list(kind, dir, &mut sink)? {
                    if let Item::Var(v) = it {
                        if dir.is_some() {
                            inputs.push(v)
                        } else {
                            locals.push(v)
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
            range,
            inputs,
            locals,
            body: Stmt::Block(None, body),
            loc,
        })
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
                Some(self.range()?)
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
    fn stmt(&mut self) -> R<Stmt> {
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
                    if matches!(self.tok(), Tok::Ident(s) if ["integer", "reg", "logic", "int", "bit"].contains(&s.as_str()))
                    {
                        return self.unsupported("declaration inside a procedural block");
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
                    let body = self.stmt()?;
                    items.push(CaseItem { labels, body });
                }
                Ok(Stmt::Case(kind, sel, items, loc))
            }
            "for" => {
                self.bump();
                self.expect_op("(")?;
                for kw in ["integer", "int", "genvar"] {
                    self.eat_kw(kw);
                }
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
            "while" | "repeat" | "forever" | "fork" | "wait" | "disable" | "return" | "break"
            | "continue" => self.unsupported(&format!("'{kw}' statement")),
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
                Ok(Expr::Call(format!("${name}"), args, l))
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
            Tok::Op("'") => self.unsupported("assignment pattern or cast"),
            _ => self.error("expected an expression"),
        }
    }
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
