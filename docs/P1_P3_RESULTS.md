# Q3ACDC P1–P3: current status (2026-12-08)

This document follows the roadmap in `docs/Q3ACDC_BRAINSTORM.md` §7. It records what has been built, real measurements, the gaps against the "done" criteria, and what remains. P0 is covered in `docs/P0_RESULTS.md`.

## 1. Summary by phase

| Phase | Done | Not done yet |
|---|---|---|
| **P1** | RTL front-end (Verilog-2005 subset, multi-module elaboration, generate/parameter, `define`/`include`); MCP/handshake recognition (S05); gray recognition (S06); reconvergence (R01); ternary glitch check; cone-hash grouping; waivers (`q3_cdc_waive`, CON-W01); HTML and SARIF 2.1.0 reports; **mutant tests (28/28 caught) and metamorphic tests** (§2.1); **fuzz tests** for every reader (§2.2); **GPUI GUI** `q3acdc-gui` (§3.4) | — |
| **P2** | CDCL SAT solver (`q3acdc-sat`) with DRAT output; independent DRAT checker (`q3acdc-check`, library + CLI); RDC (A01, A02, S01, C01, G01); MTBF (CDC-T01); `set_input_delay`; **`SAFE_COMB`: SAT glitch check with a DRAT-checked proof** (§3.1); **SystemVerilog extensions** (§2.3) | Unpacked structs, unions, assignment patterns `'{...}`, interface arrays, virtual interfaces |
| **P3** | `q3acdc-mc`: multi-clock BMC + k-induction (simple path); **PDR/IC3** when k-induction is inconclusive; formal check of bus coherency (F01/F02/F03); **every F01 proof is certified by DRAT** (F04 when certification fails); PDR counterexamples are replayed by BMC; **hierarchical summary** per block in JSON (`hierarchy`), text and HTML; **incremental analysis** (`--cache`, §3.2); **F02 counterexample traces in the report** (`witness`) and GUI view models for the waveform, the waiver editor and the cone schematic (`q3acdc cone`, §3.4); **template proofs**: every synchronizer template proven once (k-induction + DRAT), safe crossings inherit the certificate by hash (§3.7) | **block models**: analyze a block once and reuse its interface logic in a parent (§3.3); **Accellera CDC 1.0** Tcl abstractions: import with integration checks, export, SVA checked in simulation, IP-XACT (§3.8; IP-XACT namespace is a placeholder) |
| **P4** | Multi-platform CI from P0; streaming zero-copy netlist lexer; chunked parallel netlist parsing; leaner elaborator, CDC and report; **1M cells: 8.2 s → 2.9 s → 1.5 s with name ids through the frontend (target ≤ 3 s met, §4)**; **memory: 1M-cell peak 1623 → 290 MB, S-IR 400 → 96.6 B/cell (target ≤ 100 met), streaming parse and elaboration; 10M cells in about 30 s and 1.13 GB peak (2.79 GB before the 100M-cell memory work), findings equal to the oracle (§4.1, §4.1.1)**; **packages and installers for Windows and Linux (glibc, static musl, aarch64) (§4.2)** | Windows signing runs with a self-signed certificate that the owner accepted, and CI passes on Windows and Linux (§4.2, §5). macOS and 100M cells were dropped from the scope on 2026-12-09 |

Code quality: `cargo fmt --check` and `cargo clippy --workspace --all-targets -D warnings` are clean, and every test target passes. The workspace still uses `std` only, and `Cargo.lock` contains no `source =` line.

## 2. Corpus

64 runs in total: P0 (C01–C36 plus the `lenient` variant) and P1 (27 cases). Each case compares against `expected.json` and checks that every emitted rule is in the catalog (`q3acdc rules`) with the same severity.

| Case | Content | Expected rules |
|---|---|---|
| R01 | RTL 2FF synchronizer | S01, RDC-A01 |
| R02 | Crossing through logic, unsynchronized | U01 |
| R03 | Parameterized sync module in a generate loop | S01 |
| R04 | Gray pointer without reset | S06, F02, U01 |
| R05 | Latch | HDL-W03, U02, CLK-W05 |
| R06 | RTL syntax error (exit 2) | HDL-E01 |
| R07 | Handshake / MCP | S05 |
| R08 | Enable not synchronized | U02 |
| R09 | Reconvergence | R01 |
| R10 | Gray bus reconverging, counterexample | S06, F02 |
| R11 | Glitch-free clock gating | G01, D01 |
| R12 | Recirculation-mux MCP (netlist) | S05 |
| R13 | Gray counter with reset, **proven and DRAT-certified** | S06, F01 |
| R14 | Binary counter | F02 |
| R15 | Gray jump guarded by an unreachable counter value: **proven by PDR**, DRAT-certified | F01 |
| R16 | Same jump at a reachable value 41 steps deep (beyond BMC depth 8): **PDR counterexample** | F02 |
| K01 | One source reconverging through `(x & e) \| (x & f)` before a 2FF: **SAT proves no static hazard**, verdict `SAFE_COMB` | S01 |
| K02 | `(x & e) \| (~x & f)` before a 2FF: SAT finds the static-1 hazard and names it (`e=1, f=1`) | G01 |
| V02 | SystemVerilog interface with modports between two instances | S01, U01 |
| V03 | Same design with generic interface ports (directions inferred) | S01, U01 |
| M01 | Parent that instantiates a block through its block model (`model "blk.q3model"`) | S01, U01 (2×), RDC-A01, MODEL-I01 |
| M02 | Same design analyzed flat (M01 files) | M01 findings plus the block's internal U01 (4×), RDC-A01, RDC-C01 |
| V01 | SystemVerilog: package in its own file, `import`, enum FSM, packed struct, packed 2-D array, `inside`, size cast, `pkg::` scope | S01 (`m_a[4]` = `m_a.valid`), 4× S05, U01 (`pp[2]` = `pp[1][0]`), 2× NET-I01 |
| W01 | Waivers, including an unused waiver | waived U01, CON-W01 |
| H01 | Two blocks, one synchronized and one not: checks the hierarchical summary | U01 (in `u_bad`), S01 (in `u_good`) |
| X01 | RDC | RDC-A02, C01, G01, S01 |
| X02 | MTBF below the minimum | T01 |

### 2.1 Mutant and metamorphic tests (`crates/q3acdc-app/tests/mutants.rs`)

A generated netlist has 3 domains, 4 clean 2FF synchronizers and 2 unsynchronized crossings. Each mutant breaks exactly one synchronizer and must remove that S01 and raise the rule given by spec §8.7:

| Mutant | Expected rule |
|---|---|
| Second stage replaced by a buffer | U01 (one flop whose Q goes straight into logic: no chain) |
| Logic of two same-domain sources before stage 1 | G01 |
| Logic between stage 1 and stage 2 | U01 (same rule in §8.7) |
| Inverter between stages | S04 |
| Stage 1 also drives other logic | S03 |
| Sources from two domains merged before stage 1 | M01 |
| Synchronizer removed | U01 |

Result: **28/28 mutants caught.** Metamorphic: reordering cells (3 seeds), renaming every instance and net, and adding a buffer before stage 1 leave the findings (rule + objects) and the group count unchanged.

### 2.2 Fuzz tests (`crates/q3acdc-app/tests/fuzz.rs`)

Every input file of every corpus case (manifest, netlist, Liberty, SDC, RTL) is mutated deterministically: byte edits, cut or duplicated ranges, inserted keywords, invalid UTF-8, truncation. The whole pipeline must finish without a panic or a hang (20 s per input). The default is 12 mutants per file (3 in debug builds); `Q3ACDC_FUZZ_ITERS=100` runs about 16,000 inputs. **Bug found and fixed:** after a syntax error, the RTL parser's error recovery stopped in front of a stray `end` forever and used up memory (12 GB). Every item loop now always advances at least one token, with a regression test in `q3acdc-hdl`. Deep run: 16,000 inputs, no failures.

### 2.3 SystemVerilog extensions (`q3acdc-hdl`)

Already supported before this phase: `logic`/`bit`, `always_ff`/`always_comb`/`always_latch`, `'0`/`'1`, `unique`/`priority`, `int` loop variables, `++`/`+=`, `$clog2`, generate if/for.

Added:
- `package … endpackage` (parameters, typedefs, functions), in any file of the manifest. `import p::*;` / `import p::name;` at file level, in the module header (`module t import p::*; (…)`) or in the body. `p::name` in expressions and types.
- `typedef` of vectors, `enum` (members become constants, with explicit or implicit values) and `struct packed`. Named types in declarations and ANSI ports, including `p::type`.
- Packed multi-dimensional arrays (`logic [1:0][3:0] m`), with element (`m[i]`, constant or variable index), bit and range selects inside an element.
- Struct members `r.f`, nested `r.f.g`, and selects on a member (`r.f[2:0]`), as both rvalues and lvalues.
- `e inside {a, [lo:hi], …}`, size casts `N'(e)` / `W'(e)`, and `signed'(e)` / `unsigned'(e)`.

