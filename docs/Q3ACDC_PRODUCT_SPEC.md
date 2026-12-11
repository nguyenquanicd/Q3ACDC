# Q3ACDC — Product Specification

| Field | Value |
|---|---|
| Document | `docs/Q3ACDC_PRODUCT_SPEC.md` |
| Product | Q3ACDC 0.4.0: clock domain crossing (CDC) and reset domain crossing (RDC) checker |
| Author | VLSI Technology (VLSIT) |
| Date | 2026-12-12 (release 0.4.0) |
| Status | Describes the implementation as built at the end of roadmap P4 (all milestones complete) |
| Related | `README.md` (user overview), `docs/Q3ACDC_SPEC_P0.md` (P0 requirements), `docs/Q3ACDC_BRAINSTORM.md` (design rationale), `docs/P1_P3_RESULTS.md` (measurements) |

This document specifies Q3ACDC from the top down.
- **Product (§1–§3):** what the product is for, what goes in and what comes out.
- **Architecture (§4):** how the work is split into crates and pipeline stages.
- **Subsystems (§5–§12):** each subsystem's functions, and the techniques behind them, explained in depth.
- **Quality (§13–§14):** non-functional requirements and how quality is assured.
- **Commercial product (§15):** guidelines for running Q3ACDC as a commercial product.

Every statement describes the code as it is. Limits are stated where they exist.

---

## Contents

