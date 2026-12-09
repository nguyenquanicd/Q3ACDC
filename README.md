# Q3ACDC

Q3ACDC is a clock domain crossing (CDC) and reset domain crossing (RDC) checker for ASIC designs. It is written entirely in Rust.

- **Inputs:** RTL (Verilog-2005 and a SystemVerilog subset), gate-level netlists, Liberty, SDC.
- **Checks:** finds every crossing, recognizes the synchronizer on it, checks for glitches and reconvergence, and proves bus coherency formally. Every formal proof carries a DRAT certificate that a separate checker verifies.
- **Outputs:** text, JSON, HTML and SARIF reports, plus a desktop GUI built with GPUI.

Design rules the project follows:

- **The core uses only `std`.** It has no third-party crates, and `Cargo.lock` has no `source =` line. The GUI is a separate workspace with its own dependencies.
- **Windows and Linux** are supported, and both have been run for real with byte-identical reports. macOS is out of scope.
- **RTL names are kept.** No pin, flop or net is optimized away, so every finding points back to the source.
- **Standalone.** Q3ACDC does not depend on any other Q3A tool.

---

## 1. Status (2026-12-09)

Milestones come from the roadmap in [docs/Q3ACDC_BRAINSTORM.md](docs/Q3ACDC_BRAINSTORM.md) §7. The detailed score sheet, in Vietnamese, is in [docs/PROGRESS.md](docs/PROGRESS.md).

| Milestone | Scope | % | Done criterion met |
|---|---|---|---|
| **P0** | Workspace, netlist + Liberty readers, SDC subset, domain lattice, crossing enumeration, 2FF recognition, JSON report, 1M-cell benchmark | **100%** | Yes |
| **P1** | RTL front-end, synchronizer rule DSL (tree automaton), unified metastability taint, ternary glitch check, grouping, waivers, HTML/SARIF, minimal GPUI GUI | **100%** | Yes |
| **P2** | CDCL SAT solver with DRAT output, independent checker `q3acdc-check`, RDC, MTBF, SystemVerilog extensions | **100%** | Yes |
| **P3** | Model checker (BMC, k-induction, PDR), multi-clock formal checks, template proofs, hierarchical summaries and block models, Accellera CDC/RDC 1.0, GUI cone/waveform/waiver editor, incremental analysis | **100%** | Yes |
| **P4** | Parallelism, scale to 10M cells, signed packages for Windows and Linux | **100%** | Yes |
| **Total** | | **100%** | |

### 1.1 Open items (optional)

| Item | State | Needs |
|---|---|---|
| Publicly trusted signing | Binaries are signed with a self-signed test certificate (accepted by the owner); CI passes on Windows and Linux x86-64/arm64. The release workflow (on a `v*` tag) has not run yet. | A code-signing certificate from a CA, if public trust is needed |
| Accellera IP-XACT schema | `q3acdc ipxact` uses the placeholder namespace `urn:q3acdc:draft:accellera-cdc:1.0`, because Accellera has published no XSD for its extensions | The official XSD when Accellera publishes it |

### 1.2 Measurements

| Metric | Value |
|---|---|
| 1M cells, end to end | 1.5 s (target ≤ 3 s) |
| Memory | 1M-cell peak 290 MB. S-IR at 96.6 bytes/cell (target ≤ 100) |
| 10M cells | 37–45 s, 2.8 GB, findings equal to the slow oracle |
| Determinism | Reports are byte-identical with 1, 4 and 8 threads |
| Tests | 43 test suites, 101 tests, all passing. `cargo fmt` and `clippy -D warnings` are clean |
| Corpus | 66 cases: P0 C01–C36 and P1 (30 cases, including Accellera A01–A03) |
| Mutant tests | 28 of 28 seeded synchronizer bugs caught |

Known gaps in the SystemVerilog front-end: unpacked structs, unions, assignment patterns `'{...}`, interface arrays and virtual interfaces are not supported.

Full results: [docs/P0_RESULTS.md](docs/P0_RESULTS.md) and [docs/P1_P3_RESULTS.md](docs/P1_P3_RESULTS.md). The specification is [docs/Q3ACDC_SPEC_P0.md](docs/Q3ACDC_SPEC_P0.md).

---

## 2. Build

You need a Rust toolchain that supports edition 2024 (Rust 1.85 or newer). Nothing else is required.

```powershell
cargo build --release
```

This produces `target/release/q3acdc` (the checker) and `target/release/q3acdc-check` (the DRAT proof checker).

The GUI is a separate workspace because GPUI brings in third-party crates:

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

### 2.1 Packages

