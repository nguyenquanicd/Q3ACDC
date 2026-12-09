//! Recursive-descent parser for the structural netlist subset (spec §4.2).
//! Recovers at module-item level so that up to 100 errors per file are reported.

use crate::ast::*;
use crate::lexer::{Lexer, Tok, Token};
use q3acdc_base::intern::{Interner, Sym};
use q3acdc_text::{Diag, Loc};
use std::sync::Arc;

const MAX_ERRORS: usize = 101;

pub fn parse_netlist(file: &Arc<str>, src: &str) -> (SourceFile, Vec<Diag>) {
    let mut lx = Lexer::new(file, src);
    let (first, lex_err) = match lx.next_token() {
        Ok(t) => (t, None),
        Err(d) => (eof(), Some(d)),
    };
    let mut p = P {
        file: file.into(),
        lx,
        cur: first,
        nxt: None,
        lex_err,
        errs: Vec::new(),
        skip: false,
        skipped: 0,
    };
    let mut sf = SourceFile::default();
    while !p.at_eof() && p.errs.len() < MAX_ERRORS {
        match p.module() {
            Ok(mut m) => {
                m.shrink();
                sf.modules.push(m)
            }
            Err(d) => {
                p.errs.push(d);
                // skip to next `module`
                while !p.at_eof() && !p.is_kw("module") {
                    p.bump();
                }
            }
        }
    }
    // a lexical error anywhere rejects the whole file, as before parsing
    while p.lex_err.is_none() && !p.at_eof() {
        p.bump();
    }
    if let Some(d) = p.lex_err {
        return (SourceFile::default(), vec![d]);
    }
    (sf, p.errs)
}

/// Bytes per parallel parsing chunk: fixed, so the split never depends on
/// the thread count.
const PAR_CHUNK: usize = 1 << 20;

/// Where the text of a chunk comes from: the whole text in memory, or the
/// file read back by the raw offsets of the cuts (plus the end of the file).
enum Src<'s> {
    Mem(&'s str),
    File {
        rr: q3acdc_base::textfile::RangeReader,
        raw: Vec<u64>,
    },
}

impl Src<'_> {
    /// Text of chunk `k`; None when the file cannot be read back.
    fn chunk(&self, cuts: &[(usize, u32, u32)], k: usize) -> Option<std::borrow::Cow<'_, str>> {
        match self {
            Src::Mem(s) => {
                let st = cuts[k].0;
                let end = cuts.get(k + 1).map_or(s.len(), |c| c.0);
                Some(std::borrow::Cow::Borrowed(&s[st..end]))
            }
            Src::File { rr, raw } => rr
                .read(raw[k], raw[k + 1])
                .ok()
                .map(std::borrow::Cow::Owned),
        }
    }
}

/// Like `parse_netlist`, parsing a large file in chunks on up to `threads`
/// workers. Chunks start after statement-ending `;` tokens, so each holds
/// whole module items (and possibly module headers / `endmodule`); they are
/// merged in file order. Any lexical or syntax error, or a structure the
/// merge cannot place, falls back to the sequential parser, so diagnostics
/// are exactly those of `parse_netlist`.
pub fn parse_netlist_par(file: &Arc<str>, src: &str, threads: usize) -> (SourceFile, Vec<Diag>) {
    if threads <= 1 || src.len() < 4 * PAR_CHUNK {
        return parse_netlist(file, src);
    }
    let cuts = crate::lexer::statement_cuts(src, PAR_CHUNK);
    let n = cuts.len();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<Option<Vec<Frag>>>>> =
        (0..n).map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads.min(n) {
            s.spawn(|| {
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if k >= n {
                        break;
                    }
                    let (st, line, col) = cuts[k];
                    let end = cuts.get(k + 1).map_or(src.len(), |c| c.0);
                    let r = parse_chunk(file, &src[st..end], line, col, false);
                    *slots[k].lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                }
            });
        }
    });
    let mut all: Vec<Frag> = Vec::new();
    for slot in slots {
        let Some(Some(frags)) = slot.into_inner().unwrap_or_else(|e| e.into_inner()) else {
            return parse_netlist(file, src);
        };
        all.extend(frags);
    }
    let mut sf = SourceFile::default();
    let mut cur: Option<Module> = None;
    for k in 0..all.len() {
        let f = std::mem::replace(&mut all[k], Frag::End);
        {
            match f {
                Frag::Begin(mut m) => {
                    if cur.is_some() {
                        return parse_netlist(file, src);
                    }
                    // reserve the whole module once: growing by doubling
                    // would briefly hold the largest list twice
                    let (mut p, mut n, mut a, mut i) = (0, 0, 0, 0);
                    for g in &all[k + 1..] {
                        match g {
                            Frag::Items(it, _) => {
                                p += it.ports.len();
                                n += it.nets.len();
                                a += it.assigns.len();
                                i += it.instances.len();
                            }
                            _ => break,
                        }
                    }
                    m.ports.reserve_exact(p);
                    m.nets.reserve_exact(n);
                    m.assigns.reserve_exact(a);
                    m.instances.reserve_exact(i);
                    cur = Some(m);
                }
                Frag::Items(it, _) => {
                    let Some(c) = cur.as_mut() else {
                        return parse_netlist(file, src);
                    };
                    c.ports.extend(it.ports);
                    c.nets.extend(it.nets);
                    c.assigns.extend(it.assigns);
                    c.instances.extend(it.instances);
                }
                Frag::End => {
                    let Some(mut c) = cur.take() else {
                        return parse_netlist(file, src);
                    };
                    c.shrink();
                    sf.modules.push(c);
                }
            }
        }
    }
    if cur.is_some() {
        return parse_netlist(file, src);
    }
    (sf, Vec::new())
}