1. [Product definition](#1-product-definition)
2. [Users and use cases](#2-users-and-use-cases)
3. [External interfaces](#3-external-interfaces)
4. [Architecture (top-down)](#4-architecture-top-down)
5. [Input front ends](#5-input-front-ends)
6. [Structural IR and elaboration](#6-structural-ir-and-elaboration)
7. [Domain inference](#7-domain-inference)
8. [CDC engine](#8-cdc-engine)
9. [RDC, taint, reconvergence and MTBF](#9-rdc-taint-reconvergence-and-mtbf)
10. [Formal engine and certification](#10-formal-engine-and-certification)
11. [Hierarchy, IP abstraction and incremental analysis](#11-hierarchy-ip-abstraction-and-incremental-analysis)
12. [Reports, GUI and waivers](#12-reports-gui-and-waivers)
13. [Non-functional requirements](#13-non-functional-requirements)
14. [Verification of the tool itself](#14-verification-of-the-tool-itself)
15. [Guidelines for a commercial product](#15-guidelines-for-a-commercial-product)
16. [Limitations](#16-limitations)
17. [Glossary](#17-glossary)

---

## 1. Product definition

### 1.1 Problem

A signal that crosses from one clock domain into another asynchronous domain can be sampled while it is changing. The capturing flop can then go metastable. Unless the design contains a correct synchronizer, this produces wrong data, lost pulses, or buses that are captured incoherently. Reset networks have the same problem: an asynchronous reset deasserted near a clock edge, or a reset from one domain clearing logic in another, causes failures that simulation rarely shows and static timing analysis does not check.

CDC/RDC sign-off therefore needs a tool that does four things:
1. enumerates every crossing in the design;
2. decides for each crossing whether a correct synchronization scheme protects it;
3. explains each violation in terms of the designer's own RTL names;
4. gives evidence strong enough to sign a tapeout on.

### 1.2 Product statement

Q3ACDC is a standalone CDC/RDC checker.
- **Inputs:** RTL or gate-level netlists plus SDC constraints.
- **Analysis:**
  - computes the clock and reset domain of every sequential element;
  - finds every crossing and recognises its synchronizer;
  - checks the structure around it.
- **Formal checks:** where structure is not enough (glitch freedom of logic before a synchronizer, coherency of a bus synchronized bit by bit), it proves the property with its own SAT-based model checker. Each proof is certified with a DRAT certificate that an independent checker verifies.

### 1.3 Design principles (binding)

| # | Principle | Consequence |
|---|---|---|
| D1 | **100% Rust; the analysis core uses `std` only** | No third-party crates in the core. CI rejects any `source =` line in `Cargo.lock`. The GUI is a separate workspace because GPUI has dependencies. |
| D2 | **Names are never lost** | No pin, flop or net is optimized away. Aliases keep every name. Each finding cites RTL names and source locations. |
| D3 | **Determinism** | Reports are byte-identical for any thread count and on every platform. No timestamps. Hash maps are never iterated to produce output. |
| D4 | **Certified formal results** | Every formal "proven" verdict is re-checked by `q3acdc-check`, which shares no code with the solver. |
| D5 | **Conservative by default** | Unknown clock relations are asynchronous, unknown inputs are asynchronous, and unsupported SDC is an error in strict mode. A doubtful case is reported, not hidden. |
| D6 | **Standalone** | No dependency on any other tool at build or run time. All parsers, solvers and checkers are written in-house. |
| D7 | **Platforms** | Windows x86-64 and Linux x86-64 / arm64. |

---

## 2. Users and use cases

| User | Use case | Main features used |
|---|---|---|
| RTL designer | Check a block during development, fix crossings early | `check`, GUI crossing browser, source view, `--cache` |
| CDC sign-off engineer | Full-chip CDC/RDC sign-off with waivers and evidence | Strict mode, waivers with reasons, HTML/JSON reports, template certificates, `q3acdc-check` |
| IP provider | Deliver an IP with its CDC abstraction | `abstract`, `sva`, `ipxact` |
| SoC integrator | Integrate third-party IP without its RTL | `accellera` manifest entries, `ACC-*` integration rules |
| Methodology / CAD team | Integrate into CI and code review | Exit codes, SARIF, JSON schema, deterministic output |
| Verification engineer | Reproduce a bus-coherency failure | Counterexample witness (JSON and GUI waveform), SVA export |

---

## 3. External interfaces

### 3.1 Inputs

| Input | Format | Reader |
|---|---|---|
| Manifest | `*.q3acdc`, line-based (§3.2) | `q3acdc-app/src/manifest.rs` |
| RTL | Verilog-2005 synthesizable subset plus common SystemVerilog | `q3acdc-hdl` |
| Gate netlist | Structural Verilog with `q3_*` primitives or Liberty cells | `q3acdc-netlist` |
| Cell library | Liberty subset | `q3acdc-netlist/src/liberty.rs` |
| Timing constraints | SDC (Tcl subset) | `q3acdc-sdc` |
| CDC constraints, waivers | `q3_cdc_*` Tcl commands (`*.q3cdc`) | `q3acdc-sdc` |
| Block model | `q3acdc-model 1` text | `q3acdc-sir/src/blockmodel.rs` |
| IP abstraction | Accellera CDC/RDC 1.0 Tcl | `q3acdc-sdc/src/accellera.rs` |

### 3.2 Manifest

The first line is `q3acdc 1`. `top <name>` is required, and so is at least one `rtl` or `netlist` file. Paths are relative to the manifest. Comments start with `#`.

| Directive | Meaning |
|---|---|
| `rtl`, `netlist`, `liberty`, `sdc`, `cdc`, `model`, `accellera` `"path"` | Input files |
| `define NAME [VALUE]`, `incdir "dir"` | RTL preprocessor |
| `blackbox <module>` | Treat a module as a black box |
| `option <name> <value>` | See the table below |

| Option | Default | Range |
|---|---|---|
| `min_sync_stages` | 2 | 2–8 |
| `default_clock_relation` | asynchronous | asynchronous, synchronous |
| `sdc_mode` | strict | strict, lenient |
| `input_default_domain` | asynchronous | asynchronous, none |
| `max_findings_per_rule` | 10^9 | 1–10^9 (text report only) |
| `mtbf_tau_ps`, `mtbf_t0_ps` | 20, 100 | > 0 |
| `mtbf_toggle_rate` | 0.1 | (0, 1] |
| `mtbf_min_years` | 1000 | > 0 |
| `formal` | on | on, off |
| `formal_depth` | 8 | 1–64 |
| `formal_budget` | 20000 conflicts | ≥ 100 |
| `formal_certify` | on | on, off |

Every manifest error is reported as `INP-E01`.

### 3.3 Command line

`q3acdc <command> [args]`. Options may appear in any order.

| Command | Function |
|---|---|
| `check <manifest>` | Full analysis. `--json/--text/--html/--sarif <file\|->`, `--threads <n>` (0 = all), `--cache <dir>`, `--quiet` |
| `parse <manifest>` | Input checks only |
| `dump <manifest> --what clocks\|domains\|crossings\|sir [--json f]` | Internal views |
| `cone <manifest> --to <cell> [--max-cells n]` | Fan-in cone as JSON (default limit 2000 cells) |
| `model <manifest> --out <f>` | Block model of the top |
| `abstract <manifest> [--out f]` | Accellera CDC 1.0 abstraction of the top |
| `sva <ip.tcl> [--out f]` | Closed-box SVA integrity checkers |
| `ipxact <ip.tcl> [--out f]` | IP-XACT 1685-2022 with vendor extensions (draft namespace) |
| `templates [--out dir] [--max-stages n]` | Prove the synchronizer templates; optionally write CNF and DRAT files |
| `rules`, `version`, `help` | Catalog, version, usage |

`q3acdc-check <formula.cnf> <proof.drat>` prints `s VERIFIED` (exit 0) or `s NOT VERIFIED` (exit 1). Usage and I/O errors exit 2.

`q3acdc-gui <manifest | report.json> [--waivers f] [--tab name] [--select dest]` starts the GUI.

### 3.4 Exit codes of `check`

| Code | Condition |
|---|---|
| 0 | No unwaived error findings |
| 1 | An unwaived error from `CLK-`, `CDC-`, `RDC-` or `ACC-E2x` |
| 2 | An input error (`INP-`, `NET-`, `LIB-`, `SDC-`, `CON-`, `HDL-`, `MODEL-`, `ACC-E01…E19`), or a usage error |
| 3 | Internal error. A panic hook maps every panic to 3 |

### 3.5 Environment variables

| Variable | Effect |
|---|---|
| `Q3ACDC_TIMING` | Per-phase time, resident memory, peak memory and S-IR component sizes on stderr. Never written into reports |
| `Q3ACDC_STREAM_MIN` | Byte threshold for the streamed netlist path (default 4 MiB) |
| `Q3ACDC_SIGN_CMD`, `Q3ACDC_CERT_SHA1`, `Q3ACDC_TIMESTAMP`, `Q3ACDC_SIGNTOOL` | Packaging and signing |

### 3.6 Outputs

Text, JSON (`q3acdc-report` format version 1), HTML, SARIF 2.1.0, block models, Accellera Tcl, SVA, IP-XACT, cone JSON, and template certificate bundles. All are specified in §12.

---

## 4. Architecture (top-down)

### 4.1 Layers and crates

```mermaid
flowchart TB
    subgraph L5[Applications]
        APP[q3acdc-app<br/>CLI, manifest, pipeline, cache, templates]
        GUI[q3acdc-gui<br/>GPUI, separate workspace]
        CHK[q3acdc-check<br/>independent DRAT checker]
        BEN[q3acdc-bench<br/>design generator]
    end
    subgraph L4[Presentation]
        REP[q3acdc-report<br/>catalog, text/JSON/HTML/SARIF]
        VIEW[q3acdc-view<br/>GUI view models]
    end
    subgraph L3[Analysis]
        CDC[q3acdc-cdc<br/>crossings, schemes, taint, RDC, MTBF, IP]
        MC[q3acdc-mc<br/>glitch SAT, BMC, k-induction, PDR]
        SAT[q3acdc-sat<br/>CDCL + DRAT]
        DOM[q3acdc-domain<br/>clocks, constants, resets]
    end
    subgraph L2[Model]
        SIR[q3acdc-sir<br/>structural IR, elaboration, block models]
    end
    subgraph L1[Front ends]
        NET[q3acdc-netlist]
        HDL[q3acdc-hdl]
        SDC[q3acdc-sdc]
    end
    subgraph L0[Foundation]
        BASE[q3acdc-base]
        TEXT[q3acdc-text]
    end
    APP --> REP & CDC & MC & SIR & HDL & SDC
    GUI --> VIEW & APP
    VIEW --> TEXT
    CDC --> MC & DOM
    MC --> SAT & CHK & SIR & DOM
    DOM --> SIR & SDC
    SIR --> NET
    HDL --> NET
    NET --> BASE & TEXT
    SDC --> TEXT
```

**Dependency rules:**
- Foundation crates depend on nothing.
- `q3acdc-check` depends on nothing at run time; the solver is only a dev-dependency, used by its tests.
- Every layer depends only on the layers below it.
- The core workspace has 15 crates and no external dependencies.
- The release profile uses fat LTO, one codegen unit and `panic = abort`.

### 4.2 Pipeline

`run_with_cache` in `q3acdc-app/src/lib.rs` runs these stages in order:

| # | Stage | Parallelism |
|---|---|---|
| 1 | Read and parse the manifest. Warn about paths that differ only in letter case (`INP-W02`) | — |
| 2 | Read all input files. A lone netlist of 4 MiB or more in an RTL-free design is deferred for streaming | Files in parallel |
| 3 | Parse netlists, merged in manifest order. One large netlist is parsed in chunks | Chunks in parallel |
| 4 | Liberty, block models, Accellera abstractions. Accellera modules become black boxes with known pin directions | — |
| 5 | RTL: preprocess, parse, lower to `q3_*` modules | Files in parallel |
| 6 | Elaborate: streamed, consuming or normal mode | Producer/consumer in streamed mode |
| 7 | Constraints: SDC files, then `cdc` files. If `q3_cdc_sync_cell` is used, re-elaborate and re-run constraints | — |
| 8 | Free the AST and the netlist text | Background thread |
| 9 | Stop here for `parse`, or on any input error | — |
| 10 | Domain inference, then binding of IP abstractions | — |
| 11 | CDC phase 1 (bitsets), then phase 2 per destination | Destinations in parallel, merged in order |
| 12 | IP integration checks | — |
| 13 | RDC; reset-crossing receivers raise the taint | τ and σ on two threads |
| 14 | MTBF | — |
| 15 | Attach template certificates for the schemes used | Proven once per process |
| 16 | Formal bus-coherency check | Buses in parallel |
| 17 | Apply waivers, sort, de-duplicate, compute the exit code, write reports | — |

### 4.3 Concurrency model

All parallelism uses `std::thread::scope` workers that take fixed-size chunks (256 items) from an atomic counter.
- **`par_map` / `par_map_with`:** results are placed by chunk start, so the output order equals the input order. Inputs under 64 items, or a single thread, run sequentially.
- **`par_map_sink`:** results go to a sink on the calling thread in input order, with a bounded look-ahead window (256 × threads × 8 items) and a condition variable. Memory therefore stays bounded, and a worker panic is propagated.
- **Determinism:** no result depends on scheduling. Ids are assigned in source order, chunk sizes are fixed, and every final list is sorted by a stable key.

---

## 5. Input front ends

### 5.1 Text handling and diagnostics (`q3acdc-text`, `q3acdc-base`)

- **Normalization.** Text is decoded as lossy UTF-8; the BOM is removed and CRLF becomes LF. `TextPieces` reads a file in 4 MiB pieces that always end after a newline, so a CRLF pair or a UTF-8 sequence is never split. Concatenated, the pieces equal the whole-file result exactly.
- **Diagnostics.** `Diag { rule, severity, objects, loc, message }`. It derives `Ord`, so lists sort deterministically. The display format is `RULE severity file:line:col: message`.
- **Locations.** `Loc` is 12 bytes: an interned `FileName` plus line and column. `PackedLoc` is 8 bytes. `LocTable` stores about 3 bytes per entry: blocks of 64 entries share a base location, and each entry keeps a 16-bit line delta and an 8-bit column. Outliers go to a side table. Locations never enter fingerprints, so a pure formatting edit does not change ids.
- **Inline strings.** `IStr` is 24 bytes and stores names of up to 22 bytes inline. Almost no netlist name needs a heap allocation.
- **JSON.** Own writer with insertion-ordered keys and fixed escaping, plus a small parser for reading reports back.
- **Globs.** `*`, `?`, `[a-z]` and `[!x]`, used by SDC queries and waivers.

### 5.2 Structural netlist reader (`q3acdc-netlist`)

**Language.**
- `module` headers, ANSI or non-ANSI.
- `input`/`output`/`inout` declarations, and `wire`/`tri`.
- `assign` with references, selects, constants, concatenation and replication.
- Instances with integer parameters, instance arrays and named connections.
- Only four directives are accepted (`timescale`, `celldefine`, `endcelldefine`, `default_nettype`).

**Rejected.** Behavioural keywords, positional connections, operators in `assign`, `supply0/1`, and constants containing x or z (`NET-E05`).

**Primitive library (`q3_*`).**
- Tie cells, buffers and inverters.
- 2–4-input AND and OR; 2-input XOR, NAND, NOR and XNOR.
- `q3_mux2` and `q3_clkmux2`.
- All 16 flop variants `q3_dff[n][r][s][e]` (negative edge, reset, set, enable).
- Latches, the clock gate `q3_icg`, and the N-stage synchronizer `q3_syncn`.

**Technique: zero-copy streaming lexer.**
- Tokens borrow `&str` slices from the source and are produced on demand.
- The parser keeps one token of look-ahead.
- No token array is ever built. For 1M cells such an array would hold about 23M tokens and some 740 MB.

**Technique: chunked parallel parsing.**
1. A file of 4 MiB or more is cut into chunks of about 1 MiB, just after a statement-ending `;`.
2. The cut finder `CutScanner` is a resumable state machine (Normal, Slash, LineComment, BlockComment, Escaped, Backtick, DirectiveLine). It skips a `;` that sits inside a comment, an escaped identifier or a directive line.
3. In the Normal state it jumps over runs of uninteresting bytes using a 256-entry lookup table, and it only emits a cut once the following byte exists.
4. Each chunk is parsed on its own thread into fragments (module begin, items, module end).
5. The fragments are merged in file order with exact memory reservations.

The chunk size is fixed, so the split never depends on the thread count. Any error or structural doubt falls back to the sequential parser, which keeps diagnostics byte-identical.

**Technique: two-pass streaming.** For very large netlists the whole instance list is never held in memory.
- **Pass 1** parses every chunk but only counts the top module's instance statements. Ports, nets, assigns and the other modules are complete after this pass.
- **Pass 2** re-reads the top module's chunks from disk a window at a time (`RangeReader` at recorded offsets). Each instance is handed to the elaborator and dropped once built.
- **Name ids** are interned per batch in source order, so ids never depend on thread scheduling.

**Liberty subset.**
- Groups: `library`, `cell` and `pin` (`direction`, `clock`, `function`).
- Sequential cells: `ff`/`ff_bank` (`clocked_on`, `next_state`, `clear`, `preset`) and `latch` (`enable`, `data_in`).
- Integrated clock-gating cells with pin roles.
- The `function` grammar: `!`, `'`, `&`, `*`, juxtaposition, `|`, `+`, `^`, parentheses and constants.
- Bus, bundle and statetable cells become black boxes (`LIB-W02`). For a duplicate cell the first definition is kept (`LIB-W03`).

### 5.3 RTL front end (`q3acdc-hdl`)

**Preprocessor**, built into the lexer:
- `` `define `` with arguments and defaults, `` `undef ``, and `` `ifdef ``/`` `ifndef ``/`` `elsif ``/`` `else ``/`` `endif ``;
- `` `include `` through a resolver: the current directory, then `incdir`, at most 64 deep;
- a recursion guard;
- tokens produced by a macro carry the location of the macro use.

**Parser.** Recursive descent with precedence climbing for expressions. Supported:
- `module`, `interface` with `modport`, `package`, `import` and attributes;
- ANSI and non-ANSI ports;
- net and variable kinds including `logic` and `bit`;
- `parameter`, `localparam` and `typedef`;
- packed `enum` and `struct packed`, and multi-dimensional packed arrays;
- `assign`, `always`, `always_ff`, `always_comb` and `always_latch`;
- generate `for`/`if`/`case` and named blocks;
- `function` with `return` and `input`/`output`/`inout`/`ref` arguments (outputs are assigned back left to right after inline expansion), `task` without timing control, and declarations inside `begin…end` blocks and functions (lowered as `<label>.<name>`, or `$blk<line>.<name>` for an unnamed block);
- unpacked arrays with any number of dimensions (`[N]` = `[0:N-1]`, `[4][2]`): each word is a variable `m[i][j]`; a variable index builds a decoder over its own dimension; a partial index `m[i]` is a sub-array, used in whole-array assignments, patterns, array ports (connected word by word) and array arguments. At most 1,048,576 words per array;
- assignment patterns: positional, index keys, `default`, replication `'{N{…}}`, struct member names and type keys, with IEEE 1800-2017 §10.9 precedence; each element takes its slot's width; nested patterns for sub-arrays;
- `while`, `do…while`, `repeat`, `forever`, `break`, `continue`: unrolled like `for` when the condition is constant on every pass still in the loop (at most 65,536 passes); a signal-dependent condition is HDL-E05;
- size casts by any constant expression, such as `$bits(x)'(e)` and `(W+1)'(e)`;
- loop variables of any integer type, signed or unsigned;
- attributes with values, `(* a = "v" *)`;
- elaboration tasks `$fatal`/`$error` (HDL-E05), `$warning` (HDL-W09) and `$info` (HDL-I02) in taken generate branches;
- instances with named or positional connections, and instance arrays;
- `if`, `case`/`casez`/`casex` (with `unique`/`priority`) and `for`;
- blocking and non-blocking assignments, compound assignment, `++`/`--`;
- part selects `+:`/`-:`, `inside`, size casts, signed casts and `pkg::name`.

Verification constructs (`assert`, `property`, `specify`…) are skipped. Simulation-only processes (`initial`, `final`, `always` without an event control) are left out with HDL-W10, and functions that use `string` or have syntax errors are left out with HDL-W11 when synthesizable code never calls them; their errors are reported only if it does. After a bad statement the parser skips to the end of that statement and continues in the same block, so one root cause gives one error. The constructs listed in §16 are rejected with `HDL-E02`. Syntax errors (`HDL-E01`) are recovered at item level.

**Technique: lowering to gates with names kept.** `lower_design` turns RTL into `q3_*` netlist modules. The rules (L1–L8):
- **Parameters.** The top is lowered first, then every module with default parameters. A specialisation is named `name#(P=v,…)` and memoised.
- **Names.** Every declared signal keeps its name, and bus bits are `name[i]`. Each register bit becomes one flop instance named after the bit.
- **Generated nodes.** Logic is named `<owner>$g<k>` and nets `<owner>$n<k>`. The `$` marks a node as internal, so it is never reported as user logic.
- **Gates.** Gates are hash-consed per module, keyed by (op, inputs), and constants are folded.
- **Arithmetic** becomes real gates: ripple add and subtract, XOR-reduce comparisons, barrel shifters and shift-add multipliers. Division and modulo by a value that is not a power of two are approximated by a network in which every output bit depends on every input bit (`HDL-I01`). Such an approximation preserves dependencies, which is what CDC analysis needs.
- **Memories** are split into word variables, and reads become an equality-and-mux chain.
- **Combinational blocks.** A bit assigned on every path becomes an alias. A bit assigned conditionally becomes a latch (`HDL-W03`, unless the block is `always_latch`).
- **Sequential blocks:**
  - leading `if (rst) … else if (set) …` branches on edge signals become asynchronous reset and set;
  - exactly one remaining edge is the clock (otherwise `HDL-E05`);
  - a conditional load becomes the enable;
  - the flop type is chosen from the 16 variants;
  - a non-constant asynchronous load is modelled as a reset (`HDL-W02`).
- **Undeclared names** become implicit 1-bit wires (`HDL-W05`).

### 5.4 SDC and constraint interpreter (`q3acdc-sdc`)

**Tcl subset:**
- words in braces, quotes, `$var` and `[cmd]`, with backslash escapes;
- `set`, `unset`, `expr` (with `!`, `&&`, `||`), `if`, `foreach` (several variables), `for`, `while`, `break`, `continue`, `switch` (`-exact`, `-glob`, fall-through), `catch`, `eval`;
- `list`, `concat`, `llength`, `lindex`, `lrange`, `lappend`, `lsort`, `lsearch`, `join`, `split`, `incr`, `append`, `format`, `string` (match, equal, compare, map, length, range, index, first, last, case, trim, repeat, is, reverse, cat), arrays (`$a(key)`, `array set/get/names/exists/size/unset`);
- `regexp`/`regsub` on a std-only subset: literals, `.`, classes, `\d \w \s`, anchors, groups, alternation and bounded repetition (lazy forms too); no back references or look-around. Matching steps count against the command budget;
- `proc name {params} {body}` with default values `{p default}` and a last `args` parameter; each call has its own variable frame, and `return ?value?` ends it. Errors inside a proc body are located in the file and line that define them;
- `upvar ?level? other local …` (`#N` absolute, `N` frames up, default 1), `global name …`, `$::name`, `info exists`, `info procs`, `info commands`;
- `error message` raises a Tcl error reported as `SDC-E03` with the message, at the `error` command. Like every Tcl error (`SDC-E01`), it stops the current file, as `source` would; later files still run. Variables and procs carry over between files;
- a `proc` named after a built-in Tcl, SDC or `q3_cdc_*` command is refused with `SDC-W04` and the built-in stays in effect; redefining a user proc replaces it;
- `return` at file level ends the file quietly;
- nesting (braces, `[cmd]` and proc calls together) is limited to 200, and one run evaluates at most 20,000,000 commands; beyond either limit the file stops with `SDC-E01`.

**Object queries.** `get_ports/pins/nets/cells` go through the `ObjectDb` trait, which the S-IR implements; `get_clocks` matches defined clocks. Results are sorted and de-duplicated. In object names `*` and `?` are the only wildcards and brackets are literal: `d[0]` is bit 0 of bus `d` (never a scalar `d0`), `d[*]` every bit, and `d[hi:lo]` a range of bits; `\[` still escapes. A pattern that matches nothing gives `SDC-W01`, and a constraint command whose objects all match nothing has no effect and gives `SDC-E04` (strict) or `SDC-W05` (lenient).

**Collections.** `-filter` (attributes `name`, `full_name`, `direction`, `is_clock`, `ref_name`, `is_hierarchical`, `is_sequential`, `is_clock_pin`, `period`, `is_generated`, `object_class`, with `== != =~ !~ < <= > >= && || !`), `-of_objects`, `all_inputs`, `all_outputs` (`-clock`), `all_clocks`, `all_registers` (`-clock`, `-edge_triggered`), `foreach_in_collection`, `add_to_collection`, `remove_from_collection`, `filter_collection`, `get_object_name`, `sizeof_collection`, `get_attribute`. A collection is the list of encoded objects, in the order of the queries that built it.

**Commands with CDC meaning:**

| Command | Effect |
|---|---|
| `create_clock -period -name -waveform -add` | Primary clock. The period is stored in picoseconds, in the unit of `set_units -time` (ns by default) |
| `create_generated_clock -source -master_clock -divide_by -multiply_by -invert -combinational -add` | Derived clock, with an integer ratio |
| `set_clock_groups -asynchronous \| -logically_exclusive \| -physically_exclusive` | Clock relations |
| `set_case_analysis` | Constants for mode selection; `rising`/`falling` are read as 1/0 (`SDC-I02`) |
| `set_input_delay -clock` | Domain of an input port |
| `set_output_delay -clock`, `q3_cdc_output_domain` | Domain of an output port. A declared output port is a crossing destination: a source asynchronous to its clocks is `CDC-U01`. When at least one output is declared, an undeclared output driven from a clock domain gets `INP-W03` |
| `set_false_path`, `set_max_delay [-datapath_only]`, `set_min_delay`, `set_multicycle_path` | Timing exceptions (`-from/-to/-through`). A clock-to-clock false path declares the clocks asynchronous (`SDC-V07` if in one direction only). Exceptions never make a crossing safe; they are validated against the crossings (below) |
| `q3_cdc_static`, `q3_cdc_input_domain`, `q3_cdc_sync_cell`, `q3_cdc_min_sync_stages`, `q3_cdc_waive` | CDC constraints and waivers |
| `q3_cdc_fifo -memory <glob>` | Declares an asynchronous FIFO memory (matched against the register name). A pattern that matches no cross-domain memory read gives SDC-W01 |

Physical commands (loads, transitions, latency…) are accepted and reported with `SDC-I01` ("no effect on CDC").

**Constraint validation** runs when the SDC has at least one timing exception or asynchronous clock group. Paths run from a flop, latch, sync cell or input port through combinational logic to a data/enable/reset pin or a declared output port; matching uses per-net clock sets and staged closures, never path enumeration.

| Rule | Severity | Finding |
|---|---|---|
| `SDC-V01` | warning | Asynchronous crossing between SDC clocks not covered by a setup false path, a `-datapath_only` max delay or an asynchronous clock group |
| `SDC-V02` | warning | False path or setup multicycle path on a path whose clocks are the same or synchronous (not a crossing) |
| `SDC-V03` | error | Timing exception from a synchronizer stage to the next stage or to its loads |
| `SDC-V04` | warning | Gray bus, FIFO pointer or multi-bit data-hold bus with a bit not covered by an effective `-datapath_only` max delay |
| `SDC-V05` | warning | Setup multicycle on a data-hold crossing larger than the qualifier's synchronizer latency: STA would accept a data path longer than the data is held |
| `SDC-V06` | info | Exception that matches no path |
| `SDC-V07` | info | Clock-to-clock false path in one direction only | An unknown command is an error in strict mode (`SDC-E02`) and a warning in lenient mode (`SDC-W03`).

---

## 6. Structural IR and elaboration

### 6.1 Data model (`q3acdc-sir/src/model.rs`)

**Cell kinds.**
- `InPort`, `OutPort`.
- `Comb(op)`, where op is Tie0/1, Buf, Inv, And, Or, Xor, Nand, Nor, Xnor or Mux2.
- `Flop{neg}`, `Latch{active_low}`, `Icg`, `Sync{stages}`, `Blackbox`.

**Pin roles.** In, Sel, Out, Clk, D, En, Rst, Set, Q, Gate, Te, BbIn, BbOut. The driver roles are Out, Q and BbOut.

**Technique: compact storage.** The S-IR is about 75 bytes per cell (it was 400 bytes at the start of P1).

| Component | Representation |
|---|---|
| Cell record | 14 bytes, `#[repr(C, packed)]`: kind, name index, pin-layout index (bit 31 = internal flag), first pin |
| Pin layout | Interned per (cell type, pin names and roles), shared by every cell of the same type |
| Pins | One `u32` net id per pin. A pin's cell comes from a rank query over a bitset of first pins, about 0.2 bytes per pin |
| Names | One string arena with `u32` end offsets for cells, instances and nets. Aliases are a range in the arena |
| Nets | First driver, a one-bit-per-net multi-driver flag, loads in CSR form (`load_off`, `load_pins`) |
| Locations | `LocTable` (§5.1) |
| Name lookup | Built lazily (`OnceLock`) as open-addressed 8-byte slots of (hash tag, id). A run that never looks up a name pays nothing |
| SDC names | The `/`-separated SDC form, stored only where it differs from the internal `.` form |

### 6.2 Elaboration (`q3acdc-sir/src/elab.rs`)

**Modes.** `elaborate`, `elaborate_consuming` (instances are dropped as they are built) and `elaborate_streaming` (instances arrive in batches from the streaming parser). All three give the same result.

**Algorithm.**
1. **Instance types** are resolved in precedence order: `q3_*` primitive, block model, declared black box, module (recursively, with hierarchical prefixes), then Liberty cell.
2. **Liberty cells.** A cell matching `q3_cdc_sync_cell` becomes a `Sync` cell. Other Liberty cells are lowered: combinational functions become gates, and sequential cells become one Flop or Latch.
3. **Raw nets** are joined with union-find (path halving, union by size) for `assign` and port connections.
4. **Constants** become the shared nets `$const0` and `$const1`, each driven by an internal tie cell.
5. **Implicit nets** follow IEEE 1364: an undeclared name becomes a 1-bit wire. In the streamed top they sit in an open-addressed index keyed by their own raw names, so no name is stored twice.
6. **Finish:**
   - Black-box pin directions are resolved: an undeclared pin becomes an output when nothing else drives its net.
   - Canonical net ids are assigned in order of first appearance, so they are deterministic.
   - Each joined net gets a primary name: user names before generated names, then the shallowest in the hierarchy, then lexical order. The others become aliases.
   - Drivers, multi-driver flags and CSR load lists are computed. Loads are filled backwards, so pins come out in ascending order.
7. **Structural checks:**
   - multiple drivers (`NET-E03`, listing every driver);
   - undriven nets with loads (`NET-W01`);
   - flops whose output has no load (`NET-I01`; the flop is kept);
   - combinational loops (`NET-W02`, found with an iterative Tarjan SCC).

**Errors.** Duplicate modules and undeclared names (`NET-E01`), unknown top or type (`NET-E02`), width or pin mismatches (`NET-E04`), recursive hierarchy (`NET-E06`).

---

## 7. Domain inference

`q3acdc-domain` computes constants, clocks, clock relations, input domains and reset domains.

### 7.1 Constants

An SCCP-style worklist propagates a ternary value (0, 1, X).
- **Seeds:** tie cells and `set_case_analysis`.
- **Gates** use controlling values, so `and(0, X) = 0`. A mux with an unknown select gives `a` when `a == b`. A clock gate's output is 0 when both enable and test enable are 0.
- **Storage:** constants take 2 bits per net (`compact::Consts`).

### 7.2 Clock propagation

Each net carries a sorted set of (clock, inverted) pairs.
- Clocks propagate forward through combinational cells, and through clock gates only via their clock pin.
- Propagation stops at constant nets and at generated-clock targets.
- An inverter flips the flag. A mux with a constant select passes only the selected input.
- Logic other than buffers, inverters and muxes marks the clock as derived (`CLK-W02`).

**Clock order.**
1. Primary clocks.
2. Generated clocks, in definition order. The master is found by name or by the source pin. The ratio is the master's ratio × multiply ÷ divide, reduced by gcd, and the period is derived from the master's.
3. Inferred clocks. A sequential element with no clock is traced back through logic to its leaf sources, which become `inferred:<net>` clocks (`CLK-W05`). Inferred clocks are asynchronous to everything.

**Per element.** Each sequential element gets its set of (clock, effective edge). The checks are:
- no clock (`CLK-E01`);
- several clocks (`CLK-W03`);
- a clock reaching a D or enable pin (`CLK-W01`).

**Technique: compact clock sets.** Distinct clock sets are interned (`ClockSets`); an id is `u16`, widened to `u32` past 65,535 sets. During propagation only clock-network nets are stored, in a sparse map, so memory is proportional to the clock tree, not the design.

### 7.3 Clock relations

An N×N matrix gives each pair of clocks a relation and a reason:
- **Same** for a clock with itself;
- **Synchronous** when both clocks share a root;
- **Asynchronous** when either clock is inferred;
- otherwise the manifest's `default_clock_relation`.

`set_clock_groups` overrides the result: asynchronous groups give **Asynchronous**, and exclusive groups give **Exclusive**. A conflict between declarations gives `SDC-W02`, and the last one wins. Two clocks with the same root but different ratios are synchronous; data between them is reported as information (`CLK-I02`).

### 7.4 Input ports and resets

- **Input ports.** An input takes its domain from `q3_cdc_input_domain`, or failing that from `set_input_delay`. A port that carries a clock is a clock port. Otherwise `input_default_domain` decides, and the default is asynchronous.
- **Resets.** Reset and set pins are traced back through buffers and inverters to their source, with polarity (`RST-I01`). `q3_cdc_static` marks quasi-static nets.

---

## 8. CDC engine

`q3acdc-cdc/src/lib.rs` finds crossings, recognises synchronizers and assigns verdicts.

### 8.1 Phase 1: which destinations can be crossed?

**Technique: packed domain bitsets (`BitRows`).**
- Each net gets a bitset with one bit per clock, plus two extra bits: ASYNC (a source of unknown or asynchronous domain) and NODOM.
- Rows of up to 32 bits share a `u64` word, each in a power-of-two lane. With 8 clocks a row takes 16 bits, so 4 nets fit in one word.
- **Seeds** are the leaf sources:
  - a sequential element's clocks;
  - an input port's domain;
  - a black box, which counts as ASYNC unless an IP abstraction declares its clocks;
  - a quasi-static net, which is seeded as ASYNC.
- A worklist ORs rows forward through combinational cells. A mux with a constant select passes only the selected input.
- A destination survives the filter only if the row at its D or enable pin meets the mask of clocks that are asynchronous to it (or synchronous with a different ratio), plus ASYNC and NODOM.

Phase 1 is linear in design size and removes almost every destination before any cone is walked.

### 8.2 Phase 2: per-destination analysis

Phase 2 runs on each surviving destination, in parallel.
1. **Cone walk.** An iterative post-order DFS from D and enable stops at sequential elements, ports, black boxes and static nets. Marks record `HAS_X` (the net carries a crossing value). Per cone the walk also notes:
   - `logic`: a gate other than a buffer or inverter carries X;
   - `multi_x`: some gate has two or more X inputs, the Eichelberger ternary condition for a possible glitch.
2. **Technique: cone-sized marks.** `ConeMarks` is a per-thread open-addressed table of (net, epoch | flags). Starting a new cone only bumps the epoch; slots are cleared only when the epoch wraps. The table stays at most half full and doubles when needed. Memory follows the largest cone walked, not nets × threads.
3. **Glitch decision:**
   - A single source on a single path is glitch-free.
   - A single source on reconvergent paths goes to the SAT glitch check (§10.3).
   - Several sources merging is `CDC-M01`.
4. **Scheme recognition** (§8.3) and the scheme's checks (§8.4).
5. **Ordered merging.** Each destination's results are boxed only when they are not empty. They are merged in input order through `par_map_sink`. Names are interned during the merge, and final lists are sorted by stable keys.

### 8.3 Synchronizer recognition by tree automaton

**Technique: rule DSL compiled to a bottom-up tree automaton** (`scheme.rs`, `schemes.q3rules`).
- **The tree.** Each destination is viewed as a small labelled tree:
  - the node kind (FLOP, LATCH, SYNC, OTHER);
  - the enable state (ACTIVE or INACTIVE);
  - the D-input shape (MUX2, SIG or NONE), with the mux select kind (LIVE, CONST or NONE) and its inputs (SELF or SIG).

  Buffers are transparent.
- **Rules** are tree patterns with `@` bindings. They compile to a deterministic bottom-up automaton whose transition table is filled lazily. Results do not depend on the order in which the table was filled.
- **Matching.** The first rule that matches wins, and the bindings are collected top-down.
- **Built-in rules, in priority order:**
  1. `hold`: a flop with an active enable, or a recirculation mux whose select is live. This is the multi-cycle-path / handshake capture.
  2. `latch`.
  3. `lib_sync`: a declared library synchronizer cell.
  4. `nff`: a plain flop chain.
  5. `none`.
- **Templates.** Each rule can also emit its template as a gate netlist with free inputs, so it can be proven once (§10.5).
- **Testing.** A differential test compares the automaton with an older hand-written recognizer.

### 8.4 Scheme checks

| Scheme | Check | Findings |
|---|---|---|
| `nff` | Walk same-clock flops from Q to D through buffers and inverters. Inside the `min_sync_stages` window, fanout is S03 and an inverter is S04. An enable in the middle of the chain is U02. Fewer than 2 stages is U01, fewer than the minimum is S02 | `CDC-S01` (safe), S02, S03, S04, U01, U02 |
| `lib_sync` | Declared stage count against the minimum | S01 or S02 |
| `hold` | Walk back from the control signal, through destination-domain logic, to a same-domain flop chain (at most 6 flops) that ends at a recognised first stage fed from the source domain. Each leaf of the control is classified: a destination-domain flop, an input port or black-box output declared in the destination clock, or a source-domain register that is held like the data (only when the capture condition has an AND term that depends on the synchronized control and destination signals alone). Any other leaf rejects the capture, and the message names it. Using a first stage directly as the control is rejected as metastable | `CDC-S05` (safe, naming the synchronizer output), or U02 |
| memory read | A capture with two or more crossing sources whose D cone has a mux selected by destination-domain signals is a read, never a synchronizer stage. It is safe as an asynchronous FIFO when all sources are bits of one memory in one domain and Gray-coded pointers are recognised in both directions (write side intersecting the memory's write logic, read side intersecting the read selects), or when the memory is declared with `q3_cdc_fifo`. Full/empty logic is not verified; the template is recorded as assumed | `CDC-S07` (safe, scheme `fifo`), or U01 |
| `latch` | A latch receiver is unsafe | U02 |
| logic before the first stage | Glitch decision (§8.2) | `CDC-G01`, or `SAFE_COMB` when proven |
| several source domains | — | `CDC-M01` |
| quasi-static source | User assumption | `CDC-Q01` (`ASSUMED`) |

**Gray-code recognition.**
- Clean 2FF tails are grouped by (source vector, destination vector, source domain).
- A bus is Gray-coded when each bit's D is `X[i] ^ X[i+1]` and the MSB is `X[msb]`, for one source vector with a constant offset.
- A recognised bus gets `CDC-S06` and is excused from the reconvergence rule. It is still checked for coherency formally (§10.4).

**Divergence.** `CDC-D01` fires when one source is synchronized by two or more receivers in the same destination domain, which risks inconsistent copies.

### 8.5 Verdicts and grouping

| Verdict | Condition |
|---|---|
| `VIOLATION` | Any emitted rule other than S01 or S05 |
| `SAFE_COMB` | Safe, and the cone's glitch freedom has a checked SAT proof |
| `SAFE_STRUCT` | Safe by structure (synchronizer, data-hold capture or asynchronous FIFO) |
| `ASSUMED` | Quasi-static source (`CDC-Q01`) |

**Technique: stable group IDs.** `group_id` hashes (source, destination, source domain, destination domain, rule) after replacing every index `[n]` with `[*]`. Every bit of a bus, and every replica of a generate loop or instance array, therefore shares one group, and fixing the root cause removes the whole group. The hash is the in-house 128-bit Q3H128, which is not cryptographic.

---

## 9. RDC, taint, reconvergence and MTBF

### 9.1 Metastability taint τ (`taint.rs`)

**Technique: a lattice fixpoint.** Each net holds one byte, ordered as clean (0) ⊑ settled(k) ⊑ meta (255).
- **Seeds.** The Q of every capturing flop is meta. A `Sync` cell absorbs its own stages.
- **Combinational cells** take the worst of their inputs.
- **Flops** step the value toward clean once 1 + k reaches the required stage count.
- **Reset crossings.** RDC adds the receivers of reset crossings as new meta seeds.

τ only rises, so restarting from the current fixpoint is exact. The schematic view shows τ as a coloured dot.

### 9.2 Reconvergence σ (`taint::reach`)

**Technique: set propagation instead of path enumeration.**
- Each net carries the sorted set of synchronizer tails that reach it, merged forward through combinational logic.
- A sequential element whose D or enable collects two or more tails is a reconvergence point (`CDC-R01`). First stages, the tails themselves, and sets that form one Gray bus are excluded.
- No path is ever enumerated, so the cost is near linear.

### 9.3 Reset domain crossing (`rdc.rs`)

- **Reset roots** are collected through logic. Logic that combines two or more roots gives `RDC-G01`.
- **Reset synchronizer recognition** (`RDC-S01`): a chain of at least `min_sync_stages` flops on one clock, sharing the reset root, with a constant D at its head (at most 16 stages). A `Sync` cell with enough stages also counts.
- **Deassertion** is checked per (root, receiving clock set):
  - a port root deasserted asynchronously gives `RDC-A01`;
  - a reset generated by a flop in an asynchronous domain gives `RDC-A02` (error).
- **Reset domain crossing** (`RDC-C01`) is a σ query seeded at elements with a reset. It reports a receiver that is not cleared by the source's reset, once per (source register, receiver register) with the number of bit pairs in the message. Pairs that are already asynchronous are left to the CDC rules.
- A resetless receiver is not reported when its capture control, evaluated in three-valued logic with every flop the reset clears or sets directly (through buffers and inverters) at its reset value, is definitely "no capture". This assumes that what such a store captures on the edge where the reset asserts is not relied on after reset. A source cleared through other logic, or a receiver without an enable, is always reported.

### 9.4 MTBF (`mtbf.rs`)

MTBF = exp(t_r / τ) / (T0 · f_clk · f_data), computed in log10 to avoid overflow, where t_r = (stages − 1) · T_clk.
- **Defaults:** τ = 20 ps, T0 = 100 ps, toggle rate 0.1, minimum 1000 years. All four are configurable.
- **Scope:** only `nff` and `lib_sync` crossings into a clock of known period are estimated. An estimate below the minimum gives `CDC-T01`.
- **Reporting:** the text report shows the three lowest MTBFs, and JSON lists all of them.

---

## 10. Formal engine and certification

### 10.1 SAT solver (`q3acdc-sat`)

A CDCL solver in the MiniSat tradition, std-only, in about 900 lines.

| Feature | Implementation |
|---|---|
| Literals | `Lit(u32)` = var·2 + sign |
| Propagation | Two watched literals with blocker literals. Watches of deleted clauses are dropped lazily |
| Decisions | VSIDS with its own binary max-heap. Decay `var_inc /= 0.95`, rescale at 1e100. Phase saving |
| Learning | First-UIP conflict analysis with local minimisation. LBD computed for each learnt clause |
| Clause database | `reduce_db` keeps clauses with LBD ≤ 2, binary clauses and locked clauses, and deletes the worse half of the rest by (LBD, activity). The limit starts at max(clauses/3, 2000) and grows × 1.1 |
| Restarts | Luby sequence, unit 100 conflicts |
| Incremental use | `solve_with(assumptions)`. On UNSAT, `final_conflict()` returns the failing subset of assumptions. Clauses and variables can be added between calls |
| Budget | A conflict budget per call; `Unknown` when it runs out |
| Proofs | Text DRAT: every learnt clause, level-0-strengthened input clauses, deletions, and the empty clause |

### 10.2 Independent proof checker (`q3acdc-check`)

**Technique: independence by construction.**
- It is a separate crate with zero dependencies, its own DIMACS parser, its own clause database and its own watched-literal propagation over DIMACS `i64` literals. It shares no code with the solver, so a bug in the solver cannot hide in a shared routine.
- It checks **forward**. Each added lemma must be:
  - **RUP:** assigning the negation of the lemma and propagating gives a conflict; or
  - **RAT** on its first literal: every non-tautological resolvent on the pivot is RUP.
- **Deletions** are matched through a sorted-literal index. Deleting the reason of a top-level assignment is ignored, as drat-trim does.
- **Verdict.** The proof is verified when the empty clause is derived or a top-level conflict appears. Otherwise it is rejected with the first failing lemma.
- **Tests.** Pigeonhole proofs PHP(3,2)–PHP(6,5) and 300 random 3-SAT instances check correctly; tampered and empty proofs are rejected.

### 10.3 Glitch check: `SAFE_COMB` (`q3acdc-mc/src/comb.rs`)

**Property.** The combinational cone in front of a synchronizer has no static hazard when the one crossing source x toggles and every other leaf is stable: destination-domain signals, constants and quasi-static nets.

**Technique: binary plus dual-rail ternary encoding in one SAT problem.** Each net carries four literals:
- `b0` and `b1`, the binary values for x = 0 and x = 1;
- `t1` and `t0`, Eichelberger's ternary "can be 1" and "can be 0", for x = X.

The encoding:
- **Gates.** AND, OR and XOR are Tseitin-encoded in both domains.
- **Leaves.** x is (0, 1, 1, 1). A stable leaf s is (s, s, s, ¬s).
- **Query.** Some root has b0 ≡ b1 (the output should not change) while t0 ∧ t1 (the ternary simulation says it may glitch).
- **Muxes** are modelled as their AND-OR structure without a consensus term, which is conservative.

**Outcomes.**
- **UNSAT, then certified:** the problem is re-solved with DRAT logging and checked by `q3acdc-check`. Verdict `SAFE_COMB`.
- **SAT:** the model gives a hazard witness, an assignment of the stable leaves, which `CDC-G01` reports.
- **Unknown:** the cone is too large (more than 4000 cells), contains a loop or a clock gate, the budget (20,000 conflicts) runs out, or certification fails. The structural glitch warning stays.

### 10.4 Bus coherency: `CDC-F01…F04` (`q3acdc-mc/src/lib.rs`, `pdr.rs`)

**Property.** For a source bus whose bits are synchronized separately, at most one bit of the source register changes per update (while no asynchronous control is active). If that holds, a bit-by-bit capture always sees either the old or the new value.

**Technique: multi-clock over-approximation.**
- The transition system is the cone of influence of the bus registers.
- Each step has one free tick per (clock, edge) pair: a flop loads D when its tick (and enable) is set, and holds otherwise. Asynchronous resets and sets act at any step.
- Ports, latches, black-box outputs and nets outside the model are free inputs.
- Flops with an asynchronous reset start at their reset value; the others are unconstrained.
- **Consequence:** a proof holds for every clock ratio and phase. A counterexample may not be realisable, so it is replayed before being reported.

**Engines.**
1. **BMC** from the initial state, solving incrementally in one solver under the assumption `bad_k`.
2. **k-induction** from a free start, with pairwise-distinct states (simple path) and the property assumed on earlier steps. UNSAT gives `Proven(k+1)`.
3. **IC3/PDR** as a fallback when k-induction is inconclusive:
   - one solver holds a two-frame unrolling, with an activation literal per frame;
   - cubes are generalised by SAT lifting through `final_conflict`, then by relative induction with core extraction and literal dropping;
   - proof obligations sit in a priority queue, and clauses are pushed forward until a frame becomes empty (convergence);
   - a PDR counterexample is replayed with BMC from reset before it is reported.

**Certification.** Every UNSAT obligation is re-solved in a fresh, non-incremental solver with DRAT logging and checked by `q3acdc-check`. For PDR, the obligations are initiation (Init ∧ g), consecution (Inv ∧ T ∧ g′) for each cube, and safety (Inv ∧ T ∧ bad).

**Results.**

| Rule | Severity | Meaning |
|---|---|---|
| `CDC-F01` | info | Proven by k-induction at depth k, or by PDR with an invariant at frame k; N DRAT proofs checked |
| `CDC-F02` | warning | Counterexample after t+1 steps from reset; the witness is attached |
| `CDC-F03` | info | Neither proven nor refuted within the bounds |
| `CDC-F04` | warning | Proven, but certification failed, so the bus is treated as unproven |

The witness lists the property registers, then the other registers, then the free inputs, one value per frame, with frame 0 being the reset state. It appears in JSON and in the GUI waveform.

**Technique: structure-keyed caching.** `Ts::key` is a canonical 128-bit fingerprint of the bus model. It is built from net ranks, not net ids, so a cached verdict survives edits elsewhere in the design.

### 10.5 Template proofs (`q3acdc-app/src/templates.rs`)

Each synchronizer scheme (`nff:N` for N = 2…8, each `hold` rule, and `lib_sync`) is emitted as a small netlist with every open input free, together with a property:
- `nff:N`: the chain property;
- `hold`: the captured value never changes while the control holds its value.

Each template is proven once per process with k-induction (k ≤ 4, budget 200,000 conflicts) and certified. Every crossing that matches a template inherits its proof, and the JSON `templates` array records each template's id, hash, property, status, engine, depth and number of obligations. `lib_sync` is recorded as assumed, by declaration. The soundness argument is that every open input is free, so the template over-approximates any real context.

`q3acdc templates --out <dir>` writes, for each template, `template.v`, `template.sdc`, `certificate.json` and `obligation_<k>.cnf` / `.drat`, which anyone can re-check with `q3acdc-check`. Glitch and bus proofs are checked in-process; their CNF/DRAT files are not written to disk.

---

## 11. Hierarchy, IP abstraction and incremental analysis

### 11.1 Block models (`q3acdc-sir/src/blockmodel.rs`)

A block model keeps a block's interface logic:
- forward logic from data inputs to the first sequential elements, plus Q-to-D chains up to depth 8;
- backward logic from outputs;
- the side inputs of every gate that is kept;
- the full fan-in of every clock, reset, set, gate and enable pin of a kept element.

A boundary register (fed by logic that was not kept) has its D tied to its own Q. Nets whose other loads were dropped feed one internal `$model_sink` black box.
- **Format:** `q3acdc-model 1` text. A parse error gives `MODEL-E01`.
- **In the parent:** the model is spliced in and noted with `MODEL-I01`, which carries the block's own error, warning and info counts.
- **Evidence:** cases M01 and M02 show that hierarchical and flat results agree at the interface.

### 11.2 Accellera CDC/RDC 1.0 (`q3acdc-sdc/src/accellera.rs`, `q3acdc-cdc/src/ip.rs`)

- **Reading.** `set_module`, `set_param`, `set_port`, `set_clock_group`, `set_reset_group` and `set_reset_assertion_sequence`, with validation (`ACC-E01…E08`, `ACC-W01…W04`).
- **Binding.** A black-box instance whose type matches an abstracted module gets its output domains from `-associated_from_clocks`, mapped to the design clocks on its clock pins. `cdc_static`, `constant` and `ignore` make a net static. Asynchronous-reset inputs are recorded.
- **Integration checks** (`ACC-E20…E24`, `ACC-W20…W27`, `ACC-I20…I22`):
  - unsynchronized data or resets into the IP;
  - tie conflicts;
  - `rdc_control` in the wrong domain;
  - IP clock pins with no clock;
  - pins without associations;
  - buses synchronized inside the IP without `-hamming1`;
  - and more.
- **Abstraction** (`abstract_block`): port types; associated clocks and resets; `logic internal_sync` when every crossing from the port is safe; virtual clocks for internal clocks; clock groups by union-find over synchronous clocks.
- **SVA:** closed-box integrity checkers, one module plus one `bind` per abstracted module (clause 8).
- **IP-XACT:** IP-XACT 1685-2022 with the clause 7 extensions, under the draft namespace `urn:q3acdc:draft:accellera-cdc:1.0`. Attributes the schema cannot hold are kept in an XML comment.

### 11.3 Incremental analysis (`q3acdc-app/src/cache.rs`)

`--cache <dir>` holds two plain-file caches. Each entry is written to a temporary file and renamed into place, and a damaged entry counts as a miss.

1. **`run/`**
   - **Key:** a hash of the canonical manifest path and the build id.
   - **Content:** one dependency line per file read (manifest, inputs and includes) with its raw-byte hash, then the four report bodies.
   - **On a hit:** when every dependency is unchanged, the stored reports are re-emitted byte for byte without parsing.
2. **`formal/`**
   - **Content:** bus-coherency verdicts.
   - **Key:** the canonical model fingerprint (§10.4) plus depth, budget, certification flag and build id. A verdict therefore survives unrelated edits.

The report's input fingerprints are separate from these hashes. They are token-level: comments are removed and whitespace runs collapsed, computed as a stream (`TokenFp`), so reformatting a file does not change them.

---

## 12. Reports, GUI and waivers

### 12.1 Ordering and de-duplication

Findings are sorted by (rule, group, objects, location, message), and exact duplicates are removed. The sort uses borrowed keys and moves findings instead of copying them. Crossings are sorted by (destination, source), and groups by (key, rule, id).

### 12.2 JSON report (`q3acdc-report`, format version 1)

The top-level keys, in order:

| Key | Contents |
|---|---|
| `format`, `format_version`, `tool` | Format name and version; tool name, version and build id |
| `inputs` | `{kind, path, fingerprint}` |
| `options` | Effective options |
| `assumptions` | Quasi-static assumptions |
| `clocks`, `clock_relations` | Clocks; a relation and reason for every pair |
| `reset_domains` | Reset sources with polarity and element counts |
| `crossings` | `{id, source, dest, source_clock, dest_clock, verdict, rule, scheme, stages, group, template?}` |
| `groups` | `{id, key, bits, rule}` |
| `templates` | Proof certificates |
| `mtbf` | `{…, log10_years}` |
| `hierarchy` | Per-block counts |
| `findings` | `{rule, severity, group, objects, locations, message, waiver?, witness?}` |
| `stats` | `{cells, nets, sequential, crossings, groups}` |

### 12.3 Other formats

- **Text:** a summary, the three lowest MTBFs, the ten blocks with the most findings, then one line per warning or error, capped by `max_findings_per_rule`.
- **HTML:** one self-contained file with dark-mode CSS and a small script for filtering and sorting. It has summary tiles and tables for inputs, clocks, relations, hierarchy, findings, crossings, groups and the catalog of the rules that occur.
- **SARIF 2.1.0:** only the rules used. Levels are error, warning and note. Each result carries `partialFingerprints["q3acdcGroup/v1"]`, and waived findings become external suppressions.
- **Hierarchical summary:** each finding is attributed to every enclosing instance prefix of its owner object, with errors, warnings, info, waived, crossings and unsafe crossings counted per block.

### 12.4 Rule catalog

There are 121 rules in 12 families, listed by `q3acdc rules`. A test checks that every emitted rule is in the catalog with the same severity.

| Family | Count | Family | Count |
|---|---|---|---|
| CDC | 19 | NET | 11 |
| ACC | 30 | SDC | 18 |
| HDL | 17 | CLK | 7 |
| RDC | 5 | INP | 5 |
| LIB | 4 | | |
| CON, MODEL | 2 each | RST | 1 |

### 12.5 Waivers

```tcl
q3_cdc_waive -rule <glob> [-from <glob>] [-to <glob>] [-objects <glob>] -reason <text>
```

- **Matching.** A finding is waived when its rule matches, `-from` matches any source object, `-to` matches the destination (the last object), and `-objects` matches any object. The first matching waiver wins.
- **Reason.** It is required and must not be empty.
- **Limits.** Input errors can never be waived. A waiver that matches nothing raises `CON-W01`.
- **Effect.** Waived findings stay in every report with their reason, but they do not count toward the exit code.

### 12.6 GUI (`q3acdc-gui`, `q3acdc-view`)

- **Architecture.** `q3acdc-view` holds the std-only view models: report loading, natural sort (`q[2]` before `q[10]`), filters, clock-map layout, source windows, schematic layout, waveform segments and waiver drafting. It is fully unit-tested. `q3acdc-gui` draws these models with GPUI and runs the analysis in-process with `q3acdc_app::run`.
- **Tabs:**
  - Crossings: sortable table, text filter, All / Violations / Safe, and a detail panel with clocks, scheme, findings, source and waiver editor.
  - Findings.
  - Clock map.
  - Templates.
  - Waveform: the `CDC-F02` witness.
  - Schematic: the fan-in cone with taint, limited to 400 cells.
- **Menu.** The window draws its own menu bar with the embedded logo and a Help menu: Quick guide (F1), Keyboard shortcuts, Verdicts and colours, Command line, About.
- **Waiver editor.** It drafts a waiver for a finding or a whole group, validates it as you type, previews exactly the findings it would waive (with the checker's own matching), and appends it to the `--waivers` file.

---

## 13. Non-functional requirements

| ID | Requirement | Measured status |
|---|---|---|
| NFR-1 | 1M cells end to end in ≤ 3 s | About 1.5 s (8 threads) |
| NFR-2 | S-IR ≤ 100 bytes per cell | 74.8 (1M), 76.8 (10M) |
| NFR-3 | 10M cells on a desktop machine | About 30 s, peak 1.13 GB; findings equal to the generator's oracle |
| NFR-4 | Byte-identical reports for any thread count | Tested at 1, 4 and 8 threads on every corpus case and on the 1M, 2M and 10M benchmarks |
| NFR-5 | Byte-identical reports across platforms | CI compares report hashes from Windows x86-64, Linux x86-64 and Linux arm64 |
| NFR-6 | No third-party code in the core | Enforced by CI |
| NFR-7 | No crash on malformed input | Byte-level fuzzing of every corpus input; a panic becomes exit code 3, never a hang |
| NFR-8 | Offline operation | No network access, no telemetry |
| NFR-9 | Signed binaries | Authenticode signing hook; verified locally with a self-signed certificate |

**Memory techniques, in summary:**
- streaming parse, so the file and the instance list are never held whole;
- the AST is freed during elaboration;
- packed records, interned layouts and a single string arena;
- sparse locations;
- 2-bit constants and interned clock sets;
- cone-sized marks;
- ordered streaming merge of CDC results;
- findings moved, never copied.

---

## 14. Verification of the tool itself

| Method | Scope |
|---|---|
| Unit tests | 182 tests in 43 suites, all passing |
| Regression corpus | 100 cases (P0 C01–C36, P1 A/E/F/H/K/M/O/R/S/V/W/X), 159 manifests, each with expected findings, exit code and counts |
| Thread determinism | The JSON report of every case is compared at 1 and 4 threads |
| Slow oracle | A path-enumerating crossing oracle written from the definition must equal the engine on every corpus case and on 40 random netlists; taint, RDC and templates are checked too |
| Mutants | Seeded synchronizer faults (one stage, logic before, logic between, inverter between, middle fanout, multiple sources, bypass) must each be caught: 28 of 28 |
| Metamorphic | Invariance under cell reordering and renaming; a buffer in front of the first stage keeps the synchronizer |
| Fuzzing | Byte-level mutations of every corpus input file; no panic, 20 s limit per run |
| Proof checking | Solver proofs on pigeonhole and random UNSAT instances verify; tampered proofs are rejected |
| Streaming | The streamed path equals the normal path, including diagnostics for syntax errors |
| Cache | Cold and warm runs are byte-identical; an edit causes a miss while the formal entry is reused; a damaged entry is a miss |
| Simulation cross-check | SVA from case A03 runs in Verilator: the clean testbench passes, and the faulty one fires every assertion kind |
| CI | Lint, tests on three platforms, static musl build, cross-platform report comparison, a 100k-cell benchmark checked against its oracle |

---

## 15. Guidelines for a commercial product

This section sets out what Q3ACDC needs to be sold, supported and relied on as a commercial sign-off tool. Each item says what is already in place and what to do.

### 15.1 Positioning

- **Differentiators to lead with:**
  1. **Certified formal results:** every proof is checked by an independent DRAT checker, and certificates can be archived and re-checked by the customer.
  2. **Determinism:** identical reports for any thread count and on every platform, so results are reproducible across machines and over time.
  3. **Names kept:** every finding is in the designer's own RTL terms.
  4. **Self-contained:** a single static binary with no third-party code in the analysis core, which simplifies security review and export.
  5. **Capacity:** 10M cells in about 1.1 GB.
- **Claims must match evidence.** Publish the measured numbers (§13) together with the machine and design used. Do not claim full SystemVerilog support (§16). State that IP-XACT output is a draft.
- **Competitive comparison.** Compare on rule coverage, false-positive rate, capacity and run time on customer-like designs, under NDA. Never publish a comparison against a named commercial tool without that vendor's permission and the customer's consent.

### 15.2 Versioning and compatibility

- **Product version:** semantic versioning (`MAJOR.MINOR.PATCH`).
  - **MAJOR:** a rule ID is removed or renamed, a rule's meaning changes, or a verdict changes for the same input.
  - **MINOR:** new rules, new options, new input constructs.
  - **PATCH:** fixes that change no correct result.
- **Format versions:** each output format is versioned independently (`format_version` in JSON, `q3acdc-model 1`, the `q3acdc 1` manifest header). Only add fields within a version. Removing or reinterpreting a field needs a new version, and readers should accept the previous version for at least one major release.
- **Rule IDs are permanent:** never reuse a retired ID. Group IDs and fingerprints feed customers' waiver databases and SARIF baselines, so any change to them is a breaking change and must be announced. A pending example is the known `Hasher128` buffer bug (§16): fix it only in a major release, with a waiver-migration note.
- **Build id:** `q3acdc version` prints the version and a build hash. Every report records it, so each result can be traced to the exact binary.

### 15.3 Release engineering

- **Builds.** Reproducible release builds from a tag, through `.github/workflows/release.yml`: fat LTO, `--locked`, static CRT on Windows, and a static musl build on Linux. Publish SHA-256 checksums with every release.
- **Signing.**
  - Replace the self-signed test certificate with an OV or EV code-signing certificate from a public CA, with an RFC 3161 timestamp, so signatures stay valid after the certificate expires.
  - Keep the key in a hardware token or a cloud HSM, never in the repository.
  - Linux packages can be signed with GPG or Sigstore.
- **Release gates.** Release only when all of the following pass:
  - CI green on every platform;
  - the full corpus with byte-identical reports;
  - the 1M/10M benchmarks within budget;
  - the oracle and mutant suites;
  - template certificates re-checked by `q3acdc-check`.

  Keep the gate script in the repository.
- **Release notes.** List new rules, changed verdicts, format changes, fixed bugs and known issues. Announce any change to results explicitly.
- **Bill of materials.** The core has no third-party dependencies. Publish an SBOM (SPDX or CycloneDX) for each artifact. The GUI's SBOM will list GPUI and its dependencies, which need a license review.

### 15.4 Licensing and entitlement

- The code is proprietary (`LicenseRef-Q3ACDC-Proprietary`). Ship an end-user license agreement in the package, covering permitted use, seats, evaluation terms, confidentiality of results, and the limitation of warranty for sign-off use.
- **Entitlement options:**
  - node-locked license file signed with a vendor key;
  - floating license server;
  - time-limited evaluation build.

  Whichever is chosen, it must:
  - work offline, because EDA sites are often air-gapped;
  - never send design data anywhere;
  - fail closed with a clear message, never with wrong results.
- **Third-party notices:** GPUI and its dependencies (GUI only) must be listed with their licenses in the package.

### 15.5 Security and customer data

- Q3ACDC runs fully offline: no network access and no telemetry. Keep it that way, and state it in the documentation, because customers' RTL is their most sensitive asset.
- Reports contain design names and source paths. Document this, so customers handle reports as confidential.
- Treat all input files as untrusted. Fuzzing (§14) must stay in CI. Add fuzzing of the manifest and SDC interpreter with coverage guidance before a 1.0 release.
- `unsafe` code is limited to two places, both in `q3acdc-base`:
  - one FFI call that reads process memory on Windows (`os.rs`);
  - the optional counting allocator (`heapstat.rs`), which wraps the system allocator and is only installed with `--features heapstat`.

  Keep `unsafe` out of the parsers and the analysis.

### 15.6 Documentation set

| Document | Audience | Status |
|---|---|---|
| README, quick start | Everyone | Done |
| User guide (manifest, commands, flow, waivers, GUI) | Designers, sign-off engineers | README §6–§8 and the GUI Help pages; extend into a full manual |
| Rule reference: one page per rule with description, example, fix and waiver guidance | Sign-off engineers | Catalog exists (`q3acdc rules`); per-rule pages to be written |
| Methodology guide (sign-off flow, constraints, hierarchical flow, IP flow) | CAD and methodology teams | README §8; extend |
| Report format reference (JSON schema, SARIF mapping) | CAD integrators | §12 of this document; publish a JSON Schema file |
| Release notes, known issues | Everyone | Per release |
| Safety manual / tool qualification kit | Customers in regulated domains | See §15.7 |

### 15.7 Tool qualification (regulated customers)

For customers working under ISO 26262 (automotive), IEC 61508 or DO-254, offer a qualification kit:
- **Use cases and failure modes:** what the tool can miss, for example an unsupported construct, an assumption from `q3_cdc_static`, or an `Unknown` formal result.
- **Detection measures:** the conservative defaults (D5); certified proofs (D4); the slow oracle and mutant suites; `CDC-F03`/`F04` reported as warnings, never as safe.
- **The validation suite** (corpus, oracle, mutants) packaged so customers can re-run it on their own installation.
- **Known-problems report**, updated each release.

Independent DRAT certification is a strong argument here: a "proven" verdict does not depend on trusting the solver.

### 15.8 Support and service levels

- **Defect severity:**

  | Class | Definition |
  |---|---|
  | S1 | A missed violation (false negative) or a crash on valid input |
  | S2 | A false violation that blocks sign-off |
  | S3 | Performance, usability or documentation |

  Commit to response times per class. Treat every false negative as S1.
- **Reproduction.** Customers usually cannot share RTL. Provide:
  - a reduction aid, for example `q3acdc cone` to extract a cone;
  - instructions to anonymise names;
  - the deterministic JSON report, so a run can be compared exactly.
- **Long-term support.** Keep one LTS line per year, with fixes only, for customers in the middle of a tapeout.

### 15.9 Product roadmap after 1.0 (suggested)

- **Front end:** unpacked structs, unions, assignment patterns, `task`, `while`/`repeat`, interface arrays.
- **SDC:** units (`set_units`), and a decision on which exceptions should affect CDC.
- **Checks:** pulse synchronizers, FIFO pointer schemes, and a handshake protocol check beyond the structural `hold` rule.
- **Formal:** write glitch and bus proofs to disk as re-checkable bundles, like templates; a backward DRAT checker with core trimming for large proofs.
- **Integration:** a JSON Schema for the report, waiver import from other tools' formats, and a batch API.
- **Packaging:** package the GUI in the release workflow; publish the IP-XACT output under the official namespace once Accellera publishes the XSD.

---

## 16. Limitations

| Area | Limitation |
|---|---|
| RTL | Not supported: unpacked structs and unpacked typedefs, unions, struct-typed parameters, overriding a parameter array from an instance, functions returning arrays, default values of array arguments, named argument binding `.a(x)`, multi-dimensional instance arrays, member select on words of struct-typed memories, tasks with timing control in synthesizable code, `defparam`, `class`, `fork`, loops with a signal-dependent condition, `case inside`, interface arrays, virtual interfaces, and system functions other than `$signed`, `$unsigned`, `$clog2` and `$bits`. x/z literals lower to 0. Loops are capped at 65,536 iterations |
| Netlist | Integer parameters only; no positional connections; no operators in `assign`; up to 100 errors per file |
| Liberty | Bus, bundle and statetable cells, and clock gates without pin roles, are black boxes |
| SDC | Timing exceptions never make a crossing safe; `-rise`/`-fall` and `-start`/`-end` do not change path matching; no `set_bus_skew`; a `proc` cannot redefine a built-in command (`SDC-W04`); `expr` substitutes before tokenizing (use `string equal` for strings); `regexp` has no back references or look-around; pins of RTL module instances are not query objects; no synchronizer scheme makes a crossing into an output port safe |
| Domains | Inferred clocks are asynchronous to everything. Identical clock sets (for example both sides of one clock mux) count as one domain. Reset domains are reported for information |
| CDC search bounds | Chain walk max(min, 2) + 6 stages; hold-control walk 6 flops and 64 buffers; reset synchronizer search 16 stages |
| Glitch check | Single source only; cone ≤ 4000 cells; 20,000 conflicts; Unknown keeps the warning |
| Bus formal | Depth ≤ 64 (default 8); 20,000 conflicts per solver; PDR ≤ 200 frames; the pairwise "two bits change" encoding is quadratic in bus width; counterexamples come from an over-approximation and are replayed from reset |
| Proof files | Only template proofs are written to disk; glitch and bus proofs are checked in-process |
| Checker | Forward checking with a linear RAT scan; slower than the solver on large proofs |
| IP-XACT | Draft namespace until Accellera publishes the XSD |
| Hashing | `Hasher128::write` drops buffered bytes when a following write is too short to fill the buffer. Left unfixed on purpose, because fixing it changes every group ID and cache key (see §15.2) |
| Platforms | Windows and Linux only; macOS is out of scope |

---

## 17. Glossary

| Term | Meaning |
|---|---|
| CDC / RDC | Clock / reset domain crossing |
| Crossing | A path from a source in one domain to a sequential destination in an asynchronous domain |
| Synchronizer, nff | A chain of N flops in the destination domain that lets metastability settle |
| Data-hold (MCP) capture | Data held stable while a synchronized control enables its capture |
| S-IR | Structural intermediate representation: cells, pins and nets with names kept |
| Taint τ | Lattice value that tracks how far metastability can spread |
| σ | Set of synchronizer tails reaching a net, used for reconvergence |
| CDCL | Conflict-driven clause learning SAT algorithm |
| DRAT | Proof format of clause additions and deletions, each checkable by RUP or RAT |
| RUP / RAT | Reverse unit propagation / resolution asymmetric tautology |
| BMC, k-induction, PDR/IC3 | Bounded model checking; induction over k steps; property-directed reachability |
| Template | A scheme proven once with free inputs; matching crossings inherit its proof |
| Group | Findings with the same root cause, with bus indices collapsed |
| SARIF | Static Analysis Results Interchange Format, for code-review tools |
