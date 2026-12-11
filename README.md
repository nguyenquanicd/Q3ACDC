<p align="center"><img src="assets/logo/q3acdc-vlsit-standard.png" alt="Q3ACDC logo" width="560"></p>

<h3 align="center">Clock and reset domain crossing checker for ASIC designs</h3>

<p align="center">
100% Rust · std-only analysis core · formal proofs with independently checked DRAT certificates · GPUI desktop GUI · Windows and Linux
</p>

---

Q3ACDC finds every clock domain crossing (CDC) and reset domain crossing (RDC) in an ASIC design. It then decides, for each crossing, whether it is safe and why.

It reads RTL or gate-level netlists together with SDC constraints, and it keeps every RTL name, so each finding points straight back to the source line. Where a structural check is not enough, Q3ACDC proves the property with its own SAT-based model checker. Each proof comes with a DRAT certificate that a separate, independent checker verifies.

| | |
|---|---|
| **Product** | Q3ACDC, version 0.4.0 |
| **Author** | **VLSI Technology (VLSIT)** |
| **Repository** | `github.com/nguyenquanicd/Q3ACDC` (private) |
| **License** | Proprietary (`LicenseRef-Q3ACDC-Proprietary`). © VLSIT. All rights reserved. |
| **Platforms** | Windows x86-64 and Linux x86-64 / arm64, with byte-identical reports |
| **Status** | Roadmap P0–P4 complete (100%), CI green on all platforms |

## Contents