/// Parse chunks `ks` (indices into `cuts`) on up to `threads` workers;
/// results in the order of `ks`.
fn par_chunks(
    file: &Arc<str>,
    src: &Src,
    cuts: &[(usize, u32, u32)],
    ks: &[usize],
    threads: usize,
    skip: bool,
) -> Vec<Option<Vec<Frag>>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<Vec<Frag>>>> =
        (0..ks.len()).map(|_| std::sync::Mutex::new(None)).collect();
    let work = || {
        loop {
            let j = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if j >= ks.len() {
                break;
            }
            let k = ks[j];
            let (_, line, col) = cuts[k];
            let r = src
                .chunk(cuts, k)
                .and_then(|t| parse_chunk(file, &t, line, col, skip));
            *slots[j].lock().unwrap_or_else(|e| e.into_inner()) = r;
        }
    };
    if threads <= 1 || ks.len() <= 1 {
        work();
    } else {
        std::thread::scope(|s| {
            for _ in 0..threads.min(ks.len()) {
                s.spawn(work);
            }
        });
    }
    slots
        .into_iter()
        .map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner()))
        .collect()
}

/// The instances of the top module of a [`parse_netlist_stream`] parse,
/// delivered in source order, a window of chunks at a time.
pub struct TopStream<'s> {
    file: Arc<str>,
    src: Src<'s>,
    cuts: Vec<(usize, u32, u32)>,
    /// Chunks holding instances of the top, with the count each must give.
    chunks: Vec<(usize, usize)>,
    /// Whether the top module is open at the start of each chunk.
    in_top: Vec<bool>,
    /// Top instances of chunks already parsed in full (shared with other modules).
    pre: std::collections::HashMap<usize, Vec<Instance>>,
    pos: usize,
    threads: usize,
    failed: bool,
    total: usize,
    top: String,
}

impl TopStream<'_> {
    /// The number of instances the top module has.
    pub fn len(&self) -> usize {
        self.total
    }
    pub fn is_empty(&self) -> bool {
        self.total == 0
    }
    /// True when a chunk failed to parse on the second pass: the caller must
    /// discard what it built and use [`parse_netlist`] (which reports the error).
    pub fn failed(&self) -> bool {
        self.failed
    }
    /// The next instances of the top module, in source order; `None` at the
    /// end or on failure.
    pub fn next_batch(&mut self) -> Option<Vec<Instance>> {
        if self.failed || self.pos >= self.chunks.len() {
            return None;
        }
        let w = self.threads.max(1).min(self.chunks.len() - self.pos);
        let win: Vec<(usize, usize)> = self.chunks[self.pos..self.pos + w].to_vec();
        self.pos += w;
        let need: Vec<usize> = win
            .iter()
            .map(|c| c.0)
            .filter(|k| !self.pre.contains_key(k))
            .collect();
        let mut parsed = par_chunks(
            &self.file,
            &self.src,
            &self.cuts,
            &need,
            self.threads,
            false,
        )
        .into_iter();
        let mut per_chunk: Vec<Vec<Instance>> = Vec::with_capacity(win.len());
        for &(k, want) in &win {
            let got = match self.pre.remove(&k) {
                Some(v) => Some(v),
                None => parsed
                    .next()
                    .flatten()
                    .and_then(|frags| top_instances(frags, self.in_top[k], &self.top)),
            };
            match got {
                Some(v) if v.len() == want => per_chunk.push(v),
                _ => {
                    self.failed = true;
                    return None;
                }
            }
        }
        self.number_refs(&mut per_chunk);
        let mut out = Vec::with_capacity(per_chunk.iter().map(Vec::len).sum());
        for v in per_chunk {
            out.extend(v);
        }
        Some(out)
    }

    /// Give every reference of the window's instances its name id, local to
    /// the window (no table of every name is kept across windows). Each
    /// chunk numbers its names on its own thread; the chunks' names then
    /// join the window's numbering in chunk order, so ids follow the source
    /// order of first use, whatever the thread count.
    fn number_refs(&mut self, chunks: &mut [Vec<Instance>]) {
        let mut ids = Interner::default();
        let jobs: Vec<&mut Vec<Instance>> = chunks.iter_mut().collect();
        let local: Vec<Interner> = on_threads(jobs, self.threads, |insts| {
            let mut names = Interner::default();
            for_each_ref(insts, &mut |name, id| *id = names.intern(name).raw());
            names
        });
        let remap: Vec<Vec<u32>> = local
            .iter()
            .map(|names| {
                (0..names.len() as u32)
                    .map(|l| ids.intern(names.get(Sym::from_raw(l))).raw())
                    .collect()
            })
            .collect();
        let jobs: Vec<(&mut Vec<Instance>, &Vec<u32>)> = chunks.iter_mut().zip(&remap).collect();
        on_threads(jobs, self.threads, |(insts, map)| {
            for_each_ref(insts, &mut |_, id| *id = map[*id as usize]);
        });
    }
}

/// Visit every name reference in `insts`: its name and its id field.
fn for_each_ref(insts: &mut [Instance], f: &mut impl FnMut(&str, &mut u32)) {
    fn walk(e: &mut Expr, f: &mut impl FnMut(&str, &mut u32)) {
        match e {
            Expr::Ref { name, id, .. } => f(name, id),
            Expr::Const { .. } => {}
            Expr::Concat(v) => v.iter_mut().for_each(|e| walk(e, f)),
            Expr::Repl { expr, .. } => walk(expr, f),
        }
    }
    for i in insts {
        for c in &mut i.conns {
            if let Some(e) = &mut c.expr {
                walk(e, f);
            }
        }
    }
}