`packaging/package.sh` builds an archive into `dist/` and adds its SHA-256 to `dist/SHA256SUMS`:

| Platform | Archive |
|---|---|
| Windows | `q3acdc-<ver>-windows-<arch>.zip` (static CRT) |
| Linux | `q3acdc-<ver>-linux-<arch>.tar.gz`, or `-musl` (fully static) with `--target <arch>-unknown-linux-musl` |

If `Q3ACDC_SIGN_CMD` is set, the script runs it on each binary before archiving: `signtool` on Windows. To sign locally with a certificate from your user store (no `.pfx` file), run `Q3ACDC_CERT_SHA1=<thumbprint> Q3ACDC_SIGN_CMD="bash packaging/sign-windows.sh" packaging/package.sh`. Installers: `install.ps1` on Windows, `install.sh` on Linux. See [packaging/README.txt](packaging/README.txt).

---

## 3. Usage

### 3.1 Write a manifest

A manifest (`*.q3acdc`) lists the design inputs. Paths are relative to the manifest file.

```text
q3acdc 1
top "chip_top"
rtl "rtl/top.sv"            # or: netlist "gates.v" + liberty "cells.lib"
sdc "constraints.sdc"
cdc "waivers.q3cdc"         # waivers (optional)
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

### 3.2 Run the check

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
| 0 | No error findings (there may be warnings or info) |
| 1 | Error findings |
| 2 | Input error (bad manifest, missing file, syntax error) |
| 3 | Internal error |

Useful options:

| Option | What it does |
|---|---|
| `--threads <n>` | Number of threads. The report is identical for any `n` |
| `--cache <dir>` | Incremental analysis: unchanged files and blocks are not re-analyzed |
| `--sarif <file>` | SARIF 2.1.0, for code-review tools |
| `--text <file>`, `--quiet` | Text report to a file / nothing on stdout |

### 3.3 All commands

| Command | Purpose |
|---|---|
| `q3acdc check <manifest> [...]` | Full CDC/RDC analysis |
| `q3acdc parse <manifest>` | Read and elaborate only, to check the inputs |
| `q3acdc dump <manifest> --what clocks\|domains\|crossings\|sir` | Show the internal views |
| `q3acdc cone <manifest> --to <cell>` | Fan-in cone of a destination, as JSON |
| `q3acdc model <manifest> --out <file>` | Block model of the top, for reuse in a parent manifest |
| `q3acdc abstract <manifest> [--out <f.tcl>]` | Accellera CDC 1.0 Tcl abstraction of the top |
| `q3acdc sva <ip.tcl> [--out <f.sv>]` | Closed-box CDC integrity assertions (Accellera clause 8) |
| `q3acdc ipxact <ip.tcl> [--out <f.xml>]` | IP-XACT 1685-2022 with the clause 7 extensions (draft namespace) |
| `q3acdc templates [--out <dir>]` | Prove the synchronizer templates. `--out` writes CNF + DRAT files |
| `q3acdc rules` | The rule catalog (104 rules with severities) |
| `q3acdc version` | Version and build hash |
| `q3acdc-check <cnf> <drat>` | Independent check of a formal proof |
| `q3acdc-gui <manifest \| report.json> [--waivers <file>]` | GUI |

---

## 4. Workflow guidelines

### 4.1 Recommended sign-off flow

1. **Clean the inputs.** Run `q3acdc parse`, then `q3acdc dump --what clocks`. Every clock must come from `create_clock` or `create_generated_clock`. Fix `SDC-*` and `INP-*` findings first, because a missing clock turns into wrong domains.
2. **Check the domains.** Run `dump --what domains`. Keep `sdc_mode strict` and `default_clock_relation asynchronous` unless you have a reason not to: these settings report a doubtful crossing instead of hiding it.
3. **Run `check` and fix errors in this order:**
   - unsynchronized crossings (`CDC-U01`, `CDC-U02`)
   - broken synchronizers (`CDC-S03`, `CDC-S04`, `CDC-G01`)
   - reconvergence (`CDC-R01`)
   - bus coherency (`CDC-F02`, which comes with a counterexample waveform in the report and the GUI)
4. **RDC.** Add reset synchronizers for `RDC-A01` and `RDC-A02`, then look at `RDC-C01`, crossings between reset domains.
5. **MTBF.** `CDC-T01` means a synchronizer is too short for `mtbf_min_years`. Add stages, or set the `mtbf_*` options to your library's real values.
6. **Waive only after review.** Each waiver needs a reason. An unused waiver raises `CON-W01`, so stale entries show up.
7. **Archive the evidence.** Keep the JSON/HTML report and the template certificates, and, if your flow requires it, the CNF/DRAT files from `q3acdc templates --out`. Re-check them with `q3acdc-check`.

### 4.2 Waivers

A waiver file is listed with `cdc "w.q3cdc"` in the manifest:

```tcl
q3_cdc_waive -rule CDC-U01 -from a* -to q* -reason "q is a debug-only status bus, sampled by software"
```

`-rule`, `-from` and `-to` accept `*` wildcards. You can also write waivers in the GUI waiver editor. It checks the waiver as you type, shows how many findings it would cover, and saves to the `--waivers` file.

### 4.3 Large designs (hierarchical flow)

- Analyze a block once with `q3acdc model blk.q3acdc --out blk.q3model`, then reference it in the parent with `model "blk.q3model"`. Case [M01](corpus/p1/M01) and case [M02](corpus/p1/M02) show that the hierarchical and flat results match at the interface.
- Use `--cache <dir>` for repeated runs during development.
- Plan on about 0.3 GB of RAM per 1M cells. 10M cells fit in 2.8 GB.

### 4.4 Third-party IP (Accellera CDC/RDC 1.0)

- **Consume an IP:** add `accellera "ip.tcl"` to the manifest. Crossings at the IP boundary are checked against its `set_port` attributes; integration findings are `ACC-E20` to `ACC-W27`.
- **Deliver an IP:** use `q3acdc abstract`. Case [A01](corpus/p1/A01) shows that the abstracted run matches the flat run.
- **Simulation:** `q3acdc sva ip.tcl --out ip_sva.sv` writes assertions for the IP's boundary assumptions. Case [A03](corpus/p1/A03) runs them in Verilator 5.050: the clean testbench passes, and the faulty testbench fires all 9 assertion kinds.
- **IP-XACT:** `q3acdc ipxact` writes IP-XACT with the Accellera extensions under a draft namespace (see §1.1). Treat the file as a draft until Accellera publishes the XSD.

### 4.5 Reading a finding

Each finding has:

- a rule ID: the prefix is the family (`CDC`, `RDC`, `CLK`, `RST`, `SDC`, `NET`, `LIB`, `HDL`, `INP`, `ACC`, `CON`, `MODEL`);
- a severity;
- a stable 8-hex group ID: findings with the same root cause share a cone hash, so fix one and the group goes away;
- the signals involved;
- the source location with its RTL name.

Safe crossings are reported as info and record the synchronizer template they match in the JSON `template` field, for example `"template": "nff:2"`. The proof certificate for that template applies to every crossing that matches it.

---

## 5. Repository layout

| Path | Contents |
|---|---|
| `crates/q3acdc-base` | Bitsets, fingerprints, string interner, union-find, deterministic parallel map, OS helpers |
| `crates/q3acdc-text` | Source locations, diagnostics, JSON, glob matching |
| `crates/q3acdc-netlist` | Netlist and Liberty readers |
| `crates/q3acdc-hdl` | Verilog/SystemVerilog front-end |
| `crates/q3acdc-sdc` | SDC subset, Accellera CDC 1.0 Tcl, SVA, IP-XACT |
| `crates/q3acdc-sir` | Structural IR and elaboration |
| `crates/q3acdc-domain` | Clock and reset domain lattice |
| `crates/q3acdc-cdc` | Crossings, synchronizer recognition, taint, RDC, IP checks |
| `crates/q3acdc-sat` | CDCL SAT solver with DRAT output |
| `crates/q3acdc-check` | Independent DRAT checker (library + CLI) |
| `crates/q3acdc-mc` | BMC, k-induction, PDR |
| `crates/q3acdc-report` | Text, JSON, HTML and SARIF reports |
| `crates/q3acdc-view` | GUI view models (std only) |
| `crates/q3acdc-app` | `q3acdc` CLI, manifest, cache, corpus tests |
| `crates/q3acdc-bench` | Synthetic large-netlist benchmarks |
| `crates/q3acdc-gui` | GPUI GUI (separate workspace) |
| `corpus/` | Regression cases, each with `expected.json` |
| `docs/` | Brainstorm/roadmap, specification, results, progress |
| `packaging/` | Package script, installers, end-user README |

## 6. Contributing

- Do not add a third-party dependency to the core workspace. After any change, the core `Cargo.lock` must still have no `source =` line.
- Every new rule goes into the catalog (`q3acdc rules`) and gets a corpus case with `expected.json`.
- Run `cargo fmt`, `clippy -D warnings` and `cargo test --workspace` before committing.
- Update the % table in `docs/PROGRESS.md` when a roadmap item changes state.

## License

Proprietary (`LicenseRef-Q3ACDC-Proprietary`).