1. [Key features](#1-key-features)
2. [How it works](#2-how-it-works)
3. [The GUI](#3-the-gui)
4. [Status and measurements](#4-status-and-measurements)
5. [Build and install](#5-build-and-install)
6. [Usage](#6-usage)
7. [Reports and rules](#7-reports-and-rules)
8. [Sign-off workflow guidelines](#8-sign-off-workflow-guidelines)
9. [Repository layout](#9-repository-layout)
10. [Contributing](#10-contributing)
11. [Author and license](#11-author-and-license)

---

## 1. Key features

### Inputs
- **RTL:** Verilog-2005 synthesizable subset plus common SystemVerilog:
  - `always_ff`, `always_comb` and `always_latch`;
  - `logic`, packed structs, enums and packages;
  - interfaces with modports;
  - generate `if`/`for`/`case` blocks and parameter specialisation;
  - unpacked arrays with any number of dimensions (`m [4][2]`, `[N]`), including array ports and array function/task arguments;
  - assignment patterns in every form: positional, keyed (`'{0: a}`), replicated (`'{N{a}}`), struct members, type keys and `default` (for example `mem <= '{default: '0};`);
  - declarations inside procedural blocks; functions with `return` and `output`/`inout`/`ref` arguments; `task` without timing control;
  - `for`, `while`, `do…while`, `repeat` and `forever` loops with `break`/`continue`, unrolled when the condition is constant on each pass; typed loop variables (`int unsigned`…);
  - size casts by any constant expression (`$bits(x)'(e)`, `(W+1)'(e)`), `inside`, and `+:`/`-:` part selects, including a variable base on the left-hand side;
  - attributes with values, and elaboration tasks (`$error`, `$warning`…) in generate blocks.

  Simulation-only code (`initial`, `always` without an event control, functions with `string` arguments that synthesizable code never calls) is left out with a warning instead of stopping the run. Set your synthesis define (for example `define "SYNTHESIS"`) so that wrappers take their synthesizable branch.

  A built-in preprocessor handles `` `define ``, `` `ifdef `` and `` `include ``. RTL is lowered to gates without dropping any named signal: each register bit becomes one flop that carries the bit's name.
- **Gate-level netlists:** structural Verilog with a built-in primitive library (`q3_*`) or **Liberty** cells (`ff`, `latch`, integrated clock gates, combinational `function`s). Large netlists are parsed in parallel and streamed from disk.
- **SDC:** a Tcl-subset interpreter covering:
  - `create_clock` and `create_generated_clock`;
  - `set_clock_groups` and `set_case_analysis`;
  - `set_input_delay` and `set_output_delay` (port domains), `set_units`;
  - timing exceptions `set_false_path`, `set_max_delay` (`-datapath_only`), `set_min_delay` and `set_multicycle_path`, with `-from`/`-to`/`-through`. They never make a crossing safe: a clock-to-clock false path declares the clocks asynchronous, and the exceptions are compared with the crossings found (constraint validation, `SDC-V01`–`V07`);
  - the `get_*` object queries with `-filter` and `-of_objects`, and the collection commands `all_inputs`, `all_outputs`, `all_clocks`, `all_registers`, `foreach_in_collection`, `add_to_collection`, `remove_from_collection`, `filter_collection`, `get_object_name`, `sizeof_collection`. In object names, brackets are literal (`d[0]` is bit 0 of `d`, `d[*]` every bit, `d[3:0]` a range), and `*` and `?` are the wildcards;
  - Tcl: `proc`, `upvar`, `global`, `info`, `error`, `for`, `while`, `foreach`, `break`, `continue`, `incr`, `append`, `lappend`, `lsort`, `lsearch`, `lrange`, `join`, `split`, `format`, `string`, `regexp`/`regsub` (a documented subset), `catch`, arrays and `switch`.

  A constraint command whose objects match nothing is reported (`SDC-E04` in strict mode, `SDC-W05` in lenient mode).
- **CDC constraints and waivers:**
  - `q3_cdc_static` for quasi-static signals;
  - `q3_cdc_input_domain` and `q3_cdc_output_domain`;
  - `q3_cdc_sync_cell` for library synchronizers;
  - `q3_cdc_fifo -memory <glob>` to declare an asynchronous FIFO memory;
  - `q3_cdc_min_sync_stages`;
  - `q3_cdc_waive`.
- **Third-party IP:** Accellera CDC/RDC 1.0 abstractions, consumed and produced.
- **Hierarchical flow:** block models (`*.q3model`) let a parent design reuse an analysed block's interface logic.

### Checks (121 rules in 12 families)
- **Crossing discovery:** a domain lattice gives every flop its clocks, with generated clocks, clock muxes, clock gates and case analysis taken into account. A fast bitset pass then keeps only destinations that a foreign domain can reach.
- **Synchronizer recognition:** synchronizer schemes are written as tree patterns in a small rule language (`schemes.q3rules`) and compiled into a deterministic tree automaton. The built-in schemes are:
  - N-flop chains;
  - library synchronizer cells;
  - data-hold capture (multi-cycle path / handshake), qualified by a synchronized control. The enable may also use destination-domain inputs (ports constrained to the destination clock) and held source registers gated by the same synchronized control;
  - asynchronous FIFOs (`CDC-S07`): a memory written in one domain and read in another, recognised automatically when its pointers cross through Gray-coded synchronizers, or declared with `q3_cdc_fifo`. A memory read is never mistaken for a synchronizer stage;
  - latch capture.
- **Structural faults:**
  - too few stages, or fanout or logic between stages (`CDC-S02…S04`);
  - several source domains merging into one first stage (`CDC-M01`);
  - divergence, where one source feeds several synchronizers (`CDC-D01`).
- **Glitch check:** combinational logic in front of a synchronizer is checked with an Eichelberger ternary model. A single-source cone is then decided by SAT: either a certified proof of glitch freedom (`SAFE_COMB`) or a concrete hazard witness (`CDC-G01`).
- **Reconvergence:** separately synchronized signals that meet again (`CDC-R01`) are found by set propagation, without enumerating paths. Gray-coded buses are recognised and excused (`CDC-S06`).
- **Bus coherency, formally:** for a bus synchronized bit by bit, Q3ACDC proves that at most one bit changes per update. It uses k-induction, with IC3/PDR as a fallback (`CDC-F01`), or reports a counterexample waveform (`CDC-F02`).
- **Metastability taint:** a lattice analysis tracks how far metastability can spread before it settles.
- **RDC:**
  - asynchronous reset deassertion without a reset synchronizer (`RDC-A01/A02`);
  - reset synchronizer recognition (`RDC-S01`);
  - resets built from combinational logic (`RDC-G01`);
  - reset domain crossings (`RDC-C01`), reported once per (source register, receiver register) and not at all when the receiver cannot capture while the reset is asserted.
- **MTBF:** each synchronizer gets an MTBF estimate, and a warning when it falls below the required minimum (`CDC-T01`).
- **Input hygiene:** clocks used as data, derived clocks, inferred clocks, multi-driven nets, combinational loops, and inputs with no domain.

### Trust
- **Every formal verdict is certified.**
  - The CDCL SAT solver writes DRAT proofs.
  - `q3acdc-check` is a separate crate that shares no code with the solver, and it verifies those proofs (RUP/RAT).
  - Synchronizer templates are proven once. Each crossing that matches a template inherits its certificate, which you can export and re-check offline.
- **Deterministic:** reports are byte-identical for any thread count and on every platform.
- **Explainable:** every finding carries a rule ID, a severity, a stable group ID (all bits of a bus share one), the signals involved and the RTL source location.

### Outputs
- Text, JSON, single-file HTML and SARIF 2.1.0 reports.
- A hierarchical summary per block.
- Accellera CDC 1.0 Tcl abstractions, closed-box SVA integrity checkers and draft IP-XACT.
- A GPUI desktop GUI: crossing browser, findings, clock map, template certificates, counterexample waveforms, cone schematics, a source viewer and a waiver editor.

---

## 2. How it works

```mermaid
flowchart LR
    M[manifest *.q3acdc] --> R[read inputs<br/>parallel, streamed]
    R --> P1[netlist / Liberty<br/>parser]
    R --> P2[RTL preprocess,<br/>parse, lower to gates]
    R --> P3[SDC / Tcl<br/>interpreter]
    P1 --> E[elaborate<br/>structural IR, names kept]
    P2 --> E
    P3 --> E
    E --> D[domain inference<br/>clocks, constants, resets]
    D --> C[CDC engine<br/>phase 1 bitsets,<br/>phase 2 per destination]
    C --> X[RDC · taint ·<br/>reconvergence · MTBF]
    X --> F[formal: glitch SAT,<br/>bus k-induction / PDR,<br/>DRAT certification]
    F --> O[waivers, sort,<br/>reports + GUI]
```

| Stage | Technique |
|---|---|
| Read and parse | Zero-copy streaming lexer. Files of 4 MiB or more are cut at statement boundaries into fixed 1 MiB chunks and parsed on all cores. The chunk size never depends on the thread count, and any doubt falls back to the sequential parser, so diagnostics are identical. Very large netlists are streamed from disk in two passes and never held whole. |
| Elaborate | Structural IR (S-IR) at about 75 bytes per cell: 14-byte packed cell records, pin layouts interned per cell type, one `u32` net per pin, a single string arena for names, and sparse source locations. Electrical aliases are merged, but all of their names are kept. |
| Domains | SCCP-style constant propagation over a ternary value. Clocks are propagated forward through logic and clock gates, then ordered as primary, generated and inferred clocks. Clock sets are interned, and constants take 2 bits per net. |
| CDC | Phase 1 propagates domain bitsets packed into `u64` lanes, which filters destinations quickly. Phase 2 walks the fan-in cone of each remaining destination in parallel, with cone-sized marks and results merged in input order (`par_map_sink`). |
| Synchronizers | A rule DSL compiled into a lazily built bottom-up tree automaton. The first matching rule wins. |
| Formal | Own CDCL solver: two watched literals, VSIDS, first-UIP learning, LBD-based clause reduction, Luby restarts, assumptions, DRAT output. Model checking with BMC, k-induction and IC3/PDR over a multi-clock over-approximation, so proofs hold for every clock ratio and phase. |
| Certification | Each proof obligation is re-solved in a fresh solver with DRAT logging and checked by the independent `q3acdc-check`. |
| Reports | Everything is sorted by stable keys, with no timestamps. Group IDs come from a 128-bit fingerprint of the bus-collapsed names, the domains and the rule. |

The full product specification, with every technique explained in depth and guidelines for a commercial product, is [docs/Q3ACDC_PRODUCT_SPEC.md](docs/Q3ACDC_PRODUCT_SPEC.md). The P0 requirements are in [docs/Q3ACDC_SPEC_P0.md](docs/Q3ACDC_SPEC_P0.md), and the design rationale in [docs/Q3ACDC_BRAINSTORM.md](docs/Q3ACDC_BRAINSTORM.md).

---

## 3. The GUI

The GUI (`q3acdc-gui`) runs the analysis in-process from a manifest, or opens a saved JSON report. The screenshots below show corpus case [R04](corpus/p1/R04): a binary counter crossing without a synchronizer, next to a Gray-coded bus with a 2-flop synchronizer.

**Crossing browser.** Sortable and filterable crossings, each with a verdict. Selecting a crossing shows its clocks, synchronizer scheme, findings, the RTL source around it, and a waiver editor pre-filled for the whole bus.

![Crossing browser with detail panel](assets/screenshots/gui-crossings.png)

**Findings.** Every finding with its rule and severity, filtered by errors, warnings or info.

![Findings view](assets/screenshots/gui-findings.png)

**Counterexample waveform.** When the formal bus check finds that several bits can change in one update (`CDC-F02`), the GUI draws the witness trace from reset. The shaded step is where the property fails.

![Counterexample waveform for CDC-F02](assets/screenshots/gui-waveform.png)

The other tabs are:
- **Clock map:** clocks and the crossings between them, drawn in red when any crossing is unsafe.
- **Templates:** the synchronizer proofs and their certificates.
- **Schematic:** the fan-in cone of a destination, with metastability taint.

The **Help** menu (F1) has a quick guide, keyboard shortcuts, the meaning of verdicts and colours, and the command line.

```powershell
q3acdc-gui corpus/p1/R04/case.q3acdc --tab crossings --select "bq[0]"
```

```powershell
q3acdc-gui report.json --waivers waivers.q3cdc
```

| Option | Effect |
|---|---|
| `<manifest.q3acdc>` | Analyse the design in-process, on all threads |
| `<report.json>` | Open a saved report |
| `--waivers <file>` | Enables "Append to waiver file" in the waiver editor |
| `--tab <name>` | Open on a tab (case-insensitive prefix: `crossings`, `findings`, `clock`, `templates`, `waveform`, `schematic`) |
| `--select <dest>` | Pre-select the crossing into `<dest>` |

---

## 4. Status and measurements

Milestones come from the roadmap in [docs/Q3ACDC_BRAINSTORM.md](docs/Q3ACDC_BRAINSTORM.md) §7. The score sheet, in Vietnamese, is in [docs/PROGRESS.md](docs/PROGRESS.md).

| Milestone | Scope | % |
|---|---|---|
| **P0** | Workspace, netlist and Liberty readers, SDC subset, domain lattice, crossing enumeration, 2FF recognition, JSON report, 1M-cell benchmark | **100%** |
| **P1** | RTL front end, synchronizer rule DSL (tree automaton), metastability taint, ternary glitch check, grouping, waivers, HTML/SARIF, GPUI GUI | **100%** |
| **P2** | CDCL SAT solver with DRAT output, independent checker `q3acdc-check`, RDC, MTBF, SystemVerilog extensions | **100%** |
| **P3** | Model checker (BMC, k-induction, PDR), formal multi-clock checks, template proofs, block models, Accellera CDC/RDC 1.0, GUI cone/waveform/waiver editor, incremental analysis | **100%** |
| **P4** | Parallelism, scale to 10M cells, signed packages for Windows and Linux, CI | **100%** |
| **Total** | | **100%** |

| Metric | Value |
|---|---|
| 1M cells, end to end | about 1.5 s (target ≤ 3 s) |
| 10M cells | about 30 s, peak memory 1.13 GB (was 2.79 GB), findings exactly equal to the generator's oracle |
| 2M cells | peak memory 233 MB |
| S-IR size | 74.8 bytes per cell at 1M, 76.8 at 10M (target ≤ 100) |
| Determinism | Reports byte-identical with 1, 4 and 8 threads, and between Windows and Linux |
| Tests | 182 tests in 43 suites, all passing; `cargo fmt` and `clippy -D warnings` clean |
| Corpus | 100 cases (159 manifests) with expected results: P0 C01–C36 and P1 (64 cases, including Accellera A01–A03 and the regression cases for the 2026-12-10 and 0.3.0 issue reports) |
| Robustness | 28 of 28 seeded synchronizer mutants caught; metamorphic invariance under renaming and reordering; byte-level fuzzing of every corpus input |
| Oracle | A slow, path-enumerating crossing oracle written from the definition agrees with the engine on every corpus case and on random netlists |
| CI | GitHub Actions: lint, tests on Windows x86-64, Linux x86-64 and Linux arm64, a static musl build, and a cross-platform report comparison |

**Known gaps in the SystemVerilog front end:** unpacked structs and unpacked typedefs, unions, struct-typed parameters, functions returning arrays, named argument binding `.a(x)`, tasks with timing control in synthesizable code, loops whose condition depends on a signal, `$size`/`$dimensions`, interface arrays and virtual interfaces are not supported.

**Open items, both optional:**
- **Publicly trusted signing.** Binaries are signed with a self-signed certificate. A certificate from a CA would make the signature trusted on other machines.
- **IP-XACT namespace.** The IP-XACT output uses a draft namespace until Accellera publishes its XSD.

Detailed results: [docs/P0_RESULTS.md](docs/P0_RESULTS.md) and [docs/P1_P3_RESULTS.md](docs/P1_P3_RESULTS.md).

---

## 5. Build and install

You need a Rust toolchain with edition 2024 support (Rust 1.85 or newer). Nothing else is required for the core.

```powershell
cargo build --release
```

This builds `target/release/q3acdc` (the checker) and `target/release/q3acdc-check` (the independent proof checker).

The GUI is a separate workspace, because GPUI brings in third-party crates:

```powershell
cargo build --release --manifest-path crates/q3acdc-gui/Cargo.toml
```

Tests and lints:

```powershell
cargo test --workspace
```

```powershell
cargo clippy --workspace --all-targets -- -D warnings
```

```powershell
cargo fmt --check
```

### 5.1 Packages and installers

`packaging/package.sh` builds an archive into `dist/` and records its SHA-256 in `dist/SHA256SUMS`.

| Platform | Archive |
|---|---|
| Windows | `q3acdc-<ver>-windows-<arch>.zip` (static CRT) |
| Linux | `q3acdc-<ver>-linux-<arch>.tar.gz`, or `-musl` (fully static) with `--target <arch>-unknown-linux-musl` |

- **Installers:** `install.ps1` on Windows (per-user, `-Uninstall` to remove) and `install.sh` on Linux (`--prefix`, `--uninstall`).
- **Signing:** if `Q3ACDC_SIGN_CMD` is set, the script runs it on each binary before archiving. To sign on Windows with a certificate from your user store (no `.pfx` file), run:

  ```powershell
  bash -c 'Q3ACDC_CERT_SHA1=<thumbprint> Q3ACDC_SIGN_CMD="bash packaging/sign-windows.sh" packaging/package.sh'
  ```

- **Release:** pushing a `v*` tag runs `.github/workflows/release.yml`, which packages every platform and publishes a release with checksums.

See [packaging/README.txt](packaging/README.txt) for more.

---

## 6. Usage

### 6.1 Write a manifest

A manifest (`*.q3acdc`) lists the design inputs. Paths are relative to the manifest file.

```text
q3acdc 1
top "chip_top"
rtl "rtl/top.sv"            # or: netlist "gates.v" + liberty "cells.lib"
sdc "constraints.sdc"
cdc "waivers.q3cdc"         # CDC constraints and waivers (optional)
model "blk.q3model"         # a block given by its block model (optional)
accellera "ip/ip_cdc.tcl"   # an IP given by its Accellera CDC 1.0 abstraction (optional)
define "SYNTH"
incdir "rtl/include"
blackbox "analog_top"
option min_sync_stages 2
option sdc_mode strict                       # strict | lenient
option default_clock_relation asynchronous   # asynchronous | synchronous
option input_default_domain asynchronous     # asynchronous | none
option formal on                             # formal_depth 8, formal_budget 20000, formal_certify on
option mtbf_min_years 1000                   # also mtbf_tau_ps, mtbf_t0_ps, mtbf_toggle_rate
```

The smallest working example is [corpus/p1/R01](corpus/p1/R01): a 2FF synchronizer, an SDC with two clocks, and a 4-line manifest.

### 6.2 Run the check

```powershell
q3acdc check corpus/p1/R01/case.q3acdc --html report.html --json report.json
```

```text
clocks: 2
crossings: 1  groups: 1
  mtbf 1e139.3 years: src -> s1 (2 stages, clk_b)
findings: 0 error(s), 2 warning(s), 4 info
RDC-A01  warning  ...  asynchronous reset 'rst_n' is deasserted asynchronously to clock 'clk_a' ...
```

| Exit code | Meaning |
|---|---|
| 0 | No unwaived error findings (there may be warnings or info) |
| 1 | Unwaived CDC, RDC, clock or IP-integration errors |
| 2 | Input error (bad manifest, missing file, syntax error) or usage error |
| 3 | Internal error |

| Option of `check` | What it does |
|---|---|
| `--json`, `--html`, `--sarif`, `--text <file>` | Write that report (`-` means stdout) |
| `--threads <n>` | Number of threads (0 = all). The report is identical for any `n` |
| `--cache <dir>` | Incremental analysis: an unchanged run is replayed, and formal results survive unrelated edits |
| `--quiet` | Nothing on stdout |

`Q3ACDC_TIMING=1` prints the time, resident memory and peak memory of each phase to stderr.

### 6.3 All commands

| Command | Purpose |
|---|---|
| `q3acdc check <manifest> [...]` | Full CDC/RDC analysis |
| `q3acdc parse <manifest>` | Read and elaborate only, to check the inputs |
| `q3acdc dump <manifest> --what clocks\|domains\|crossings\|sir` | Show internal views (JSON with `--json`) |
| `q3acdc cone <manifest> --to <cell>` | Fan-in cone of a destination, as JSON |
| `q3acdc model <manifest> --out <file>` | Block model of the top, for reuse in a parent manifest |
| `q3acdc abstract <manifest> [--out <f.tcl>]` | Accellera CDC 1.0 Tcl abstraction of the top |
| `q3acdc sva <ip.tcl> [--out <f.sv>]` | Closed-box CDC integrity assertions (Accellera clause 8) |
| `q3acdc ipxact <ip.tcl> [--out <f.xml>]` | IP-XACT 1685-2022 with the clause 7 extensions (draft namespace) |
| `q3acdc templates [--out <dir>] [--max-stages <n>]` | Prove the synchronizer templates. `--out` writes CNF and DRAT files |
| `q3acdc rules` | The rule catalog with severities |
| `q3acdc version` | Version and build hash |
| `q3acdc-check <cnf> <drat>` | Independent check of a proof (`s VERIFIED`, exit 0) |
| `q3acdc-gui <manifest \| report.json> [...]` | The GUI (see §3) |

---

## 7. Reports and rules

| Format | Contents |
|---|---|
| Text | Summary, top MTBF entries, the blocks with the most findings, then one line per warning or error |
| JSON (`q3acdc-report` v1) | `tool`, `inputs` with fingerprints, `options`, `assumptions`, `clocks`, `clock_relations`, `reset_domains`, `crossings` (with verdict, scheme, stages, group, template), `groups`, `templates` (certificates), `mtbf`, `hierarchy`, `findings` (with waiver and counterexample witness), `stats` |
| HTML | One self-contained file with summary tiles and sortable, filterable tables |
| SARIF 2.1.0 | For code-review tools. Each result carries the group ID as a partial fingerprint, and waived findings become suppressions |

**Crossing verdicts:**

| Verdict | Meaning |
|---|---|
| `VIOLATION` | At least one error-level rule fired on the crossing |
| `SAFE_STRUCT` | A recognised synchronizer or asynchronous FIFO, structurally correct |
| `SAFE_COMB` | As above, and the logic in front of it is proven glitch-free by a certified SAT proof |
| `ASSUMED` | Safe by a user assumption (`q3_cdc_static`) |

**Rule families** (run `q3acdc rules` for the full catalog):

| Family | Count | Covers |
|---|---|---|
| `CDC` | 19 | Crossings, synchronizers, glitches, reconvergence, bus coherency (formal), MTBF |
| `RDC` | 5 | Reset deassertion, reset synchronizers, reset domain crossings |
| `CLK` / `RST` | 7 / 1 | Clock structure, derived and inferred clocks, reset domains |
| `ACC` | 30 | Accellera CDC 1.0 abstractions and IP integration |
| `HDL` | 17 | RTL front end |
| `NET` / `LIB` | 11 / 4 | Netlist and Liberty input, multi-drivers, loops |
| `SDC` / `CON` | 18 / 2 | Constraints, constraint validation and waivers |
| `INP` / `MODEL` | 5 / 2 | Manifest, files, port domains, block models |

---

## 8. Sign-off workflow guidelines

### 8.1 Recommended flow

1. **Clean the inputs.** Run `q3acdc parse`, then `q3acdc dump --what clocks`.
   - Every clock must come from `create_clock` or `create_generated_clock`.
   - Fix `SDC-*` and `INP-*` findings first: a missing clock turns into wrong domains.
2. **Check the domains.** Run `dump --what domains`. Keep `sdc_mode strict` and `default_clock_relation asynchronous` unless you have a reason not to. These settings report a doubtful crossing instead of hiding it.
3. **Run `check` and fix errors in this order:**
   1. unsynchronized crossings (`CDC-U01`, `CDC-U02`);
   2. broken synchronizers (`CDC-S02…S04`, `CDC-G01`, `CDC-M01`);
   3. reconvergence (`CDC-R01`);
   4. bus coherency (`CDC-F02`, with its counterexample waveform).
4. **RDC.**
   - Add reset synchronizers for `RDC-A01` and `RDC-A02`.
   - Then review `RDC-C01`, crossings between reset domains.
5. **MTBF.** `CDC-T01` means a synchronizer is too short for `mtbf_min_years`. Add stages, or set the `mtbf_*` options to your library's real values.
6. **Waive only after review.** Every waiver needs a reason. An unused waiver raises `CON-W01`, so stale entries show up.
7. **Archive the evidence.**
   - Keep the JSON/HTML report and the template certificates.
   - If your flow requires it, also keep the CNF/DRAT files from `q3acdc templates --out <dir>`, and re-check them with `q3acdc-check`.

### 8.2 Waivers

A waiver file is listed with `cdc "w.q3cdc"` in the manifest:

```tcl
q3_cdc_waive -rule CDC-U01 -from a* -to q* -reason "q is a debug-only status bus, sampled by software"
```

- `-rule`, `-from`, `-to` and `-objects` accept `*` wildcards.
- Input errors can never be waived.
- Waived findings stay in the report, marked as waived.
- The GUI waiver editor checks a waiver as you type, shows how many findings it would cover, and appends it to the `--waivers` file.

### 8.3 Large designs

- **Block models.** Analyse a block once with `q3acdc model blk.q3acdc --out blk.q3model`, then reference it in the parent with `model "blk.q3model"`. Cases [M01](corpus/p1/M01) and [M02](corpus/p1/M02) show that the hierarchical and flat results match at the interface.
- **Cache.** Use `--cache <dir>` for repeated runs during development.
- **Memory.** Plan on about 0.12 GB of RAM per 1M cells. 10M cells fit in 1.2 GB.

### 8.4 Third-party IP (Accellera CDC/RDC 1.0)

- **Consume an IP.** Add `accellera "ip.tcl"` to the manifest. Crossings at the IP boundary are checked against its `set_port` attributes, and integration findings are `ACC-E20` to `ACC-W27`.
- **Deliver an IP.** Use `q3acdc abstract`. Case [A01](corpus/p1/A01) shows that the abstracted run matches the flat run.
- **Simulation.** `q3acdc sva ip.tcl --out ip_sva.sv` writes assertions for the IP's boundary assumptions. Case [A03](corpus/p1/A03) runs them in Verilator.

### 8.5 Reading a finding

Each finding has:
- a rule ID, whose prefix is the family;
- a severity;
- a stable 8-hex group ID: findings with the same root cause share it, so fix one and the group goes away;
- the signals involved;
- the source location with its RTL name.

Safe crossings record the synchronizer template they match in the JSON `template` field, for example `"template": "nff:2"`. The proof certificate for that template applies to every crossing that matches it.

---

## 9. Repository layout

| Path | Contents |
|---|---|
| `crates/q3acdc-base` | Bitsets, 128-bit fingerprints, string interner, union-find, deterministic parallel map, streamed file reading, OS helpers |
| `crates/q3acdc-text` | Source locations, diagnostics, JSON, glob matching, inline strings |
| `crates/q3acdc-netlist` | Structural Verilog and Liberty readers, `q3_*` primitives, chunked and streamed parsing |
| `crates/q3acdc-hdl` | Verilog/SystemVerilog preprocessor, parser and lowering to gates |
| `crates/q3acdc-sdc` | Tcl-subset SDC interpreter, CDC constraints, Accellera CDC 1.0, SVA, IP-XACT |
| `crates/q3acdc-sir` | Structural IR, elaboration, structural checks, block models |
| `crates/q3acdc-domain` | Clock and reset domain inference, constants, compact tables |
| `crates/q3acdc-cdc` | Crossings, synchronizer automaton, taint, reconvergence, RDC, MTBF, IP checks |
| `crates/q3acdc-sat` | CDCL SAT solver with DRAT output |
| `crates/q3acdc-check` | Independent DRAT checker (library and CLI, no shared code with the solver) |
| `crates/q3acdc-mc` | Glitch check, BMC, k-induction, IC3/PDR, certification |
| `crates/q3acdc-report` | Rule catalog; text, JSON, HTML and SARIF reports; hierarchical summary |
| `crates/q3acdc-view` | GUI view models (std only) |
| `crates/q3acdc-app` | `q3acdc` CLI, manifest, pipeline, cache, templates, end-to-end tests |
| `crates/q3acdc-bench` | Synthetic large-design generator with an oracle |
| `crates/q3acdc-gui` | GPUI GUI (separate workspace) |
| `corpus/` | Regression cases, each with `expected.json` |
| `assets/` | Logo and GUI screenshots |
| `docs/` | Roadmap, specification, results, progress |
| `packaging/` | Package script, installers, signing helper, end-user README |

---

## 10. Contributing

- **No third-party dependencies in the core workspace.** After any change, the core `Cargo.lock` must still have no `source =` line; CI enforces this.
- **Every rule is catalogued and tested.** A new rule goes into the catalog (`q3acdc rules`) and gets a corpus case with `expected.json`.
- **Keep reports deterministic.** Never iterate a hash map to produce output; sort first. Reports must stay byte-identical across thread counts and platforms.
- **Check before committing:** run `cargo fmt`, `clippy -D warnings` and `cargo test --workspace`.
- **Track progress.** Update the % table in `docs/PROGRESS.md` when a roadmap item changes state.

---

## 11. Author and license

**Q3ACDC is developed by VLSI Technology (VLSIT).**

- The analysis core, the SAT solver, the proof checker, the model checker and the GUI view models are written from scratch in Rust, using only the standard library.
- The GUI uses the GPUI framework.
- Q3ACDC is a standalone tool and does not depend on any other Q3A tool.

Copyright © VLSIT. All rights reserved. Proprietary software (`LicenseRef-Q3ACDC-Proprietary`). Redistribution or use outside the terms agreed with VLSIT is not permitted.