/// `f` over each job on up to `threads` threads (a contiguous run of jobs
/// per thread); results in job order.
fn on_threads<J: Send, R: Send>(jobs: Vec<J>, threads: usize, f: impl Fn(J) -> R + Sync) -> Vec<R> {
    let n = jobs.len();
    let t = threads.max(1).min(n.max(1));
    if t <= 1 {
        return jobs.into_iter().map(f).collect();
    }
    let per = n.div_ceil(t);
    let mut groups: Vec<Vec<J>> = Vec::new();
    let mut it = jobs.into_iter();
    loop {
        let g: Vec<J> = it.by_ref().take(per).collect();
        if g.is_empty() {
            break;
        }
        groups.push(g);
    }
    let f = &f;
    std::thread::scope(|s| {
        let hs: Vec<_> = groups
            .into_iter()
            .map(|g| s.spawn(move || g.into_iter().map(f).collect::<Vec<R>>()))
            .collect();
        hs.into_iter()
            .flat_map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    })
}

/// The instances that belong to the top in a chunk's fragments (`in_top`:
/// whether the top is open at the chunk's start). None if malformed.
fn top_instances(frags: Vec<Frag>, mut in_top: bool, top: &str) -> Option<Vec<Instance>> {
    let mut v = Vec::new();
    for f in frags {
        match f {
            Frag::Begin(m) => in_top = m.name == top,
            Frag::End => in_top = false,
            Frag::Items(it, _) if in_top => v.extend(it.instances),
            Frag::Items(..) => {}
        }
    }
    Some(v)
}

/// A two-pass parse for very large netlists that never holds all instances
/// of `top` at once: the first pass parses every chunk but only counts
/// instance statements; the returned `SourceFile` has every module complete
/// except that the top module has no instances, which the returned
/// [`TopStream`] then parses chunk by chunk for the elaborator to consume.
/// The results equal [`parse_netlist_par`]'s. Returns `None` whenever the
/// file is small, has an error, or a structure this cannot place: the caller
/// then uses the normal parse.
pub fn parse_netlist_stream<'s>(
    file: &Arc<str>,
    src: &'s str,
    threads: usize,
    top: &str,
) -> Option<(SourceFile, TopStream<'s>)> {
    if src.len() < 4 * PAR_CHUNK {
        return None;
    }
    let cuts = crate::lexer::statement_cuts(src, PAR_CHUNK);
    let all: Vec<usize> = (0..cuts.len()).collect();
    let src = Src::Mem(src);
    let first = par_chunks(file, &src, &cuts, &all, threads, true);
    stream_rest(file, src, cuts, first, threads, top)
}

/// [`parse_netlist_stream`] reading the file in pieces, so its text is never
/// held whole: the first pass scans and parses it a window of chunks at a
/// time; the second reads each chunk of the top back from the file. The
/// results equal `parse_netlist_stream` over [`q3acdc_base::os::read_text`]
/// of the file. `None` as there, and also when the file cannot be read: the
/// caller then reads it whole and parses it normally (which reports errors).
/// `on_piece` sees the normalised text in order, piece by piece (the first
/// pass reads it all unless it gives up early).
pub fn parse_netlist_stream_file(
    file: &Arc<str>,
    path: &std::path::Path,
    threads: usize,
    top: &str,
    on_piece: &mut dyn FnMut(&str),
) -> Option<(SourceFile, TopStream<'static>)> {
    use q3acdc_base::textfile::{RangeReader, TextPieces};
    let size = std::fs::metadata(path).ok()?.len();
    if size < 4 * PAR_CHUNK as u64 {
        return None;
    }
    let mut tp = TextPieces::open(path, 4 * PAR_CHUNK).ok()?;
    let mut sc = crate::lexer::CutScanner::new(PAR_CHUNK);
    let mut raw: Vec<u64> = vec![0];
    let mut first: Vec<Option<Vec<Frag>>> = Vec::new();
    // normalised text from the start of chunk `done` on
    let mut buf = String::new();
    let mut buf_start = 0usize;
    let mut done = 0usize;
    let mut window: Vec<(String, u32, u32)> = Vec::new();
    let t = threads.max(1);
    let flush = |window: &mut Vec<(String, u32, u32)>, first: &mut Vec<Option<Vec<Frag>>>| {
        let jobs = std::mem::take(window);
        first.extend(on_threads(jobs, t, |(text, line, col)| {
            parse_chunk(file, &text, line, col, true)
        }));
    };
    while let Some(pc) = tp.next_piece().ok()? {
        on_piece(&pc.text);
        buf.push_str(&pc.text);
        let before = sc.cuts().len();
        sc.feed(pc.text.as_bytes());
        for c in &sc.cuts()[before..] {
            // a new cut lies in this piece or at its very start
            raw.push(pc.raw_of(c.0 - pc.start as usize));
        }
        let cuts = sc.cuts();
        while done + 1 < cuts.len() {
            let (st, line, col) = cuts[done];
            let end = cuts[done + 1].0;
            window.push((buf[st - buf_start..end - buf_start].to_string(), line, col));
            done += 1;
            if window.len() >= t {
                flush(&mut window, &mut first);
            }
        }
        let keep = cuts[done].0;
        buf.drain(..keep - buf_start);
        buf_start = keep;
    }
    let cuts = sc.finish();
    let (st, line, col) = cuts[done];
    window.push((buf[st - buf_start..].to_string(), line, col));
    drop(buf);
    flush(&mut window, &mut first);
    raw.push(size);
    let src = Src::File {
        rr: RangeReader::open(path).ok()?,
        raw,
    };
    stream_rest(file, src, cuts, first, threads, top)
}