A variable of a struct or array type is one flat vector `[W-1:0]`; the first struct field is the most significant. Members and elements become part-selects of it during lowering. Net names stay those of the RTL variable with the bit index (`m_a[4]` for `m_a.valid` in V01), so names are preserved and nothing is removed. Mistakes are reported: unknown type, unknown package, a member a struct does not have. **Interfaces and modports** are flattened into ordinary signals:
- An instance `bus_if b();` gives one net per interface signal, named `b.v`, `b.d[3:0]`. It uses the same scope mechanism as generate blocks, and interface parameters can be overridden.
- A port `bus_if.m p` expands into one port per signal of modport `m`, named `p.v`, `p.d`, each with its modport direction.
- A generic port `bus_if p` (no modport) takes each signal's direction from use. A signal the module assigns, or passes to a child port that drives it, is an output; any other signal is an input.
- A connection `.p(b)` or `.p(b.m)` expands per signal.

Nets and flops keep their RTL names. For example, the flop behind `p.v <= ...` in instance `u_p` is `u_p.p.v`. Corpus cases V02 (modports) and V03 (generic ports) give identical findings. An unknown interface or modport is reported (HDL-E01).

Unpacked structs, unions, assignment patterns, interface arrays and virtual interfaces are still reported as unsupported (HDL-E02). Deep fuzz (60 mutants per file, including the SV files): no panic or hang.

### 2.4 Slow crossing oracle (`crates/q3acdc-app/tests/oracle.rs`, P0-VER-01)

A naive extractor written from the definition in spec §8.6, not from the engine. For every sequential destination it enumerates every combinational path backward from each data pin, with no visited set, no phase-1 filter and no sharing between destinations. It then classifies the leaf each path reaches: flop clocks, input-port domain, blackbox, or quasi-static net. A pair `(source, dest)` is kept when the domains are asynchronous. The set of pairs must equal the engine's crossing list:
- corpus: 60 of 64 cases reach the CDC analysis (the rest stop on input errors by design); 114 crossings, all equal;
- 40 random gate netlists of up to 2,000 cells (largest 1,678). They have 2–4 clocks plus a generated clock, input ports with and without a domain, muxes with constant and live selects, enable flops, physically exclusive clocks, quasi-static nets, data-hold flops and flops with asynchronous resets. 5,164 crossings, all equal; the runs use 1–4 threads.

The oracle found one engine bug. A quasi-static (`q3_cdc_static`) net driven by logic is a source of its own in the cone walk (CDC-Q01), but the phase-1 filter did not mark it as a source. When everything feeding that net was in the destination's domain, the filter skipped the destination and the CDC-Q01 crossing was lost. Phase 1 now marks such nets as asynchronous sources.

## 3. Formal checks and certification

- **Semantics**: each step has a free tick for each (clock, edge) pair, and asynchronous reset/set can act at any step. A proof therefore holds for **every** frequency ratio and phase. The initial state takes the async reset values.
- **Property** (`at_most_one_change`): at most one bit of the source register changes per step, outside async reset. It is applied to every bus of ≥ 2 bits that is synchronized bit by bit.
- **Certification** (`formal_certify on`, the default): a `Proven(k)` verdict rests on k BMC base queries plus one induction query. Each query is written out as a standalone CNF, solved again by a fresh solver with DRAT output, and checked by `q3acdc-check`, which shares no code with the solver. On success, F01 says "N DRAT proof(s) independently checked". On failure the tool reports **CDC-F04** (warning) instead of F01.
- Example (R13, 4-bit gray): proven at k = 2, with 3 proofs certified.
- **PDR** (`q3acdc-mc/src/pdr.rs`) runs when k-induction ends Unknown. One two-frame unrolling; frames are activation-literal clause sets; cubes are shrunk by SAT-based lifting and generalized with the assumption core and literal dropping (kept disjoint from the initial state); clauses are pushed forward until two frames agree. The invariant is certified through three kinds of obligations: initiation (Init ∧ g UNSAT), consecution (Inv ∧ T ∧ g′ UNSAT) and safety (Inv ∧ bad UNSAT). A PDR counterexample is reported only after BMC from reset reproduces it at that depth. R15: proven, 183 DRAT proofs, about 0.7 s.

### 3.1 Combinational glitch check (`SAFE_COMB`, `q3acdc-mc/src/comb.rs`)

The structural ternary check reports CDC-G01 whenever a gate in front of the first stage has two inputs carrying the crossing value. For a **single** crossing source this is now decided exactly. The other leaves of the cone are stable (destination-domain flops settle before the sampling edge; constants and quasi-static nets do not move). A static hazard is possible exactly when, for some stable values, the output is the same for x = 0 and x = 1 but ternary simulation with x = X gives X. Each cone net gets two binary variables (x = 0, x = 1) and a dual-rail ternary pair. Gates are simulated as written and a multiplexer as its AND-OR structure, so the check is conservative.
- UNSAT: the proof is re-solved with DRAT output and checked by `q3acdc-check`. Only then does the crossing become S01 with verdict **`SAFE_COMB`** and the message "no static hazard for any stable input: SAT, DRAT proof checked".
- SAT: G01 stays and names the stable values that cause the glitch, for example "static hazard when e=1, f=1".
- Clock gates, loops, cones over 4,000 cells or an exhausted budget (20,000 conflicts): G01 stays.
- Sources from several domains (or several sources) are not checked: those stay G01/M01.

The check runs only on these reconvergent cones, so the 1M-cell benchmark is unchanged.

### 3.2 Incremental analysis (`--cache <dir>`, `q3acdc-app/src/cache.rs`)

Two caches in one directory, plain files, std only. Every key includes the tool build id.
- **Whole run**: the four rendered reports (text, JSON, HTML, SARIF) and the exit code, with the list of files the run read: manifest, every input and every `include`d file, each with the fingerprint of its raw bytes. Raw bytes are used rather than tokens because reports contain line numbers. If every file is unchanged, the reports are written back byte for byte without parsing or analysis. 1M-cell design: **4.3 s → 0.19 s** end to end, including hashing the 64 MB netlist. Runs with input errors are not stored.
- **Formal results**: each bus verdict (with its certification result) is keyed by the canonical structure of its model: registers, gates, pin roles, tick keys and constants, with net ids replaced by their rank among the model's nets. Equal keys therefore mean the same computation, and the report text, rebuilt from the stored verdict, is identical. An edit elsewhere in the design keeps the proof. R15 after an edit: 0.66 s → 0.10 s.
- A damaged or unreadable entry is a miss, never an answer. Entries are written to a temporary file and renamed into place.
- Tests (`tests/cache.rs`): with and without the cache, warm and cold, all four outputs are identical. After an edit that shifts every line, the result equals a fresh run. A damaged entry falls back to a full run.
- Limitation: a new file that would shadow an `include` earlier in the search path is not noticed until the including file or the manifest changes.

New manifest options: `formal on|off`, `formal_depth 1..64` (default 8), `formal_budget ≥100` (conflicts, default 20000), `formal_certify on|off`.

### 3.3 Block models (`q3acdc model`, `q3acdc-sir/src/blockmodel.rs`)

A block is analyzed once with its own manifest and SDC; `q3acdc model <manifest> --out blk.q3model` then writes an interface logic model (ILM) of it. A parent manifest lists the model with `model "blk.q3model"`; every instance of that module is then elaborated from the model instead of from the RTL or netlist, and gets a MODEL-I01 note.

What the model keeps, with RTL names unchanged:

- the logic from each input port forward to the first flops, and Q→D chains from those flops up to 8 deep (so a synchronizer behind an input stays whole);
- the logic from each output port backward to the flops that drive it;
- the full fan-in of the clock, reset, set, enable and gate pins of every kept cell (clock gates, generated resets);
- every input of a kept gate.

A kept flop whose D driver was dropped gets D tied to its own Q (a boundary register). Nets that lost loads feed one `$model_sink` black box, so nothing kept is seen as unloaded. The file stores the block's own finding counts, the SDC name of every object, and source locations relative to the model file (rebased to the parent's manifest when loaded).

Checks:

- `tests/blockmodel.rs`: the committed `corpus/p1/M01/blk.q3model` is what the tool builds today, the text form round-trips, and the output is the same for 1 and 2 threads;
- the run through the model (M01) reports nothing that the flat run (M02) does not, and keeps every flat crossing that touches the parent;
- a truncated model, a bad net id or a bad header gives exit 2 with MODEL-E01; a port missing from the model or a width mismatch is NET-E04;
- H01 (two blocks) run through two models gives the same findings as the flat run, plus the two MODEL-I01 notes.

Limits:

- crossings entirely inside the block are reported only by the block's own run (its counts are in the model's `summary` line);
- a clock generated inside the block needs its constraint in the parent SDC;
- reconvergence that joins deep inside the block is outside the model.