/// The rest of a two-pass parse once every chunk went through the first
/// (counting) pass.
fn stream_rest<'s>(
    file: &Arc<str>,
    src: Src<'s>,
    cuts: Vec<(usize, u32, u32)>,
    first: Vec<Option<Vec<Frag>>>,
    threads: usize,
    top: &str,
) -> Option<(SourceFile, TopStream<'s>)> {
    // which module is open at each chunk start; which chunks have instances
    let mut sf = SourceFile::default();
    let mut cur: Option<Module> = None;
    let mut in_top = vec![false; cuts.len()];
    let mut open_at: Vec<Option<String>> = vec![None; cuts.len()];
    let mut top_chunks: Vec<(usize, usize)> = Vec::new();
    // chunks with instances of other modules: parsed in full now
    let mut full: Vec<usize> = Vec::new();
    let mut tops = 0;
    for (k, frags) in first.into_iter().enumerate() {
        let frags = frags?;
        open_at[k] = cur.as_ref().map(|m| m.name.to_string());
        in_top[k] = open_at[k].as_deref() == Some(top);
        let mut n_top = 0;
        for f in frags {
            match f {
                Frag::Begin(m) => {
                    if cur.is_some() {
                        return None;
                    }
                    if m.name == top {
                        tops += 1;
                    }
                    cur = Some(m);
                }
                Frag::Items(it, skipped) => {
                    let c = cur.as_mut()?;
                    c.ports.extend(it.ports);
                    c.nets.extend(it.nets);
                    c.assigns.extend(it.assigns);
                    if skipped > 0 {
                        if c.name == top {
                            n_top += skipped;
                        } else if full.last() != Some(&k) {
                            full.push(k);
                        }
                    }
                }
                Frag::End => {
                    let mut c = cur.take()?;
                    c.shrink();
                    sf.modules.push(c);
                }
            }
        }
        if n_top > 0 {
            top_chunks.push((k, n_top));
        }
    }
    if cur.is_some() || tops != 1 {
        return None;
    }
    // instances are placed by module name: names must be unique
    let mut names: Vec<&str> = sf.modules.iter().map(|m| m.name.as_str()).collect();
    names.sort_unstable();
    if names.windows(2).any(|w| w[0] == w[1]) {
        return None;
    }
    // instances of the other modules, in source order
    let mut pre = std::collections::HashMap::new();
    let parsed = par_chunks(file, &src, &cuts, &full, threads, false);
    for (&k, frags) in full.iter().zip(parsed) {
        let mut topv = Vec::new();
        let mut name = open_at[k].take();
        for f in frags? {
            match f {
                Frag::Begin(m) => name = Some(m.name.to_string()),
                Frag::End => name = None,
                Frag::Items(it, _) => {
                    let n = name.as_deref()?;
                    if n == top {
                        topv.extend(it.instances);
                    } else {
                        let m = sf.modules.iter_mut().find(|m| m.name == n)?;
                        m.instances.extend(it.instances);
                    }
                }
            }
        }
        if top_chunks.iter().any(|c| c.0 == k) {
            pre.insert(k, topv);
        }
    }
    let total = top_chunks.iter().map(|c| c.1).sum();
    Some((
        sf,
        TopStream {
            file: file.clone(),
            src,
            cuts,
            chunks: top_chunks,
            in_top,
            pre,
            pos: 0,
            threads,
            failed: false,
            total,
            top: top.to_string(),
        },
    ))
}

enum Frag {
    Begin(Module),
    /// Module items, and the number of instance statements skipped.
    Items(Module, usize),
    End,
}

fn no_items() -> Module {
    Module {
        name: Default::default(),
        loc: Loc::none(),
        port_order: Vec::new(),
        ports: Vec::new(),
        nets: Vec::new(),
        assigns: Vec::new(),
        instances: Vec::new(),
    }
}

/// Parse one chunk into fragments; None on any error (the caller falls back).
/// With `skip`, instance statements are only counted (in `Frag::Items`).
fn parse_chunk(file: &Arc<str>, src: &str, line: u32, col: u32, skip: bool) -> Option<Vec<Frag>> {
    let mut lx = Lexer::new_at(file, src, line, col);
    let first = lx.next_token().ok()?;
    let mut p = P {
        file: file.into(),
        lx,
        cur: first,
        nxt: None,
        lex_err: None,
        errs: Vec::new(),
        skip,
        skipped: 0,
    };
    let mut out = Vec::new();
    let mut items = no_items();
    let flush = |items: &mut Module, skipped: &mut usize, out: &mut Vec<Frag>| {
        if !(items.ports.is_empty()
            && items.nets.is_empty()
            && items.assigns.is_empty()
            && items.instances.is_empty()
            && *skipped == 0)
        {
            out.push(Frag::Items(std::mem::replace(items, no_items()), *skipped));
        }
        *skipped = 0;
    };
    while !p.at_eof() {
        if p.is_kw("endmodule") {
            flush(&mut items, &mut p.skipped, &mut out);
            out.push(Frag::End);
            p.bump();
        } else if p.is_kw("module") {
            flush(&mut items, &mut p.skipped, &mut out);
            out.push(Frag::Begin(p.header().ok()?));
        } else {
            p.item(&mut items).ok()?;
        }
        if p.lex_err.is_some() {
            return None;
        }
    }
    if p.lex_err.is_some() {
        return None;
    }
    flush(&mut items, &mut p.skipped, &mut out);
    Some(out)
}

fn eof<'a>() -> Token<'a> {
    Token {
        tok: Tok::Eof,
        line: 0,
        col: 0,
    }
}

struct P<'a> {
    file: q3acdc_text::FileName,
    lx: Lexer<'a>,
    cur: Token<'a>,
    /// one token of lookahead, fetched on demand
    nxt: Option<Token<'a>>,
    lex_err: Option<Diag>,
    errs: Vec<Diag>,
    /// Skip instance statements (only count them): the declaration pass of
    /// [`parse_netlist_stream`].
    skip: bool,
    skipped: usize,
}

type R<T> = Result<T, Diag>;

impl<'a> P<'a> {
    fn fetch(&mut self) -> Token<'a> {
        if self.lex_err.is_some() {
            return eof();
        }
        match self.lx.next_token() {
            Ok(t) => t,
            Err(d) => {
                self.lex_err = Some(d);
                eof()
            }
        }
    }
    fn bump(&mut self) {
        self.cur = match self.nxt.take() {
            Some(t) => t,
            None => self.fetch(),
        };
    }
    /// The token after the current one.
    fn peek2(&mut self) -> Tok<'a> {
        if self.nxt.is_none() {
            self.nxt = Some(self.fetch());
        }
        self.nxt.map_or(Tok::Eof, |t| t.tok)
    }
    fn peek(&self) -> &Tok<'a> {
        &self.cur.tok
    }
    fn loc(&self) -> Loc {
        Loc::new(self.file, self.cur.line, self.cur.col)
    }
    fn at_eof(&self) -> bool {
        matches!(self.peek(), Tok::Eof)
    }
    fn is_kw(&self, k: &str) -> bool {
        matches!(self.peek(), Tok::Ident(s) if *s == k)
    }
    fn is_sym(&self, c: char) -> bool {
        matches!(self.peek(), Tok::Sym(s) if *s == c)
    }
    fn err<T>(&self, msg: impl Into<String>) -> R<T> {
        Err(Diag::error("NET-E01", self.loc(), msg))
    }
    fn expect_sym(&mut self, c: char) -> R<()> {
        if self.is_sym(c) {
            self.bump();
            Ok(())
        } else {
            self.err(format!("expected '{c}', found {}", self.describe()))
        }
    }
    fn expect_kw(&mut self, k: &str) -> R<()> {
        if self.is_kw(k) {
            self.bump();
            Ok(())
        } else {
            self.err(format!("expected '{k}', found {}", self.describe()))
        }
    }
    fn describe(&self) -> String {
        match self.peek() {
            Tok::Ident(s) => format!("'{s}'"),
            Tok::Num(s) => format!("number '{s}'"),
            Tok::Sym(c) => format!("'{c}'"),
            Tok::Eof => "end of file".into(),
        }
    }
    /// An identifier, borrowed from the source.
    fn ident(&mut self) -> R<&'a str> {
        match *self.peek() {
            Tok::Ident(s) if !is_reserved(s) => {
                self.bump();
                Ok(s)
            }
            _ => self.err(format!("expected identifier, found {}", self.describe())),
        }
    }
    fn int(&mut self) -> R<i64> {
        match *self.peek() {
            Tok::Num(s) if !s.contains('\'') => {
                self.bump();
                s.replace('_', "")
                    .parse::<i64>()
                    .or_else(|_| self.err("integer out of range"))
            }
            _ => self.err(format!("expected integer, found {}", self.describe())),
        }
    }
    fn dir(&mut self) -> Option<Dir> {
        let d = match self.peek() {
            Tok::Ident(s) if *s == "input" => Dir::Input,
            Tok::Ident(s) if *s == "output" => Dir::Output,
            Tok::Ident(s) if *s == "inout" => Dir::Inout,
            _ => return None,
        };
        self.bump();
        Some(d)
    }
    fn opt_range(&mut self) -> R<Option<Range>> {
        if !self.is_sym('[') {
            return Ok(None);
        }
        self.bump();
        let msb = self.int()?;
        self.expect_sym(':')?;
        let lsb = self.int()?;
        self.expect_sym(']')?;
        Ok(Some(Range { msb, lsb }))
    }
    fn skip_wire_kw(&mut self) {
        if self.is_kw("wire") {
            self.bump();
        }
    }

    /// `module name (ports);` — everything up to the first item.
    fn header(&mut self) -> R<Module> {
        let loc = self.loc();
        self.expect_kw("module")?;
        let name = self.ident()?;
        let mut m = Module {
            name: name.into(),
            loc,
            port_order: Vec::new(),
            ports: Vec::new(),
            nets: Vec::new(),
            assigns: Vec::new(),
            instances: Vec::new(),
        };
        if self.is_sym('(') {
            self.bump();
            if !self.is_sym(')') {
                loop {
                    let ploc = self.loc();
                    if let Some(d) = self.dir() {
                        self.skip_wire_kw();
                        let range = self.opt_range()?;
                        let pname = self.ident()?;
                        m.port_order.push(pname.to_string());
                        m.ports.push(PortDecl {
                            name: pname.into(),
                            dir: Some(d),
                            range,
                            loc: ploc,
                        });
                        // ANSI: subsequent bare names inherit direction
                        while self.is_sym(',')
                            && matches!(self.peek2(), Tok::Ident(s) if !is_dir(s))
                        {
                            self.bump();
                            let l2 = self.loc();
                            let n2 = self.ident()?;
                            m.port_order.push(n2.to_string());
                            m.ports.push(PortDecl {
                                name: n2.into(),
                                dir: Some(d),
                                range,
                                loc: l2,
                            });
                        }
                    } else {
                        let pname = self.ident()?;
                        m.port_order.push(pname.to_string());
                    }
                    if self.is_sym(',') {
                        self.bump();
                        continue;
                    }
                    break;
                }
            }
            self.expect_sym(')')?;
        }
        self.expect_sym(';')?;
        Ok(m)
    }

    fn module(&mut self) -> R<Module> {
        let mut m = self.header()?;
        loop {
            if self.is_kw("endmodule") {
                self.bump();
                break;
            }
            if self.at_eof() {
                return self.err("missing 'endmodule'");
            }
            if self.errs.len() >= MAX_ERRORS {
                return self.err("too many errors");
            }
            if let Err(d) = self.item(&mut m) {
                self.errs.push(d);
                while !self.at_eof() && !self.is_sym(';') && !self.is_kw("endmodule") {
                    self.bump();
                }
                if self.is_sym(';') {
                    self.bump();
                }
            }
        }
        Ok(m)
    }

    fn item(&mut self, m: &mut Module) -> R<()> {
        let loc = self.loc();
        if let Some(d) = self.dir() {
            self.skip_wire_kw();
            let range = self.opt_range()?;
            loop {
                let l = self.loc();
                let n = self.ident()?;
                m.ports.push(PortDecl {
                    name: n.into(),
                    dir: Some(d),
                    range,
                    loc: l,
                });
                if self.is_sym(',') {
                    self.bump();
                    continue;
                }
                break;
            }
            return self.expect_sym(';');
        }
        if self.is_kw("wire") || self.is_kw("tri") || self.is_kw("supply0") || self.is_kw("supply1")
        {
            let kw = match self.peek() {
                Tok::Ident(s) => s.to_string(),
                _ => unreachable!(),
            };
            if kw.starts_with("supply") {
                return self.err(format!(
                    "'{kw}' nets are not supported in P0; use q3_tie0/q3_tie1"
                ));
            }
            self.bump();
            let range = self.opt_range()?;
            loop {
                let l = self.loc();
                let n = self.ident()?;
                m.nets.push(NetDecl {
                    name: n.into(),
                    dir: None,
                    range,
                    loc: l,
                });
                if self.is_sym('=') {
                    return self.err("net declaration assignment is not supported; use 'assign'");
                }
                if self.is_sym(',') {
                    self.bump();
                    continue;
                }
                break;
            }
            return self.expect_sym(';');
        }
        if self.is_kw("assign") {
            self.bump();
            loop {
                let l = self.loc();
                let lhs = self.expr()?;
                self.expect_sym('=')?;
                let rhs = self.expr()?;
                m.assigns.push(Assign { lhs, rhs, loc: l });
                if self.is_sym(',') {
                    self.bump();
                    continue;
                }
                break;
            }
            if !self.is_sym(';') {
                return self.err(format!(
                    "only wire connections are allowed in 'assign' in P0 (found {})",
                    self.describe()
                ));
            }
            self.bump();
            return Ok(());
        }
        if let Tok::Ident(s) = self.peek()
            && is_reserved(s)
        {
            return self.err(format!("'{s}' is not supported in P0 structural netlists"));
        }
        // instance
        if self.skip {
            while !self.at_eof() && !self.is_sym(';') {
                self.bump();
            }
            self.expect_sym(';')?;
            self.skipped += 1;
            return Ok(());
        }
        let type_name = self.ident()?;
        let mut params = Vec::new();
        if self.is_sym('#') {
            self.bump();
            self.expect_sym('(')?;
            loop {
                self.expect_sym('.')?;
                let pn = self.ident()?;
                self.expect_sym('(')?;
                let v = self.int()?;
                self.expect_sym(')')?;
                params.push((pn.to_string(), v));
                if self.is_sym(',') {
                    self.bump();
                    continue;
                }
                break;
            }
            self.expect_sym(')')?;
        }
        let iloc = self.loc();
        let name = self.ident()?;
        let array = self.opt_range()?;
        self.expect_sym('(')?;
        let mut conns = Vec::new();
        if !self.is_sym(')') {
            loop {
                let cl = self.loc();
                if !self.is_sym('.') {
                    return self
                        .err("positional port connections are not supported in P0; use .PIN(net)");
                }
                self.bump();
                let pin = self.ident()?;
                self.expect_sym('(')?;
                let expr = if self.is_sym(')') {
                    None
                } else {
                    Some(self.expr()?)
                };
                self.expect_sym(')')?;
                conns.push(Conn {
                    pin: pin.into(),
                    expr,
                    loc: cl,
                });
                if self.is_sym(',') {
                    self.bump();
                    continue;
                }
                break;
            }
        }
        self.expect_sym(')')?;
        self.expect_sym(';')?;
        let _ = loc;
        conns.shrink_to_fit();
        m.instances.push(Instance {
            type_name: type_name.into(),
            name: name.into(),
            array,
            params,
            conns,
            loc: iloc,
        });
        Ok(())
    }

    fn expr(&mut self) -> R<Expr> {
        let loc = self.loc();
        if self.is_sym('{') {
            self.bump();
            // replication {N{...}}
            if let Tok::Num(s) = *self.peek()
                && !s.contains('\'')
                && matches!(self.peek2(), Tok::Sym('{'))
            {
                let n = self.int()? as usize;
                self.expect_sym('{')?;
                let inner = self.concat_body()?;
                self.expect_sym('}')?;
                self.expect_sym('}')?;
                return Ok(Expr::Repl {
                    count: n,
                    expr: Box::new(inner),
                });
            }
            let e = self.concat_body()?;
            self.expect_sym('}')?;
            return Ok(e);
        }
        if let Tok::Num(s) = *self.peek() {
            self.bump();
            return parse_const(s, loc);
        }
        let name = self.ident()?;
        let sel = if self.is_sym('[') {
            self.bump();
            let a = self.int()?;
            if self.is_sym(':') {
                self.bump();
                let b = self.int()?;
                self.expect_sym(']')?;
                Sel::Part(Range { msb: a, lsb: b })
            } else {
                self.expect_sym(']')?;
                Sel::Bit(a)
            }
        } else {
            Sel::None
        };
        Ok(Expr::Ref {
            name: name.into(),
            sel,
            loc,
            id: NO_ID,
        })
    }

    fn concat_body(&mut self) -> R<Expr> {
        let mut parts = vec![self.expr()?];
        while self.is_sym(',') {
            self.bump();
            parts.push(self.expr()?);
        }
        Ok(if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            Expr::Concat(parts)
        })
    }
}