### 3.4 GUI view models (`crates/q3acdc-view`)

Everything the screens show is computed in `q3acdc-view` with std only. The GPUI crate `q3acdc-gui` only draws these models and passes user input back to them.

**`q3acdc-gui`** (`crates/q3acdc-gui`, GPUI 0.2.2 from crates.io, Apache-2.0). It is a Cargo workspace of its own, excluded from the core workspace, so the core and its `Cargo.lock` stay std-only. Build it with `cargo build --release --manifest-path crates/q3acdc-gui/Cargo.toml`; the dependency build takes about 850 MB.

Usage: `q3acdc-gui <manifest.q3acdc | report.json> [--waivers <file>] [--tab <name>] [--select <dest>]`. A manifest is analysed in-process, which enables the schematic; a report JSON opens any saved run (corpus, CI, a colleague's report).

The window draws its own menu bar, because GPUI shows native menus only on macOS. The bar holds the Q3ACDC logo (`assets/logo/q3acdc-gui.png`, built into the binary with `include_bytes!`) and a **Help** menu with five pages: Quick guide (also F1), Keyboard shortcuts, Verdicts and colours, Command line, and About Q3ACDC. A page opens in a dialog over the window; Esc, Close or a click outside closes it. The window title is `Q3ACDC — <input path>`. Checked on Windows on 2026-12-10.

| Tab | What it shows |
|---|---|
| Crossings | the crossing browser: text filter, verdict filters, sortable columns. The detail panel shows the template certificate, the findings, the source window at the destination, a button to the schematic, and the waiver editor |
| Findings | the finding list with severity filters. The detail panel shows objects, the waiver, source windows, a link to the counterexample waveform, and the waiver editor |
| Clock map | clocks and the crossings between them; an edge is red when any crossing on it is unsafe |
| Templates | the template certificates the report uses, with how many crossings inherit each |
| Waveform | the CDC-F02 counterexample as square waves, with the failing step shaded |
| Schematic | the fanin cone of the selected destination: sources in another domain have a red border, a dot gives the metastability taint, feedback wires are orange |

The waiver editor takes a reason from the keyboard (typing, paste, backspace, Enter/Esc), validates the line, previews how many findings of the report it would waive, and appends it to the `--waivers` file.

Checked on Windows by running it and taking screenshots of every tab:
- R04: the crossing browser and detail with the `nff:2` certificate and its source;
- R04 and R12: schematics. R12 shows the data-hold mux with its feedback, and the S05 capture clean;
- C11: the 8-bit counterexample;
- R12: the clock map and templates;
- R12 waiver editor: a reason was typed and appended. The file received `q3_cdc_waive -rule CDC-S05 -from src -to cap -reason {...}`, and the test file was then removed.

The GUI has not been built on Linux (it needs the GPUI crates downloaded there).

| Screen (brainstorm §7) | Model |
|---|---|
| Crossing browser (P1) | `Report::crossing_view`: filter by text, verdict, rule or clock; sort on any column (names in natural order: `q[2]` before `q[10]`; verdicts worst first); `grouped` folds a bus into one node with its violation count; rows are indices, so a selection survives a new filter |
| Finding list | `Report::finding_view`: severity, rule glob, text, show or hide waived |
| Source view (P1) | `SourceLoc::parse` (`file:line:col`, the file may hold `:`), `SourceWindow::open` (lines around the location, relative to the manifest folder); `Report::location_of_crossing` jumps from a crossing to its source |
| Clock map (P1) | `ClockMap::build`: one node per clock, one column per clock root with its generated clocks below; non-clock sources (async inputs, blackboxes) get nodes of their own; edges carry crossing and violation counts and the relation |
| Waveform witness (P3) | `Finding::witness` → `Witness`: `segments` (value runs per signal), `failing_step`, `changed_at` (signals that flip at a step), `bus_values` (a bus as hex per frame) |
| Cone schematic (P3) | `q3acdc cone <manifest> --to <cell> [--json <file>] [--max-cells <n>]` (library: `q3acdc_app::cone::cone_json`) writes the fanin cone of one destination (`format` "q3acdc-cone"): cells with type, role (dest, logic, source), domain, clocks and location; edges with pin and net. The cone is computed when the user opens a schematic, so reports stay unchanged. `Schematic::parse` lays it out: column = longest path to the destination, sources in the leftmost column, rows by barycentre of the cells they feed. Sources in another domain are flagged `crossing`. The destination's own output feeding its cone (hold or enable loop) is a `feedback` wire |
| Waiver editor (P3) | `WaiverDraft::for_finding` / `for_group` (bus bits become `\[*\]`), `validate`, `preview` (same matching as the checker), `to_line` (Tcl-quoted, names escaped for the glob), `append_to` |

Tests (`crates/q3acdc-view/tests/corpus.rs`): all 64 corpus results open. Every sort is a permutation and every filter a subset; group counts add up; all 273 report locations open in the source view on the right line; the clock-map edges carry all 114 crossings. For the 7 corpus cases with a violation on a bus bit, the drafted waiver for that one finding, and the waiver for its whole group, are re-run through the checker. The checker accepts each line and waives exactly the findings the preview listed.

Witness in the report: a CDC-F02 finding (a bus that can change several bits in one update) now carries `"witness": {"frames": n, "signals": [{"name", "values": "0110"}]}`. Frame 0 is the reset state, and the property fails between the last two frames. Signals are the bus registers, then the other registers of the cone, then its free inputs. Registers are named by instance, as in findings. `q3acdc_mc::at_most_one_change_trace` replays the BMC to the failing step with the same clauses and reads the SAT model. The trace is therefore the same with or without `--cache` and for any thread count, and reports without F02 are unchanged byte for byte (1M, 2M and 10M references equal). Test: each of the 5 corpus F02 findings has a witness in which two or more bits of the bus change at the failing step.

Schematic test: the cone of every crossing destination in the corpus (110 cones, 274 nodes) lays out with each crossing source as a source node. Every wire runs left to right except feedback wires, which come only from the destination itself.

These tests found two bugs, now fixed:
- `q3acdc-text::json::parse` read only integers and so rejected the report's own decimals (MTBF `log10_years`). It now reads fractions and exponents into `Json::Num`, keeping the text as written.
- Manifest paths: an absolute path (`C:/x/y.v`, `/x/y.v`) was glued under the manifest folder (on Windows it became the drive-relative `C:x/y.v`). Spec §3.1 only makes *relative* paths relative to the manifest. `join_rel` now keeps absolute paths as they are.

### 3.5 Synchronizer scheme rules (`q3acdc-cdc/src/schemes.q3rules`, `scheme.rs`)

The first stage of every crossing is classified by rules rather than by hand-written code. Each rule is a tree pattern over a small labelled view of the destination: cell kind (`FLOP`, `LATCH`, `SYNC`, `OTHER`), enable (`ACTIVE`, `INACTIVE`), and what drives D through buffers (`MUX2` with select `LIVE`/`CONST` and inputs `SELF`/`SIG`, or `SIG`). `@ctl` binds the control net of a data-hold capture:

```
scheme hold     FLOP(E=ACTIVE@ctl)
scheme hold     FLOP(D=MUX2(S=LIVE@ctl, A=SELF))
scheme hold     FLOP(D=MUX2(S=LIVE@ctl, B=SELF))
scheme latch    LATCH
scheme lib_sync SYNC
scheme nff      FLOP
scheme none     _
```

The rules compile into a deterministic bottom-up tree automaton. The state of a node is the set of pattern sub-terms matching it, computed only from its label and its children's states. Transitions are added lazily, one per new (label, child states) pair, per thread. A run is linear and never backtracks. The first matching rule wins, and a top-down pass over that rule reads its bindings. Rule-file errors name the line. Adding a scheme means adding a rule, plus an action in the analysis for a new scheme name.

Equivalence with the recognizer it replaced: `scheme_oracle_check` compares the rules and the old code on every sequential cell. They agree on 372 cells of the corpus and on 2,668 cells of 40 random netlists. The random netlists now include data-hold flops (a mux feeding the flop's own Q back to D, select live or constant, on either input). The 1M, 2M and 10M reports are byte-identical, and the CDC phase time is unchanged (10M: 4.0 s).

Still procedural: the NFF chain length and the S03/S04 checks inside the synchronizer window (`walk_chain`). MCP qualification (whether the control is itself synchronized) and gray-bus detection are also still in the analysis code.

### 3.6 Metastability taint (`q3acdc-cdc/src/taint.rs`)

Every net carries τ ∈ {clean ⊑ settled(k) ⊑ meta} (one byte). One reachability pass, σ (`taint::reach`), answers "which seeds reach which sequential element through logic" for every rule that asks it.

| Part | Rule |
|---|---|
| `meta` sources | the three of brainstorm §3.4. **CDC:** the element capturing each crossing. A data-hold capture qualified by a synchronized control (S05) is not a source, because its data is stable when sampled. A library synchronizer cell absorbs its own stages. **RDC:** the receiver of each reset domain crossing (RDC-C01). **Glitch:** a cone that can glitch feeds the first stage of a synchronizer, which is a CDC capture and therefore `meta` |
| Logic | joins its inputs: the worst value wins |
| Absorption | each flop stage: meta → settled(1) → settled(2) …; clean once the capture plus k stages reach the destination's minimum stages |
| σ | starts at the given seed cells and flows through combinational cells (and clock gates, when asked); merged as small sorted sets per net, with no path enumeration. A seed does not reach itself |
| R01 (reconvergence) | σ seeded with the last stage of each recognised synchronizer: a sequential element whose data inputs carry two or more members (same exclusions as before: synchronizer stages, one gray bus). This replaces the per-synchronizer search |
| RDC-C01 (reset domain crossing) | σ seeded with every element an asynchronous reset can clear, through combinational cells only: a same-clock receiver `c` with source `s` in σ(c) is a crossing when a reset of `s` does not clear `c` (the smallest such reset is named, as before). This replaces the per-reset forward search |

τ is a monotone fixpoint over the whole design, so it terminates even through loops. RDC runs after CDC; its receivers raise τ from the CDC fixpoint (`Taint::raise`), which is exact because τ only rises. `q3acdc cone` writes τ per cell (`"taint"`), and the schematic model reads it for colouring.

Checks:
- On the corpus and on 40 random netlists, for all 115 recognised chains (62 + 53): the capturing flop is `meta`, the last stage of every S01 chain is `clean`, and the last stage of every S02 chain is not.
- RDC-C01: an oracle in `oracle.rs` searches forward from every resettable element, depth first, with no sharing between sources. It finds the same (source, receiver) pairs as σ: 2 in the corpus and 1,183 in the 40 random netlists, which now also contain flops reset by two ports or by their AND. Every receiver is `meta`.
- The corpus R01 and RDC-C01 cases give the same findings; the 1M, 2M and 10M reports are byte-identical.
- Cost at 10M cells: τ 0.2 s and σ 0.4 s, run on two threads side by side (sequentially with `--threads 1`). The CDC phase went from 4.0 to 4.9 s; peak memory is unchanged at 2.78 GB.

Glitch: whether a cone can glitch (G01) is still decided on the backward cone by the ternary check and, for one reconverging source, by SAT (§3.1). That decision is exact, which a lattice value is not; its result enters τ as the `meta` first stage. The RDC reset-source rules (A01, A02, S01, G01) look at reset pins, not data paths, and stay in `rdc.rs`.

### 3.7 Template proofs (`q3acdc-app/src/templates.rs`, `q3acdc templates`)

Brainstorm §3.3 and §5 item 6: every synchronizer scheme a safe crossing rests on is a *template*. Each template is proven once by `q3acdc-mc` (k-induction). Each UNSAT obligation is then re-solved with DRAT output and checked by the independent checker. The certificate is keyed by a 128-bit hash of the template: its source rule, netlist, constraints and property. Every safe crossing (`SAFE_STRUCT`, `SAFE_COMB`) names its template in the report (`"template"`), and the report lists the certificates it uses (`"templates"`).

| Template | Where it comes from | Property proven |
|---|---|---|
| `nff:N` (N = 2…) | the `nff` rule plus the chain walk: N flops on one clock, nothing between the stages | stage 1 is a free input, because a metastable flop may show any value at any time. Every later stage changes only on a destination clock edge, and only to the value of the stage before it. Metastability therefore stays in stage 1 |
| `rule:i` (hold) | scheme rule i, translated to a netlist by the rule compiler (`Rules::template_netlist`) | some value of the control `ctl` freezes the captured value. Rules 1 and 2 hold at `ctl = 0`; rule 3 holds at `ctl = 1` |
| `lib_sync` | a library cell declared as a synchronizer | assumed, not proven: the cell's inside is not modelled. The report says `"status": "assumed"` |

**Why an instance inherits the proof.** Everything a template leaves open is a free input that is chosen again at every step. This covers:
- the data input;
- any pin the pattern does not fix: an unmentioned enable becomes a free enable;
- the first stage of a chain.

A free input can take any value an instance's logic can, so the template's behaviours include every instance's. A safety property of the template therefore holds for the instance. Only the structure fixed by the pattern must match, and the automaton and the chain walk establish that.

These properties are one-step invariants (k-induction depth 1). The proofs are small: all templates up to 8 stages take milliseconds, and 2 ms at 10M cells, where only `nff:2` is used. They have teeth: a unit test shows that an inverter between two stages, and a "hold" whose recirculation is broken, are refuted with counterexamples.

Checks:
- Unit tests (`templates.rs`): every template up to `nff:8` is proven, with a DRAT proof per obligation; the hold rules freeze on the expected value; broken structures are refuted; the hash changes with the template; a written bundle passes `q3acdc-check`.
- `oracle.rs`: every safe crossing of the corpus (68) and of 40 random netlists names a template whose certificate is proven, or assumed for `lib_sync`, and whose stage count matches the instance.
- `q3acdc-view`: every safe crossing of every corpus report opens with its certificate (`Report::template_of`).
- The 1M, 2M and 10M reports equal the previous ones once the new `template`/`templates` fields are removed. 1 and 8 threads give byte-identical reports.

`q3acdc templates --out <dir>` writes, per template, the netlist, the constraints, `certificate.json` and every `obligation_<k>.cnf` with its `obligation_<k>.drat`. `q3acdc-check` verifies those files on its own ("s VERIFIED").

### 3.8 Accellera CDC 1.0 IP abstractions (`q3acdc-sdc/src/accellera.rs`, `q3acdc-cdc/src/ip.rs`)

The standard is "IP Abstraction for Clock and Reset Domain Crossing Integration 1.0" (Accellera, March 2026). It was downloaded with the owner's approval and is kept outside the repo. The tool implements it from the text; none of its text is copied.

**Tcl format (clause 6).** The reader supports all six commands in the `accellera_cdc` namespace:
- `set_module`
- `set_param` (or `set_parameter`)
- `set_port`
- `set_clock_group`
- `set_reset_group`
- `set_reset_assertion_sequence`

It also handles:
- Continuation lines, `;` and comments.
- Braced lists, a positional name or `-name`.
- Ranges with parameters (`{RegA[MSB:LSB]}`, `W-1`), concatenations and a leading unpacked range.
- Override on a repeated `set_port` (the last value of each attribute wins).

It validates every port attribute of clause 4 and its value set.

The errors of clause 6 are input errors ACC-E01…E10, so the run stops with exit code 2:
- no module set;
- no name given;
- an unknown attribute or value;
- an attribute that does not apply to the type;
- a bad range;
- a clock group naming a port that is not a clock;
- a group name used twice;
- two abstractions of one module.

Commands outside the namespace are ignored (ACC-W01). A mandatory `-polarity` that is missing gives ACC-W02, and a reference to an undeclared clock or reset gives ACC-W03.

**Import (manifest key `accellera "ip.tcl"`).** A module with an abstraction becomes a blackbox. Its pins take the declared directions, the widths come from the instance, and any definition of the module in the RTL is ignored.

Before the analysis:
- An output with `-associated_from_clocks` becomes a crossing source in the clocks that the instance's clock pins are connected to. The engine then checks the captures in the top level like any other source.
- `-cdc_static`, `-constant` or `-ignore` make the output quasi-static.
- The net on an `async_reset` input is a reset root, so the reset synchronizer in front of it is recognised.

After the analysis, every input pin is checked against its `-associated_to_clocks`:

| Rule | Severity | When |
|---|---|---|
| ACC-E20 | error | a source asynchronous to the pin and no internal synchronizer declared |
| ACC-E21 | error | the same for an `async_reset` pin |
| ACC-I20 | info | the pin declares `-logic internal_sync` |
| ACC-I21 | info | the data pin is qualified by a `-type cdc_control` port (`-cdc_control`, or `-associated_inputs` of the control) |
| ACC-W23 | warning | combinational logic in front of an internal synchronizer |
| ACC-W26 | warning | two or more bits of one bus synchronized one by one inside the IP, without `-hamming1` and without a control |
| ACC-E22 / ACC-W20 | error / warning | a declared `-constant` is tied to the other value / is not constant |
| ACC-W21 | warning | a clock pin is reached by no clock |
| ACC-W22 | warning | a data pin has no `-associated_to_clocks` |
| ACC-W24 | warning | a clock group of the IP is connected to asynchronous clocks |
| ACC-W25 | warning | a pin has no `set_port` |
| ACC-W27 | warning | RDC into a pin (clause 5): a source element is cleared by a reset that is not in the pin's `-associated_to_reset` or in its `set_reset_group` |
| ACC-I22 | info | the same RDC, but the pin declares `-rdc_control` (scenario 4) |
| ACC-E23 | error | an `rdc_control` pin is generated in another reset domain than its receiving logic (structural requirement a) |
| ACC-E24 | error | an `rdc_control` pin is derived from an asynchronous reset (structural requirement a) |

An `internal_sync` pin resolves the RDC (scenario 1). The singular spelling `-associated_from_clock` used in the clause 5 examples is read as the plural form (ACC-W04). `-blocking_polarity` also accepts `low`/`high`, as those examples write it.

A virtual clock (`-type virtual_clock`) is internal to the IP and is taken as asynchronous to every source.

**Export (`q3acdc abstract <manifest> [--out ip.tcl]`).** This writes the abstraction of the top of an analysed block:

| Port kind | What is written |
|---|---|
| Clocks | `-type clock` |
| Resets | `-type async_reset`, with `-polarity` from the reset pins it drives and `-associated_to_clocks` |
| Data inputs | `-associated_to_clocks` and `-associated_to_reset` of the receiving elements |
| Inputs whose every crossing is safe | `-logic internal_sync` |
| Inputs with an input delay | `-associated_from_clocks` |
| Static inputs | `-cdc_static` |
| Constant inputs | `-constant` |
| Inputs with no load / with loads that reach nothing | `-ignore hanging` / `-ignore blocked` |
| Feedthrough inputs | `-associated_outputs` |
| Data outputs | `-associated_from_clocks` and `-associated_from_reset` of the driving elements, and `-logic combo` behind logic |

In addition:
- Clocks that are not defined on a port are written as virtual clocks.
- Synchronous clocks are written as clock groups.
- The bits of a bus are merged when their attributes are equal.

**SVA (clause 8, `q3acdc sva <ip.tcl> [--out ip_sva.sv]`).** This writes one checker module and one `bind` per module of the abstraction. Port widths are `$bits` of the bound instance, so an abstraction without ranges is enough.

The assertions run on the destination clock and its `-sampling_edge`, and are disabled while the port's receiver reset is asserted:

| Attribute | Assertion |
|---|---|
| `internal_sync` | a change is held for the two following destination cycles (four edges, §8.2) |
| `hamming1` | `$onehot0` of the change |
| Data qualified by a control | stable `-cdc_control_setup` cycles before the control enables the crossing and `-cdc_control_hold` cycles after it disables it (§8.3); a negative margin gives a comment and no assertion |
| `-cdc_static` | `$stable` at each clock edge |
| `-constant` | a deferred immediate assertion |
| `set_reset_assertion_sequence` | the order of the resets |
| `-type rdc_control` with `-rdc_data_from_reset` | in the blocking state (`-blocking_polarity`) when that reset is asserted (clause 5, requirement b) |

**Tests:**
- Parser, writer, ranges and errors: 4 unit tests, plus 2 SVA unit tests.
- Corpus case `p1/A02` (clause 5): ACC-W27, ACC-I22 and ACC-E21 in the good integration; ACC-E23 and ACC-E24 in the bad one.
- Corpus case `p1/A01`, with three manifests:
  - the IP block alone;
  - the top with the IP's RTL (flat);
  - the top with the exported `ipb.tcl`.

  The abstract run gives the same verdicts as the flat run: ACC-E20 on `bus` where the flat run has CDC-U01 into `q_b`, ACC-I20 on `d_sync` where it has CDC-S01, and CDC-U01/S01 identical on the IP outputs. The slow oracle also knows the declared output domains.
- `tests/accellera.rs` (8 tests):
  - the export is byte-identical to the checked-in `ipb.tcl` and reads back unchanged;
  - removing `internal_sync` gives ACC-E20;
  - a wrong clock group gives ACC-W24;
  - output domains follow the abstraction;
  - constants, undescribed pins and missing clocks are reported;
  - format errors stop the run;
  - ACC-W26 (but not with `-hamming1`);
  - ACC-I21;
  - SVA of the checked-in abstraction;
  - `set_reset_group` removes the RDC.

**IP-XACT form (clause 7, draft).** `q3acdc ipxact <ip.tcl> [--out file.xml]` writes an IEEE 1685-2022 component with the clause 7 vendor extensions. The element structure follows the schema figures 31 to 37:
- each port carries `accellera-cdc:wire/wireCDCDef` with one of `data`, `clock`, `asyncReset`, `cdcControl` or `rdcControl`;
- references are `clockPortReference`, `resetPortReference`, `inputPortReference` and `outputPortReference`;
- clock groups go in `accellera-cdc:component/componentCDCDef/clockGroups`;
- virtual clocks and resets are `phantom` ports; the clock, reset and data qualifiers are set.

The standard publishes no namespace URI and no XSD for the `accellera-cdc` prefix. The file therefore uses the placeholder `urn:q3acdc:draft:accellera-cdc:1.0` and says so in its header. Attributes that the clause 7 schema has no element for (for example `-hamming1`, `-cdc_control_setup`/`_hold`, reset groups and assertion sequences) are kept in an XML comment, never dropped. The Tcl form stays the complete description. Golden file: `corpus/p1/A01/ipb.xml`.

**SVA in a simulator.** Corpus case `p1/A03` binds the SVA of an abstraction that uses every assertion kind to a closed box and simulates it with Verilator 5.050 (`corpus/p1/A03/sim.sh`):
- `tb_ok.sv` meets every attribute: 0 failures;
- `tb_bad.sv` has one violation per kind: each of the 9 assertions fails first at the expected time (`expected_bad.txt`).

The simulation found and fixed two generator bugs:
- Verilator rejects `$stable(x) [*N]`, so the run is now written as `$stable(x) ##1 $stable(x)`;
- the hold check used `|=>` and missed data changing on the same edge the control drops. It now uses `|->`, symmetric with the setup check.

A test keeps `p1/A03/ipc_sva.sv` equal to what `q3acdc sva` writes.

## 4. Benchmark (same machine and design as P0)

> Note: while these measurements were taken, the machine was also running other heavy applications. Identical runs varied by up to 2×, so the numbers below are best-of-several or ratios, not absolute values.

1M cells (`q3acdc-bench gen --cells 1000000 --domains 8`), 8 threads, `Q3ACDC_TIMING=1`:

| Phase | P0 | Start of P1 | Now (best of 8) |
|---|---|---|---|
| parse | 1.92 s | 2.20 s | 0.49 s |
| elaborate | 4.38 s | 4.53 s | 1.57 s |
| domain | 0.18 s | 0.15 s | 0.13 s |
| cdc | 0.75 s | 0.81 s | 0.57 s |
| rdc | — | 0.05 s | 0.05 s |
| mtbf | — | (in finish) | 0.01 s |
| finish (report) | 0.61 s | 0.43 s | 0.07 s |
| **total** | ≈ 8.4 s | ≈ 8.2 s | **2.93 s** (best single run; sum of per-phase minimums 2.89 s) |

Measured with other applications holding the 12-thread CPU at about 45 % load; single runs range from 2.9 s to 3.8 s.

The report from 8 threads is byte-identical to the one from `--threads 1`, which uses the sequential parser.

RDC, MTBF and the formal pass add almost no time. The generated netlist has no multi-bit bus synchronized bit by bit, so formal does not run on it.

**Frontend work in this phase.** The changes, what they did, and the conclusion:
- *Zero-copy streaming lexer*: tokens borrow `&str` from the source and the parser takes them on demand instead of building a token array (23M tokens ≈ 740 MB). Parse went from 2.1 s to 1.8 s (best of 5). Reports are byte-identical.
- *Parallel lexing (tried, then removed)*: split at safe newlines into fixed 1 MB chunks. **No gain**, because the work is memory-bound (writing and merging the token array), not CPU-bound.
- *Elaborate, round 1*: borrowed pin and type names (`Cow<'static, str>`), one hash lookup per name, and a small vector instead of a per-primitive `HashMap`. The effect was within measurement noise.
- *Elaborate, round 2*: net names stored flat (one entry per raw net, grouped by counting sort instead of one `Vec` per net plus a `HashMap` for roots); symbol-table keys borrowed from the AST (`&str`, pre-sized); connections of a single-element instance moved instead of cloned, with pin names and locations borrowed; the net and cell name indexes built on two threads. Interleaved A/B against the previous binary on the same machine: **elaborate 4.3–5.2 s → 2.6 s**. Reports are byte-identical, including across 1 and 4 threads.
- *Chunked parallel parsing*: a file of 4 MiB or more is cut after statement-ending `;` about every 1 MiB. `statement_cuts` skips `;` inside comments, escaped identifiers and ignored directive lines. Each chunk is parsed on its own thread into fragments (module header, items, `endmodule`), which are merged in file order. On any lexical or syntax error, or a fragment that cannot be placed, the tool reparses the whole file sequentially, so the diagnostics are exactly the sequential ones. The fingerprint of the token stream copies runs of bytes in bulk. Together, parse went from 1.6 s to 0.45 s. A unit test (`parallel_parse_matches_sequential`) compares the AST and diagnostics on a 6 MB, 6-module input, with and without an error.
- *Elaborate, round 3*: primitive cells carry a `&'static PrimDef` instead of looking the primitive up by name again for each pin; 2.6 s → 2.0–2.2 s.
- *Round 4 (to reach ≤ 3 s)*, each checked byte-identical against the `--threads 1` reference report:
  - **Sorting findings**: `sorted_findings` rebuilt a five-string key on every comparison (≈ 2.5M allocations for 75k findings). Keys are now built once. "finish" 0.5 s → 0.07 s; the JSON, text, HTML and SARIF writers use the same function and gain too.
  - **CDC phase 1**: one flat bitset array instead of one `Vec<u64>` per net, cloned at every propagation step. 0.28 s → 0.15 s.
  - **CDC groups**: the sort comparator used `.then(a.id.to_hex()…)`, which builds two hex strings on every comparison. It now compares the ids directly (fixed-width hex orders exactly like the `(u64, u64)` pair).
  - **Name indexes**: `Sir::net_by_name` / `Sir::cell_by_name` are now methods over a compact open-addressing index of `u32` ids with 32 hash bits per slot. Lookups compare against the names the S-IR already stores, so building it clones no strings (it used to clone 3M). Index build 0.3 s → about 0.1 s. A repeated net name still maps to the last net and a repeated cell name to the first, as before.
  - **Elaborator**: single bits stored inline (no `Vec` per net or per connection); a symbol table holding small entries (name → index); connections passed through without a copy when every width fits; `format!` replaced by plain concatenation on the hot names; a fast path for nets with one name.
- **Current status (1M cells, 8 threads)**: **2.93 s**, target met. What remains is spread out: elaborate 1.6 s (hash lookups and per-name strings), parse 0.5 s, cdc 0.6 s. Name interning (u32 ids from the parser through the S-IR) is the next step for 10–100M cells.

**Name ids through the frontend (2026-12-08).** Measured A/B against the binary built just before this work, interleaved run by run on the same machine (other applications were loading the CPU, at times to 100 %), best of 8 runs, 1M cells, `--threads 8`, `Q3ACDC_TIMING=1`:

| | Before | After |
|---|---|---|
| parse (pass 1 of the streaming parse) | 0.27 s | 0.25 s |
| elaborate (includes pass 2 of the parse) | 1.28–1.33 s | **0.75–0.77 s** |
| domain + cdc + rdc + mtbf + finish | 0.40 s | 0.40 s |
| report (building and writing the JSON; not timed before) | ≈ 0.4 s | 0.33 s |
| **wall time, `--quiet`** | 2.44–2.46 s | **1.47 s** |
| **wall time, `--quiet --json`** | 2.44–2.54 s | **1.80 s** |
| wall time, `--threads 1` (best of 3) | 3.49 s | 2.71 s |
| peak memory, 8 threads / 1 thread | 383 / 290 MB | **288 / 258 MB** |

The JSON report of the 1M design is byte-identical to the old binary's, at `--threads 1` and `--threads 8`; so is the 2M report. The changes:
- **One interner for the tool** (`q3acdc-base::intern`): `Names` (string arena) and `Interner`/`Sym` moved there from the S-IR, which re-exports them. The interner stores each name once, in the arena; its table holds 8-byte slots (id and 32 hash bits) and compares against the arena. Ids are numbered in order of first interning, never by hash.
- **Name ids from the parser**: `Expr::Ref` carries an `id` (`NO_ID` when absent). For the top module of a streamed netlist, each parse chunk numbers its references on its own worker thread, then the chunks' names join one global numbering in chunk order (`TopStream::number_refs`). The ids follow the source order of first use, so they never depend on the thread count. A unit test checks that equal names get equal ids, numbered by first use, and that the AST is otherwise unchanged.
- **The elaborator indexes, it does not hash**: for a streamed top, the symbol table is a vector indexed by name id. Only the first use of a name looks up the (small) table of declared ports and nets. An implicit net is recorded in the vector as its net id and never enters the hash table. The paths without ids (RTL, small or several netlists, submodules) are unchanged.
- **No temporary strings or lists per instance**: the parser's identifiers borrow from the source (it used to allocate a `String` for each, about 8 per instance). In the elaborator, instance and implicit-net names go straight into the arenas (`Names::push_cat`, a reused name buffer), primitive pins are built in a fixed array, and each instance type is resolved once per type name rather than per instance. An implicit net costs two hash probes instead of four.
- **Reports are built only when written**: `check` used to build the text and the pretty JSON even with `--quiet` and no `--json`. `Q3ACDC_TIMING` now also prints a `report` line.

What did not change, and why:
- **Hierarchical names are not stored as parent + leaf.** The S-IR already names cells, instances and nets by `u32` index into string arenas (§4.1), so the consumers of the `Sir` name API (SDC object queries, CDC, report, app) did not need to change. Storing parent + leaf would save memory only on deep hierarchies, and every `&str` accessor would have to build a string.
- **No further parallelism.** The target was already met, so the finish step of elaboration (0.1 s) stays sequential.

What remains on the 1M run: the elaborator's per-instance loop (≈ 0.65 s, sequential), cdc 0.24 s, the JSON report 0.33 s.

### 4.1 Memory (toward 10–100M cells)

At 10–100M cells, memory limits the run before time does. `Q3ACDC_TIMING=1` now also prints resident and peak memory after each phase, plus the size of each S-IR component. The memory probe lives in `q3acdc-base::os::memory`: `K32GetProcessMemoryInfo` on Windows, `/proc/self/status` on Linux, nothing on macOS. It is std only, the one `unsafe` FFI call in the tool.

| 1M-cell benchmark | Before | Now |
|---|---|---|
| Peak memory (whole run) | 1623 MB | **290 MB** with 1 thread, 373 MB with 8 (streaming parse, below) |
| Netlist AST after parse | ≈ 820 MB (≈ 780 B per instance) | the top module's instances are never all held: a window of parse chunks at a time |
| S-IR | ≈ 400 MB (400 B/cell) | **96.3 MB (96.6 B/cell)** |

The changes, each checked byte-identical against the `--threads 1` reference report and across 1 and 8 threads:
- **Interned pin names and cell types**: `Sym` is 4 bytes, replacing a 24-byte `Cow<str>`. A `Pin` shrinks from 40 to 16 bytes.
- **One string arena for cell, instance and net names** (`q3acdc-sir::names::Names`): one buffer plus one offset per name, not one heap `String` each.
  - A net's aliases are a range in the arena.
  - An instance shares its name with its leaf cell.
  - Code that reads names goes through `Sir::cell_name`, `name_of`, `net_name`, `net_aliases`, `sym` and `pin_name`. A cell's name field is a `CellName` newtype with no `Display`, so it can never be printed as a number by mistake.
- **`Loc` is 12 bytes and `Copy`**: the file name is a process-wide interned `FileName`, replacing a 16-byte `Arc<str>`. Locations still compare and sort by file text, so finding order is unchanged.
- **Inline strings in the netlist AST** (`q3acdc-text::IStr`): names up to 22 bytes are stored in place, so almost no instance, pin or net name needs a heap allocation. Instance connection lists and module item lists are trimmed to their exact size.
- **Name indexes**: slots went from 12 to 8 bytes, and a net is found from the position of its name by binary search. The indexes are now built on the first lookup by name (`OnceLock`), so a run that never looks a name up pays nothing.
- **Cell record went from 40 to 32 bytes**: a cell's pins end where the next cell's begin, so `pin_end` is gone. The synchronizer stage count is a `u16`, saturated, and widened back to `u32` wherever it is used.
- **Arena offsets are `u32`**. A buffer past 4 GiB records the names where an offset wraps, so 100M-cell name sets still work.
- **Elaborator scratch**: the raw net names went into the arena, with a sparse map for the few SDC names that differ.
- **The AST is freed during elaboration** (`q3acdc-sir::elaborate_consuming`): for a netlist-only design, the top module's instances are moved out of the AST and each is dropped as soon as it is elaborated, so the AST shrinks while the S-IR grows. The symbol table now owns its keys (inline `IStr`), so nothing borrows from a freed instance. If an SDC declares sync cells (`q3_cdc_sync_cell`), the design is elaborated a second time, so the AST is kept; and if such a declaration shows up anyway, the netlists are parsed again. Elaboration also got faster: 1M cells 2.5 s → 1.5 s.
- **Parallel parse merge reserves each module once**, so the instance list is no longer held twice while it grows (8-thread parse peak 600 → 529 MB at 1M), and the symbol table reserves for the nets a gate netlist really has instead of one slot per connection.
- **Streaming parse and elaboration** (`q3acdc_netlist::parse_netlist_stream`, `q3acdc_sir::elaborate_streaming`), used for a lone netlist of 4 MB or more in a netlist-only design (`Q3ACDC_STREAM_MIN` overrides the size).
  - **Pass 1:** every chunk is parsed in parallel, but instance statements are only counted. This gives each module's ports, nets and assigns, which the elaborator needs before any instance, because a net may be declared after its first use. It also gives the full instances of every module other than the top, and which chunks hold the top's instances.
  - **Pass 2:** runs while elaborating. The top's instances are parsed a window of chunks at a time (one chunk per thread) on worker threads, while the previous window is elaborated. Each instance is dropped once built.
  - **Fallbacks:** any parse error, a duplicate module name or a missing top falls back to the normal parse, so the diagnostics are exactly those of the normal path. An instance count that differs from pass 1, or an error that only pass 2 finds, also falls back: the run discards what it built and parses normally.
  - **Effect at 1M cells:** parse plus elaboration takes 1.69 s instead of 1.92 s on 8 threads, and peak memory is 408 MB instead of 560 MB.
  - **Tests:** `q3acdc-netlist` checks the streamed AST against the parallel parse, with modules before and after the top and errors in each pass. `tests/stream.rs` checks that the findings of a 5 MB hierarchical design match those of the normal path, and that a syntax error in a top instance gives the normal diagnostics.
- **Netlist text freed after elaboration**: about 67 MB per million cells is gone before the CDC phases.
- **`Pin` is 8 bytes** (from 16): the pin name (a `Sym`, below 2^24) and the role share one word, read with `Pin::name()` and `Pin::role()`. A pin's cell is no longer stored: the pins of a cell are contiguous, so `Sir::pin_cell` finds it in O(1) with a rank query over a bitmap of first pins (about 0.2 byte per pin). Cells without pins switch to a direct map. The CDC phase time is unchanged. Past 16M distinct pin names and cell types, elaboration reports NET-E01.
- **`Cell` is 22 bytes** (from 32), `#[repr(C, packed)]`: the location is a `PackedLoc` (8 bytes: line, then a 16-bit file id and a 16-bit column; the rare location that does not fit goes to a process-wide overflow table), the `internal` flag is bit 31 of the type symbol (`Cell::type_sym()`, `Cell::is_internal()`), and the synchronizer stage count is a `u8` (declared stages are 1–8).
- **Net records**: net locations are `PackedLoc` too, the multiple-driver count is one bit per net (`Sir::net_multi_driven`), and only the few nets with aliases keep an offset (`alias_ends`), so the per-net name offset table is gone.
- **Instance list as a bitmap** over the name arena (instances are pushed in pre-order, so their indexes are already sorted): 4 bytes per instance became 1 bit per name.
- The final pin list is the elaborator's own, with net ids rewritten in place, and the cell, pin, name and instance lists give back the spare capacity they gained while growing.
- **CDC results**: empty per-destination results are not kept (`Option<Box<_>>`), and `par_map_with` builds its result at the final size. At 2M cells this removed a 740 MB transient spike in the CDC phase, and the CDC phase went from 1.35 s to 0.47 s.

Run time did not get worse. With streaming, the 1M run's phases add up to 2.4 s (best of 3, all threads), down from about 2.9 s. Wall time, which also includes writing the report, is 2.9 s, measured with other applications using about half the CPU.

**Scaling check (2M cells, `--cells 2000000`)**: peak memory is 746 MB with 8 threads (1614 MB before this work). The report is byte-identical to the earlier 2M reference.

**10M cells** (`q3acdc-bench gen out/b10m --cells 10000000 --domains 8`: 10,449,802 cells, 715 MB netlist):

| | 4 threads | 1 thread |
|---|---|---|
| Wall time | 37–45 s (varies with load on this machine) | 50 s |
| Peak memory | 2769 MB (265 B/cell; 3201 MB before the S-IR changes) | 3209 MB (before the S-IR changes) |
| S-IR | 1031 MB (103 B/cell: names are longer than at 1M) | same |
| Findings | 50,097 CDC-U01 and 199,852 CDC-S01: exactly the generator's oracle | same |

The 1-thread and 4-thread reports are byte-identical, and the report after the S-IR changes is byte-identical to the one before. Memory per cell stays about the same as at 1M, so 100M cells would need about 27 GB: this needs a larger machine, not a new design. The peak at 10M comes in the last step of elaboration, where the raw pin and net lists are turned into the S-IR.

**The roadmap target of ≤ 100 B/cell for the S-IR is met: 96.6 B/cell at 1M** (`Q3ACDC_TIMING=1` prints the total). At 10M it is 103 B/cell, because the generated names have more digits. Per cell at 1M:
- pins: 24 B (3 × 8, plus the first-pin bitmap);
- cell record and name: 34 B (22-byte record, the name and its offset);
- net names: 12 B;
- net locations: 8 B;
- net driver, loads and multiple-driver bit: 16 B.

Pins keep their cell id because the fanout walks in domain and CDC read it on every step.

### 4.1.1 Memory at scale

The aim was to cut the peak by about 70%. Twelve changes were made, in two rounds. After each one, the 1M, 2M and 10M reports stayed byte-identical to the reports of the earlier binary, except the input fingerprints (see the change note below).

1. **Compact domain tables** (`q3acdc-domain::compact`). Constant values take 2 bits per net. The clock set of each net and each sequential cell is an id (u16 or u32) into one table of distinct sets; during propagation only the nets that have clocks are stored.
2. **CDC work marks sized by the cone, not the design.** `ConeMarks` is an open-addressed table with epoch stamps, so each thread's scratch grows with the cone it walks. Before, each thread had one array per net.
3. **CDC results merged in order as they are produced.** `par_map_sink` hands results to one sink in item order, with bounded lookahead, so they are not all kept until the end. Receiver tables key on interned names and clock-set ids.
4. **The netlist file is not held whole.** `parse_netlist_stream_file` reads the file in pieces (`q3acdc-base::textfile`, with the same normalization as `read_text`) and finds the statement cuts with a resumable `CutScanner`. The second pass reads each chunk back by its file offsets. The token fingerprint is computed on the same pieces (`TokenFp`).
5. **Sparse source locations.** `LocTable` stores a full location every 64 entries and a small line and column delta for the rest. The cell record shrank from 22 to 14 bytes.
6. **Pins store only their net.** A cell points to an interned pin layout (cell type plus the pin names and roles, shared by every cell of the same type and pin order), and the pin list is one `u32` net per pin.

Elaboration also gives back its temporary lists earlier, reserves the full sizes after the first window of the netlist, and moves the net names into the S-IR without copying them.

A second round removed the largest temporary memory:
7. **No hidden name index in CDC.** A few name lookups (`Sir::cell_by_name`) built an index over every cell (about 160 MB at 10M) just to find cells whose ids were already known. Those lookups now use the ids directly.
8. **Phase-1 bitsets packed.** The CDC phase-1 bitset of a net takes one lane of a `u64` (16 bits with 8 clocks) instead of a whole word when it is at most 32 bits wide.
9. **No global table of names in the streamed top.** Name ids from the parser are local to each batch. Implicit nets are found through a table of net ids keyed by the elaborator's own net names, so no name is stored twice. This removed about 470 MB at the end of elaboration at 10M.
10. **Leaner end of elaboration.** Only the nets of open blackbox pins are counted to resolve blackbox pin roles, where before every driven net was counted (about 144 MB). The pin records are split into nets and layouts before the load lists are built. The load lists are filled in place, without a second offset array. Name bytes are reserved with a 15% margin, because generated names get longer through a netlist and a full list would double.
11. **Pins written as net ids while elaborating.** Each cell gets its interned pin layout when it is created, and elaboration keeps one `u32` net per pin (it kept an 8-byte record before). A blackbox pin whose role is resolved at the end gives its cell a new layout.
12. **Findings are not copied.** The CDC findings move into the outcome instead of being cloned. They are sorted by borrowed keys and moved, not cloned. The report reuses them as they are when they are already in order.

| 4 threads | Before | After |
|---|---|---|
| 2M cells, peak | 543 MB | 233 MB (−57%) |
| 10M cells, peak | 2787 MB | 1131 MB (−59%) |
| 10M cells, S-IR | 1031 MB (103 B/cell) | 765 MB (76.8 B/cell) |
| 1M cells, S-IR | 96.6 B/cell | 74.8 B/cell |
| 10M cells, parse (file in the OS cache) | 7.4 s | 5.0 s |
| 10M cells, writing the report | 9–19 s | 4.6 s |

The 1-thread and 4-thread reports are byte-identical to each other and to the reports from before this work (except the input fingerprints). At 10M, the peak is now in CDC (1.13 GB resident; heap about 1.09 GB). Elaboration peaks at 0.87 GB resident. The steady state after CDC is about 0.96 GB: 765 MB S-IR, 44 MB domains and about 155 MB of CDC results. The peak is 59% lower, short of the 70% target. The rest of the gap is mostly the S-IR itself (765 MB at 10M, of which cell and net names are about 270 MB): reaching 70% would need compressed names. Crossings holding name ids instead of strings were measured as worth only about 50 MB at 10M, against an API change in the report, view, GUI and MTBF code, so they were not changed.

Parse time varies from 5 s to 25 s between runs. The variation is in reading the file: it sits on an NTFS-compressed folder and drops out of the OS cache between runs.

**Fingerprint change.** The input fingerprint (`inputs[].fingerprint` in the report, and the cache key) is now the hash of the normalized text without a length prefix, because the file is hashed in pieces. Each fingerprint changed once, and existing caches miss once.

**Known hasher bug, not fixed.** `Hasher128::write` drops the bytes left in its buffer when the next write is too short to fill the buffer. Fixing it would change every group id and cache key in existing reports, so it is left as is. `TokenFp` avoids it by writing whole 8-byte words until `finish`.

**Allocation counter.** `cargo build --release -p q3acdc-app --features heapstat` adds a counting allocator (`q3acdc-base::heapstat`), and `Q3ACDC_TIMING=1` then prints live and peak heap for each phase.

### 4.2 Packaging (`packaging/`, `.github/workflows/release.yml`)

`packaging/package.sh [--target <triple>] [--universal]` builds `q3acdc` and `q3acdc-check` with `--release --locked` in a target dir of its own (`target/package`) and writes to `dist/`:

| Platform | Archive | Notes |
|---|---|---|
| Windows x86-64 | `q3acdc-<ver>-windows-x86_64.zip` | static CRT (`+crt-static`): no VCRUNTIME DLL needed |
| Linux x86-64, aarch64 | `q3acdc-<ver>-linux-<arch>.tar.gz` | glibc |
| Linux x86-64 static | `q3acdc-<ver>-linux-x86_64-musl.tar.gz` | `--target x86_64-unknown-linux-musl`, runs on any distribution |

Each archive holds `bin/`, `docs/` (specification and results), `README.txt` and an installer, and its SHA-256 goes into `dist/SHA256SUMS`. The script runs `q3acdc version` as a smoke test, and when `Q3ACDC_SIGN_CMD` is set it runs that command on each binary before archiving.

Installers (user scope; nothing outside the prefix is changed):
- `install.ps1 [-Prefix <dir>] [-NoPath] [-Uninstall]`: default `%LOCALAPPDATA%\Programs\Q3ACDC`; adds `bin` to the user PATH (not the machine PATH); `-Uninstall` removes the files and that PATH entry.
- `install.sh [--prefix <dir>] [--uninstall]`: default `~/.local`; binaries in `<prefix>/bin`, docs in `<prefix>/share/q3acdc`.

`release.yml` runs on a tag `v*` (or by hand, artifacts only): one job per platform above, then a publish job that merges the checksums, checks them with `sha256sum -c` and creates the GitHub release. Signing turns on when the repository secrets exist: `signtool` with an RFC 3161 timestamp on Windows (`WINDOWS_CERT_PFX`, `WINDOWS_CERT_PASSWORD`). Signatures are verified before upload. macOS was dropped from the scope on 2026-12-09, together with its packaging, signing and notarization. Without the secrets the packages are built unsigned.

Tested locally on Windows: the zip is 1.2 MB; the packaged `q3acdc.exe` imports only `KERNEL32`, `ntdll`, `bcryptprimitives` and `api-ms-win-core-synch` (no CRT DLL); `install.ps1` with a temporary prefix and `-NoPath` installed, ran case R01 (exit 0) and uninstalled cleanly, leaving the user PATH unchanged. **Linux x86-64 (glibc) was run for real** in WSL2 (Ubuntu 24.04, kernel 6.18, Rust 1.100.1 stable):
- `cargo build --release --locked --offline` builds the core with no crate download, because it is std only.
- `cargo test --workspace` passes in full.
- The reports of the 1M, 2M and 10M benches are byte-identical to the Windows reports, input fingerprints included, with 1 and 4 threads. The 10M peak is 1185 MB on Linux and 1131 MB on Windows.
- `packaging/package.sh` built `q3acdc-0.1.0-linux-x86_64.tar.gz` (1.7 MB), and its checksum verifies. The binary needs only `libc`, `libm` and `libgcc_s`.
- `install.sh --prefix <temp>` installed it. The installed binary ran cases R01 and R13 with the same exit codes as on Windows. `--uninstall` left no files.

**Windows signing was run locally** with a self-signed test certificate (`CN=Q3ACDC Test Code Signing (self-signed)`, RSA 3072, SHA-256, 2 years). It sits in the user's certificate store with a non-exportable key, and nothing was added to the trusted root store. `packaging/sign-windows.sh` signs each binary with `signtool` by thumbprint, so no `.pfx` file or password is stored.
- Both binaries were signed. `Get-AuthenticodeSignature` names that certificate as the signer.
- A copy with one byte changed reports `HashMismatch`.
- The signed `q3acdc.exe` runs as before.
- Windows reports the chain as ending in an untrusted root, as it does for any self-signed certificate. A publicly trusted signature needs a certificate bought from a CA; the same script then works with that certificate's thumbprint.

The musl and aarch64 Linux packages and the GUI on Linux have not run locally.

## 5. Deviations and what remains

| Topic | Status / reason |
|---|---|
| GPUI GUI | **Done** (§3.4): `q3acdc-gui` draws the `q3acdc-view` models (crossings, findings, source, clock map, templates, waveform, schematic, waiver editor). It is a separate workspace, so the core stays std-only. It has been run on Windows only |
| Synchronizer DSL / tree automaton (brainstorm §3.3) | **Done** for the first-stage schemes (§3.5): rule file + bottom-up tree automaton. The NFF chain length is still counted by the chain walker. Template proofs (P3): **done** (§3.7) |
| Unified taint engine (brainstorm §3.4) | **Done** (§3.6): τ carries the three `meta` sources (CDC capture, RDC receiver, glitching cone before a first stage); R01 and RDC-C01 are queries on one σ engine and agree with naive oracles; τ is shown in the schematic. The glitch decision itself stays the exact ternary/SAT check of §3.1 |
| Accellera CDC 1.0 | **Done** (§3.8). Tcl format: reader, validator and writer. Import as IP abstractions with integration checks (ACC-E20…W27), export (`q3acdc abstract`), SVA (`q3acdc sva`, simulated in Verilator) and IP-XACT (`q3acdc ipxact`). Deviations: the IP-XACT namespace is a placeholder (the standard publishes none); the export does not infer `rdc_control` |
| Hierarchical summary | **Done** as a per-block roll-up of findings and crossings (the block of a finding is that of its destination object, counted for every enclosing block; waived findings are counted separately). Text output lists the 10 blocks with the most errors/warnings |
| Incremental analysis | **Done** for reruns of the same design: whole-run cache with file dependencies, and a formal-result cache keyed by model structure (§3.2) |
| Abstract block models | **Done** in the tool's own text format (§3.3), and as Accellera CDC 1.0 Tcl abstractions (§3.8) |
| Slow oracle for P0-VER | **Done** (§2.4): naive path-enumeration extractor; equal to the engine on the corpus and on random netlists. It found one engine bug, now fixed |
| CLI | `--text -` used to print the report twice (once as the file, once as the console summary). Fixed |
| CI | **Passes** on GitHub (private repo `nguyenquanicd/Q3ACDC`, run 48342025377): fmt, clippy and the no-external-dependency check; `cargo test --workspace` on Windows x86-64, Linux x86-64 and Linux arm64; a static musl build; the 100k-cell benchmark against its oracle; byte-identical reports across the platforms. The first run found a bug in the workflow itself (the oracle count picked up the digits of the rule name), now fixed. The release workflow has not run (it needs a `v*` tag) |
| Packaging and signing | **Done** for packages and installers on Windows and Linux (§4.2). Windows signing runs in `release.yml` once the owner adds the certificate secrets |

## 6. How to run

```
cargo test --workspace
cargo build --release
target/release/q3acdc check corpus/p1/R13/case.q3acdc --json - --html r13.html --sarif r13.sarif
target/release/q3acdc check corpus/p1/R15/case.q3acdc --cache .q3acdc-cache   # incremental
target/release/q3acdc model corpus/p1/M01/blk/blk.q3acdc --out corpus/p1/M01/blk.q3model   # block model
target/release/q3acdc cone corpus/p1/R12/case.q3acdc --to cap   # fanin cone for the schematic
target/release/q3acdc templates --out tpl   # prove the synchronizer templates, write CNF + DRAT
target/release/q3acdc-check tpl/nff_2/obligation_1.cnf tpl/nff_2/obligation_1.drat   # standalone DRAT checker
packaging/package.sh   # release package for this machine into dist/
```