fn is_dir(s: &str) -> bool {
    matches!(s, "input" | "output" | "inout")
}

fn is_reserved(s: &str) -> bool {
    matches!(
        s,
        "module"
            | "endmodule"
            | "input"
            | "output"
            | "inout"
            | "wire"
            | "assign"
            | "reg"
            | "always"
            | "always_ff"
            | "always_comb"
            | "initial"
            | "begin"
            | "end"
            | "if"
            | "else"
            | "case"
            | "parameter"
            | "localparam"
            | "generate"
            | "function"
            | "task"
            | "logic"
    )
}

/// Parse a Verilog number into bits (MSB first). `x`/`z` give NET-E05.
pub fn parse_const(s: &str, loc: Loc) -> R<Expr> {
    let s = s.replace('_', "");
    let (width, rest) = match s.find('\'') {
        Some(p) => {
            let w = if p == 0 {
                32
            } else {
                s[..p]
                    .parse::<usize>()
                    .map_err(|_| Diag::error("NET-E01", loc, "bad width"))?
            };
            (w, Some(&s[p + 1..]))
        }
        None => (32, None),
    };
    if width == 0 || width > 4096 {
        return Err(Diag::error("NET-E01", loc, "constant width out of range"));
    }
    let mut bits_lsb: Vec<bool> = Vec::new();
    match rest {
        None => {
            let v: u64 = s
                .parse()
                .map_err(|_| Diag::error("NET-E01", loc, "bad number"))?;
            for i in 0..64 {
                bits_lsb.push((v >> i) & 1 == 1);
            }
        }
        Some(r) => {
            let r = r.trim_start_matches(['s', 'S']);
            let base = r.chars().next().unwrap_or('d').to_ascii_lowercase();
            let digits = &r[1..];
            if digits
                .chars()
                .any(|c| matches!(c, 'x' | 'X' | 'z' | 'Z' | '?'))
            {
                return Err(Diag::error(
                    "NET-E05",
                    loc,
                    format!("constant '{s}' contains x/z, not supported in P0"),
                ));
            }
            let per = match base {
                'b' => 1,
                'o' => 3,
                'h' => 4,
                _ => 0,
            };
            if per == 0 {
                let v: u128 = digits
                    .parse()
                    .map_err(|_| Diag::error("NET-E01", loc, "bad decimal"))?;
                for i in 0..128 {
                    bits_lsb.push((v >> i) & 1 == 1);
                }
            } else {
                for c in digits.chars().rev() {
                    let d = c
                        .to_digit(1 << per)
                        .ok_or_else(|| Diag::error("NET-E01", loc, format!("bad digit '{c}'")))?;
                    for k in 0..per {
                        bits_lsb.push((d >> k) & 1 == 1);
                    }
                }
            }
        }
    }
    bits_lsb.resize(width.max(bits_lsb.len()), false);
    bits_lsb.truncate(width);
    bits_lsb.reverse();
    Ok(Expr::Const {
        bits: bits_lsb,
        loc,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_basic() {
        let f: Arc<str> = Arc::from("t.v");
        let src = "module top(input clk, input [1:0] d, output q);\n wire n1; \\esc.name ;\n q3_dff u1 (.CK(clk), .D(d[0]), .Q(n1));\n assign q = n1;\nendmodule\n";
        let src = src.replace("\\esc.name ;", "wire \\esc.name ;");
        let (sf, errs) = parse_netlist(&f, &src);
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(sf.modules.len(), 1);
        let m = &sf.modules[0];
        assert_eq!(m.port_order, vec!["clk", "d", "q"]);
        assert_eq!(m.nets.len(), 2);
        assert_eq!(m.nets[1].name, "esc.name");
        assert_eq!(m.instances.len(), 1);
    }
    #[test]
    fn const_bits() {
        match parse_const("4'b0101", Loc::none()).unwrap() {
            Expr::Const { bits, .. } => assert_eq!(bits, vec![false, true, false, true]),
            _ => panic!(),
        }
        assert!(parse_const("2'bx1", Loc::none()).is_err());
    }
    #[test]
    fn error_location() {
        let f: Arc<str> = Arc::from("t.v");
        let (_, errs) = parse_netlist(&f, "module m;\n  q3_dff u1 (clk);\nendmodule\n");
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].loc.line, 2);
    }

    /// A > 4 MiB netlist with several modules, comments containing `;`,
    /// multi-line statements and escaped names parses to the same AST and
    /// diagnostics in parallel as sequentially, also when it has an error.
    #[test]
    fn stream_parse_matches_parallel() {
        let f: Arc<str> = Arc::from("big.v");
        // modules m0..m5; the top is m3, so modules come before and after it,
        // chunk boundaries fall inside each, and the top has chunks of its own
        let mut src = String::new();
        for m in 0..6 {
            src += &format!("module m{m}(input clk, input d, output q);\n  wire n0;\n");
            for i in 0..if m == 3 { 60_000 } else { 12_000 } {
                src += &format!(
                    "  wire n{};\n  q3_dff u{i} (.CK(clk), .D(n{i}), .Q(n{}));\n",
                    i + 1,
                    i + 1
                );
                if m == 3 && i % 5000 == 0 {
                    src += &format!("  m{} s{i} (.clk(clk), .d(n{i}), .q());\n", (i / 5000) % 3);
                }
            }
            src += "  assign q = n0;\nendmodule\n";
        }
        assert!(src.len() > 4 * PAR_CHUNK, "{}", src.len());
        let (want, e) = parse_netlist_par(&f, &src, 4);
        assert!(e.is_empty());
        for threads in [1, 3] {
            let (mut got, mut st) = parse_netlist_stream(&f, &src, threads, "m3").unwrap();
            assert_eq!(st.len(), 60_012);
            let mut insts = Vec::new();
            while let Some(mut b) = st.next_batch() {
                // ids: within a batch, equal names have equal ids, numbered
                // in order of first use
                let mut seen: std::collections::HashMap<String, usize> = Default::default();
                for_each_ref(&mut b, &mut |name, id| {
                    let next = seen.len();
                    let want = *seen.entry(name.to_string()).or_insert(next);
                    assert_eq!(*id as usize, want, "{name}");
                    *id = NO_ID;
                });
                insts.extend(b);
            }
            assert!(!st.failed());
            got.modules
                .iter_mut()
                .find(|m| m.name == "m3")
                .unwrap()
                .instances = insts;
            assert_eq!(format!("{want:?}"), format!("{got:?}"));
        }
        // no such top, two tops, or a small file: not streamed
        assert!(parse_netlist_stream(&f, &src, 2, "zz").is_none());
        let twice = format!("{src}module m3(); endmodule\n");
        assert!(parse_netlist_stream(&f, &twice, 2, "m3").is_none());
        assert!(parse_netlist_stream(&f, "module t(); endmodule", 2, "t").is_none());
        // an error in the declaration pass falls back at once
        let bad = src.replacen("wire n7000;", "wire n7000 n;", 1);
        assert!(parse_netlist_stream(&f, &bad, 2, "m0").is_none());
        // an error in an instance of another module is found before streaming
        let bad = src.replacen("q3_dff u7000 (", "q3_dff u7000 ((", 1);
        assert!(parse_netlist_stream(&f, &bad, 2, "m3").is_none());
        // one in an instance of the top only on the second pass
        let pos = src.find("module m3").unwrap();
        let bad = format!(
            "{}{}",
            &src[..pos],
            src[pos..].replacen("u30000 (", "u30000 ((", 1)
        );
        let (_, mut st) = parse_netlist_stream(&f, &bad, 2, "m3").unwrap();
        while st.next_batch().is_some() {}
        assert!(st.failed());
    }

    /// The file-backed stream gives what the in-memory stream gives over the
    /// file's normalised text, with LF or CRLF line ends and a BOM, and fails
    /// the same way on a second-pass error.
    #[test]
    fn file_stream_matches_memory_stream() {
        let f: Arc<str> = Arc::from("big.v");
        let mut src = String::new();
        for m in 0..4 {
            src += &format!("module m{m}(input clk, input d, output q);\n  wire n0; // a ; b\n");
            for i in 0..if m == 2 { 50_000 } else { 9_000 } {
                src += &format!(
                    "  wire n{};\n  /* c;\n */ q3_dff u{i} (.CK(clk), .D(n{i}), .Q(n{}));\n",
                    i + 1,
                    i + 1
                );
            }
            src += "  assign q = n0;\nendmodule\n";
        }
        let collect = |st: &mut TopStream| {
            let mut v = Vec::new();
            while let Some(b) = st.next_batch() {
                v.extend(b);
            }
            (format!("{v:?}"), st.failed())
        };
        let dir = std::env::temp_dir();
        for (k, bytes) in [
            src.clone().into_bytes(),
            format!("\u{feff}{}", src.replace('\n', "\r\n")).into_bytes(),
        ]
        .into_iter()
        .enumerate()
        {
            let path = dir.join(format!("q3acdc_fstream_{}_{k}.v", std::process::id()));
            std::fs::write(&path, &bytes).unwrap();
            let text = q3acdc_base::os::read_text(&path).unwrap();
            for threads in [1, 3] {
                let (want, mut ws) = parse_netlist_stream(&f, &text, threads, "m2").unwrap();
                let (got, mut gs) =
                    parse_netlist_stream_file(&f, &path, threads, "m2", &mut |_| {}).unwrap();
                assert_eq!(format!("{want:?}"), format!("{got:?}"));
                assert_eq!(ws.len(), gs.len());
                assert_eq!(collect(&mut ws), collect(&mut gs));
            }
            std::fs::remove_file(&path).ok();
        }
        // a second-pass error fails the stream
        let pos = src.find("module m2").unwrap();
        let bad = format!(
            "{}{}",
            &src[..pos],
            src[pos..].replacen("u30000 (", "u30000 ((", 1)
        );
        let path = dir.join(format!("q3acdc_fstream_{}_bad.v", std::process::id()));
        std::fs::write(&path, &bad).unwrap();
        let (_, mut st) = parse_netlist_stream_file(&f, &path, 2, "m2", &mut |_| {}).unwrap();
        assert!(collect(&mut st).1);
        std::fs::remove_file(&path).ok();
        // missing or small files are not streamed
        assert!(
            parse_netlist_stream_file(&f, &dir.join("q3acdc_no_such.v"), 2, "m2", &mut |_| {})
                .is_none()
        );
    }

    #[test]
    fn parallel_parse_matches_sequential() {
        let f: Arc<str> = Arc::from("big.v");
        let mut src = String::from("`timescale 1ns/1ps ; // ; in a directive line\n");
        for m in 0..6 {
            src += &format!("module m{m}(input clk, input d, output q);\n  wire n0;\n");
            for i in 0..12_000 {
                src += &format!(
                    "  wire n{};  // note; with a semicolon\n  /* block ;\n  comment */ q3_dff u{i} (\n    .CK(clk), .D(n{i}),\n    .Q(n{}));\n  wire \\esc;{i} ;\n",
                    i + 1,
                    i + 1
                );
            }
            src += "  assign q = n0;\nendmodule\n";
        }
        assert!(src.len() > 4 * PAR_CHUNK, "{}", src.len());
        let (a, ea) = parse_netlist(&f, &src);
        let (b, eb) = parse_netlist_par(&f, &src, 4);
        assert!(ea.is_empty(), "{ea:?}");
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
        assert_eq!(format!("{ea:?}"), format!("{eb:?}"));
        let bad = src.replacen("q3_dff u7000 (", "q3_dff u7000 ((", 1);
        let (a, ea) = parse_netlist(&f, &bad);
        let (b, eb) = parse_netlist_par(&f, &bad, 4);
        assert!(!ea.is_empty());
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
        assert_eq!(format!("{ea:?}"), format!("{eb:?}"));
    }
}
