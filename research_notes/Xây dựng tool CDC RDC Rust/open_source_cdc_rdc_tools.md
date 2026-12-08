# Open-source and academic CDC/RDC checking tools (survey as of 2026-12-07)

Method note: repository metadata (language, license, stars, last push) was pulled live from the GitHub API on 2026-12-07 with `gh api repos/<owner>/<repo>`. Most dedicated open-source CDC/RDC checkers are 2026 projects with 0 to 11 stars. Their capability claims come from their own READMEs and have **not** been independently reproduced. Treat them as self-reported.

## Q1. Which open-source CDC/RDC tools exist (URL, language, license, activity, features)?

### Takeaway
No mature, widely adopted open-source CDC/RDC signoff tool exists. In 2026, however, about ten dedicated structural checkers appeared. Almost all of them use Yosys (often with yosys-slang) or slang as the front end. The most capable are icarium (Zig, 36 rules, full OpenTitan EarlGrey), checkrtl (a C++ Yosys plugin in chipsalliance/uhdm2rtlil that runs on whole SoCs), Open Formal CDC (structural plus SymbiYosys formal) and vyges-cdc (Rust, gate-level plus SDC/Liberty). General SystemVerilog linters (Verible, svlint, Verilator) do **not** do CDC. Verilator's old experimental `--cdc` was removed in Feb 2023.

### Cited Findings

**Dedicated CDC/RDC checkers (metadata as of 2026-12-07)**

| Tool | URL | Lang | License | Stars | Last push | Front end / input |
|---|---|---|---|---|---|---|
| icarium | https://github.com/adibis/icarium | Zig | Apache-2.0 | 2 | 2026-12-05 | Yosys JSON (default front end or yosys-slang) + SDC |
| checkrtl (in uhdm2rtlil) | https://github.com/chipsalliance/uhdm2rtlil | C++ (Yosys plugin) | Apache-2.0 | 8 | 2026-12-06 | RTLIL after `hierarchy` (read_uhdm/Surelog or read_verilog) + SDC |
| Open Formal CDC | https://github.com/shchuchkin-pkims/open-formal-cdc | Python | Apache-2.0 | 0 | 2026-11-26 | Yosys + yosys-slang, YAML/SDC; SymbiYosys |
| vyges-cdc | https://github.com/vyges-tools/cdc | Rust | Apache-2.0 | 0 | 2026-12-04 | Gate-level Verilog + Liberty + SDC (or elaborated RTL with `--rtl`) |
| OpenCDC (Ayoubbelguellaoui/CDC) | https://github.com/Ayoubbelguellaoui/CDC | C++20 | Apache-2.0 | 11 | 2026-11-13 | slang v8.0 (RTL) or netlist + cell map; SDC/YAML |
| OpenCDC Analyzer (silytoxic-arch/open-CDC) | https://github.com/silytoxic-arch/open-CDC | C++ | none declared on GitHub | 0 | 2026-11-30 | slang (Verilog/SV) + own VHDL front end; Vivado/Quartus/Gowin/Diamond/FuseSoC projects |
| rtl-buddy-cdc | https://github.com/rtl-buddy/rtl-buddy-cdc | Python | BSD-3-Clause | 1 | 2026-11-20 | Yosys JSON (`hierarchy;proc;flatten;write_json`) or pyslang |
| crux | https://github.com/jyrj/crux | Python | Apache-2.0 | 0 | 2026-04-14 (possibly stalled) | Yosys (+ yosys-slang) JSON + SDC + Accellera CDC spec |
| clockcross 0.1.0 | https://pypi.org/project/clockcross/ (repo github.com/rodricksz4h5/clockcross) | Python | Apache-2.0 | 0 | 2026-12-04 (first release) | Yosys + slang reader; SDC; `clockcross.toml` |
| cdc_snitch (in Bedrock) | https://github.com/BerkeleyLab/Bedrock (build-tools/cdc_snitch.py) | Python + .ys | repo license NOASSERTION; page shows only "© 2023 LBNL ATG" | 131 (repo) | 2026-11-30 (repo) | Yosys ≥0.23 JSON |

Sources for the table: GitHub API metadata. clockcross metadata: [PyPI](https://pypi.org/project/clockcross/). cdc_snitch: [Bedrock docs](https://berkeleylab.github.io/Bedrock/_gen_md/build-tools/cdc_snitch_md.html).

**Per-tool features**

- **icarium**: a structural CDC+RDC checker that reads the netlist Yosys elaborates plus SDC. It has 36 rules: unsynchronized and shallow synchronizers, logic before a synchronizer, reconvergence, unsafe buses, clock-mux switching, foreign reset releases, and reset polarity and ordering. Its RDC rules check reset structure and release, not corruption on reset assertion. It is a single binary written in Zig 0.17.1 and needs Yosys 0.70. It reports in text, JSON, SARIF and TOON. Waivers come as files, RTL attributes and pragmas, and `import-meridian` converts existing Meridian waivers. A streaming mode handles the full OpenTitan EarlGrey top. — [icarium README](https://github.com/adibis/icarium)
- **checkrtl**: a Yosys command that runs after `hierarchy` and before synthesis and never modifies the design. It checks clock and reset domains, CDC/RDC with synchronizers, reconvergence, buses synchronized bit by bit, clock gating, clocks used as data, reset synchronizers, reset glitches, mixed reset styles and both clock edges. It also has DFT rules (SCOAP, scan X) and checks the SDC against the clocks it finds. It runs on whole SoCs ("OpenTitan Earlgrey in about a minute"). A nightly regression covers Ibex, CVA6, Caliptra, OpenTitan, VeeR, BlackParrot, BOOM, Rocket, XiangShan and OpenPiton, each with recorded expected violations. — [checkrtl README](https://github.com/chipsalliance/uhdm2rtlil/blob/main/src/plugins/checkrtl/README.md); it needs Yosys newer than 0.70 per [lintcrux issue #67](https://github.com/Ferrite-Engineering/lintcrux/issues/67)
- **Open Formal CDC**: finds crossings, recognizes schemes and generates scheme-specific formal property templates. SymbiYosys proves them with ABC PDR or SMT-BMC and returns a VCD counterexample when a property fails. It detects:
  - unsynchronized crossings;
  - unsafe multi-bit transfers (non-Gray transitions);
  - handshake and enable violations;
  - async FIFO overflow, underflow, ordering and reset faults;
  - pulse, glitch and reconvergence faults;
  - selected metastability and RDC faults.

  Two formal time models are available: a "tick-based" model and `clk2fflogic`. `infer` mines protocol assumptions. The project describes itself as a "research prototype", with 119 unit tests and 27 end-to-end tests. — [README](https://github.com/shchuchkin-pkims/open-formal-cdc)
- **vyges-cdc**: a clean-room Rust engine (std-only beyond shared parsers) with `check` and `rdc` subcommands. It reports in text and JSON and exits with code 3 on violation. Waivers carry a reason, an approver and an expiry, and `--as-of` makes runs reproducible. The README says it is "stable, actively developed" and should be used as "an early structural lint, not a sign-off CDC tool". — [README](https://github.com/vyges-tools/cdc)
- **OpenCDC (Ayoubbelguellaoui)**: 13 rules (CDC001–CDC013); reports in JSON, text, SARIF and HTML; LSP server; Python bindings; baselines; methodology profiles (`asic_signoff`, `strict`, `fpga`); 278 tests. It pins slang v8.0, yaml-cpp 0.8.0 and nlohmann/json 3.11.3. It says it is "not a formal CDC tool". — [README](https://github.com/Ayoubbelguellaoui/CDC). An identical fork exists at [AUDIY/CDC](https://github.com/AUDIY/CDC).
- **OpenCDC Analyzer (silytoxic-arch/open-CDC)**: FPGA-focused, at v0.96.0 dev. It reads Verilog, VHDL and mixed designs, and imports Quartus, Vivado (.xpr/.xci), Lattice Diamond, Gowin and FuseSoC CAPI2 projects. It has built-in models of vendor primitives (UNISIM, XPM CDC macros, MMCM/PLL as derived clocks, Intel `dcfifo`, Lattice and Gowin PLLs). Rules CDC-001 to CDC-010 are implemented. It has a GUI path viewer and CDC schematics. It was validated on MiSTer (414 and 523 crossings), neorv32, open-logic, microwatt and the ibex demo system. — [README](https://github.com/silytoxic-arch/open-CDC)
- **rtl-buddy-cdc**: 33 rules: CDC-001–026 (without 007) and RDC-001–008. It recognizes the Xilinx `xpm_cdc_*` family. It has text, JSON and SARIF output, waiver files, `// rbcdc:` pragmas, and SV attributes `(* cdc_sync *)`, `(* cdc_gray *)`, `(* cdc_static *)`, `(* cdc_handshake *)`, `(* reset_sync *)`, `(* glitchless_clock_mux *)` and `(* scan_en *)`. Its tests are paired bad/good fixtures plus a fuzz corpus and an opt-in behavioural simulation oracle. It is labelled "Experimental". The analyzer is pure (it takes a Yosys-shape netlist), and its front ends are pluggable. — [README](https://github.com/rtl-buddy/rtl-buddy-cdc)
- **crux**: rules MISSING_SYNC, COMBO_BEFORE_SYNC, MULTI_BIT_CDC, RECONVERGENCE, RESET_DOMAIN_CROSSING, CLOCK_GLITCH and FREQ_MISMATCH. It parses SDC through Python's Tcl interpreter and parses the Accellera CDC/RDC Standard 1.0 format. It has YAML waivers and generates SymbiYosys assertions but does not run them. It has 40 tests and reports zero false positives on OpenTitan `prim_pulse_sync`, `prim_fifo_async` and `prim_sync_reqack`. — [README](https://github.com/jyrj/crux)
- **clockcross 0.1.0** (released 2026-12-04): errors CDC-UNSYNC, CDC-GLITCH, CDC-BUS, RDC-CROSS and RST-CROSS; warnings CDC-RECONV, CDC-FANOUT, CDC-PORT, RDC-NORESET, RST-GLITCH, CLK-GATE and CLK-MUX; notes CDC-QUALIFIED and RST-UNSYNC. Reset relationships are declared with `reset_order`, `reset_groups` and `quiet_resets`. Output is text, JSON or SARIF. — [PyPI](https://pypi.org/project/clockcross/)
- **cdc_snitch** (LBNL Bedrock): the smallest and oldest of these, a Yosys script plus a Python classifier. crux calls it "the closest prior art … (~282 lines)". — [Bedrock docs](https://berkeleylab.github.io/Bedrock/_gen_md/build-tools/cdc_snitch_md.html); [crux README](https://github.com/jyrj/crux). It is also reused by [pmonta/GNSS_Firehose](https://github.com/pmonta/GNSS_Firehose) (`fpga/hdl/cdc_snitch.mk`, per a GitHub code search).
- **OpenCDC (FOSS Hack 2026 entry)**: a Python tool built on Yosys and PyVerilog, MIT licensed, with PicoRV32 as its demo target. It is a hackathon proposal, and its maturity was not verified. — [fossunited.org](https://fossunited.org/hack/fosshack26/p/6r2q817j82)
- **Proposals and plans only, not tools**: [gohard issue #104](https://github.com/connerohnesorge/gohard/issues/104), [hive-chip-flow issue #90](https://github.com/Hive-RSI-Lab/hive-chip-flow/issues/90) and [mununu PR #773](https://github.com/Mumunu-team/mununu/pull/773) ("sv cdc-lint" plus a SymbiYosys multiclock recipe).

**General infrastructure (not CDC checkers, but reusable)**

- **Verilator** had an experimental `--cdc` option. It ran some CDC checks, issued CDCRSTLOGIC warnings, wrote `{prefix}__cdc.txt` and exited. — [Verilator 3.x man page](https://sources.debian.org/data/main/v/verilator/3.833-1/verilator.html). Commit `026bbc30` (2023-02-14) is titled "Removed deprecated --cdc option" (GitHub API commits on `src/V3Cdc.cpp`; the file no longer exists on master). Verilator is therefore **not** a CDC tool today.
- **Yosys** 4,954 stars, ISC; **slang** 1,195 stars, MIT, active 2026-12-06; **Surelog** 484 stars, Apache-2.0; **Verible** 1,987 stars; **svlint** 396 stars, MIT, Rust, last push 2025-11-06; **OpenSTA** 658 stars, GPL-3.0. All from GitHub API metadata. None of Verible, svlint or OpenSTA ships CDC analysis (no CDC features appear in their descriptions). The new CDC tools use OpenSTA-style SDC semantics, not OpenSTA itself.
- **yosys-slang**: `povik/yosys-slang` now resolves on the GitHub API to **povik/sv-elab** ("SystemVerilog design elaborator into word-level netlist form", ISC, 262 stars, pushed 2026-12-02). Most CDC tools above use it as their SV front end ([cdc-rdc-tests README](https://github.com/adibis/cdc-rdc-tests) links it as yosys-slang).
- **Accellera "Standard for IP Abstraction for Clock and Reset Domain Crossing Integration 1.0"** was approved on 2026-03-02. It is a vendor-neutral way to capture CDC/RDC intent of IP for SoC integration. — [Accellera press release](https://www.accellera.org/news/press-releases/427-accellera-approves-clock-and-reset-domain-crossing-standard-1-0-for); [PDF](https://www.accellera.org/images/downloads/standards/cdc/CDC_Standard_v1.0.pdf). A SemiWiki DVCon 2026 article says March 2025, which conflicts with the press release; March 2026 is the better-supported date ([SemiWiki](https://semiwiki.com/semiconductor-services/367882-accellera-updates-at-dvcon-2026/)). crux already parses `accellera_cdc::set_module/set_port/set_clock_group` ([crux README](https://github.com/jyrj/crux)).
- **Academic**: a Springer chapter, "Design of a Clock Domain Crossing Verification Tool Based on RTL Netlist" (DOI 10.1007/978-981-96-2456-0_9). It analyzes Yosys netlists, extracts clock trees, defines domains and uses pattern matching to identify synchronizers (per search snippet; the page was paywalled and redirected). — [Springer](https://link.springer.com/chapter/10.1007/978-981-96-2456-0_9). "Pragmatic Formal Verification Methodology for CDC" (arXiv 2406.06533, 2024) describes a commercial (Cadence Jasper/Xcelium) flow, not an open tool. — [arXiv](https://arxiv.org/pdf/2406.06533)

### Inferences
- Nearly every tool uses the same architecture: **Yosys (or slang) elaboration → flattened JSON or RTLIL netlist → graph walk in a separate language**. A Rust tool can follow the same pattern: read Yosys `write_json` (the de facto interchange format), or bind slang through a C++ FFI, without writing an SV front end.
- Only vyges-cdc is written in Rust, and it is gate-level-first. That leaves room for a Rust **RTL-level** tool that performs well (icarium needs about an hour on EarlGrey and crux estimates a ~10K–50K FF ceiling in Python).
- Activity is very recent and concentrated in 2026. The star counts suggest little community validation so far.

### Gaps
- I could not confirm the real (not self-reported) false-positive and false-negative rates of any tool on a common design.
- The license of the clockcross GitHub repo itself was not checked (PyPI says Apache-2.0). silytoxic-arch/open-CDC declares no license, so it cannot legally be reused.
- I found no DVCon/DAC/ICCAD paper that describes an open-source CDC tool. Only the Springer chapter, whose code availability is unknown.
- The FOSS Hack OpenCDC repository URL and its status were not verified.

## Q2. How does each tool infer clock domains, identify crossings, recognize synchronizers, detect reconvergence and handle resets?

### Takeaway
The methods are much alike:
- **Clock domains**: trace each register's clock pin back to an SDC `create_clock` or a root net, through buffers and inverters. Some tools also trace through gates and dividers.
- **Crossings**: do a backward data-cone DFS from each capture flop to its launch flops.
- **Synchronizers**: match a structural N-flop chain (no logic before stage 1, and stage 1 fans out only to stage 2). Many tools also accept name or attribute hints.
- **Qualified multi-bit transfers**: trace the capture register's enable back to a synchronized control signal.
- **Gray code**: either match `b ^ (b>>1)` or explore states.
- **Reconvergence**: forward BFS from synchronizer outputs over a bounded number of register levels.
- **RDC**: trace each flop's async reset pin back to its origin and compare origins.

### Cited Findings

**Clock domain inference**
- vyges-cdc traces every flop's clock pin back through clock buffers and inverters to an SDC clock source. A pin-form `create_clock` (a generated clock on `u_div/Q`) resolves to the net that pin drives. It treats generated clocks and their master as one synchronous family, and treats clocks in different `set_clock_groups` groups as asynchronous. With no constraints, every other pair of differently named clocks counts as asynchronous. A flop reachable from more than one clock (through a mux) is analysed in every one of those domains. The report begins with a **flop census** (placed and unplaced flops) so that a "clean" result on a partly placed design is not misleading. — [vyges-cdc README](https://github.com/vyges-tools/cdc)
- checkrtl works in two layers. The `ModuleSeq` layer runs once per module (registers, clock nets, memories). The `DesignCdc` layer runs per elaborated instance path. Clocks are traced through gating logic, through registers (a divided clock is synchronous to its source), and up and down through instance ports. If several roots remain, the root that also clocks something on its own is the clock and the others are enables; a clock mux becomes a set-of-roots domain. Vendor clock buffers (BUFG*, SB_GB, …) are followed. PLL and MMCM outputs become new clocks. — [checkrtl clocks_resets.md](https://github.com/chipsalliance/uhdm2rtlil/blob/main/src/plugins/checkrtl/docs/clocks_resets.md)
- OpenCDC (Ayoubbelguellaoui) folds generated and divided clocks into the parent root and does not verify their phase. It recognizes an ICG written as `AND(clk,en)` and library ICG cells. — [README](https://github.com/Ayoubbelguellaoui/CDC)
- silytoxic-arch/open-CDC models MMCM/PLL `CLKOUT*` as clocks derived from `CLKIN1`, with periods from the multiply and divide parameters. Input ports join CDC analysis only when `set_input_delay -clock` assigns them a domain; otherwise they are reported as `CDC-NO-DOMAIN`. — [README](https://github.com/silytoxic-arch/open-CDC)
- cdc_snitch gives each top-level input port its own domain and does not check output ports. — [Bedrock docs](https://berkeleylab.github.io/Bedrock/_gen_md/build-tools/cdc_snitch_md.html)

**Crossing identification**
- vyges-cdc walks each capture flop's data cone back to its launch flops; a launch flop in a different domain is a crossing. It also reports how a timer treats each crossing: untimed (clock groups or a false path), constrained by `set_max_delay` or a multicycle path, or "not decided". — [vyges-cdc README](https://github.com/vyges-tools/cdc)
- In checkrtl, every signal carries the set of launch domains that reach it through combinational logic, including across instance ports. A memory read port carries the domain of its write clock. A crossing is a register whose input carries a domain other than its own. — [checkrtl clocks_resets.md](https://github.com/chipsalliance/uhdm2rtlil/blob/main/src/plugins/checkrtl/docs/clocks_resets.md)
- cdc_snitch puts each register into one of three classes:
  - **OK1**: all inputs are in the register's own domain.
  - **OKX/CDC**: each input is a direct wire from a single register in another domain. The class is CDC when a `magic_cdc` attribute is present.
  - **BAD**: combinational logic mixes in another domain.

  Clock enables and synchronous resets are checked independently. Dual-port memory internals are ignored. — [Bedrock docs](https://berkeleylab.github.io/Bedrock/_gen_md/build-tools/cdc_snitch_md.html)
- crux's pipeline: Yosys JSON → `netlist.py` (driver and fanout indices) → `clock_domains.py` → `trace.py` (memoized backward cone DFS) → `synchronizers.py` → `gray_code.py` → `handshake.py` → `reconvergence.py` (forward BFS with sync provenance) → `rdc.py`. — [crux README](https://github.com/jyrj/crux)

**Synchronizer recognition**
- **2FF/NFF**: vyges-cdc accepts a crossing only when the source Q drives the capture D directly and that flop's Q feeds a second flop in the same domain. Anything else is "no synchronizer" or "logic on the CDC path". — [vyges-cdc](https://github.com/vyges-tools/cdc). checkrtl applies the same rule ("feeds nothing but a second flop"), lets "directly" cross module ports, and does not count an async reset or a destination-domain enable as logic. It also accepts modules whose name contains `_sync` (excluding `fifo` and modules with memory) or that match the `-sync-modules` JSON patterns. — [checkrtl](https://github.com/chipsalliance/uhdm2rtlil/blob/main/src/plugins/checkrtl/docs/clocks_resets.md). clockcross: a chain of two or more flops with nothing else reading the intermediate stages. — [PyPI](https://pypi.org/project/clockcross/). silytoxic open-CDC: `minSyncStages` (default 2). — [README](https://github.com/silytoxic-arch/open-CDC)
- **Name hints plus structural verification**: crux matches names of known modules (`prim_flop_2sync`, `prim_pulse_sync`), then verifies the domain and chain structurally. — [crux](https://github.com/jyrj/crux). Attribute-based: cdc_snitch uses `magic_cdc` ([Bedrock](https://berkeleylab.github.io/Bedrock/_gen_md/build-tools/cdc_snitch_md.html)); rtl-buddy-cdc uses `(* cdc_sync *)` and similar attributes plus `xpm_cdc_*` ([rtl-buddy-cdc](https://github.com/rtl-buddy/rtl-buddy-cdc)).
- **Synchronizer with a load enable** (checkrtl `sync_enable`): if the first flop of a synchronizer has a load enable, a metastable value recirculates through its own input. The rule cites Golson, SNUG 2014. — [checkrtl](https://github.com/chipsalliance/uhdm2rtlil/blob/main/src/plugins/checkrtl/docs/clocks_resets.md)
- **Opposite-edge stages** (rtl-buddy-cdc CDC-016) halve the MTBF. A latch in a CDC path is CDC-017, and logic between stage 1 and stage 2 is CDC-014. — [rtl-buddy-cdc](https://github.com/rtl-buddy/rtl-buddy-cdc)
- **Gray code**: crux checks for an XOR-shift pattern `gray = bin ^ (bin >> 1)` in the netlist, which requires Yosys to keep the `$xor` cells. — [crux](https://github.com/jyrj/crux). clockcross proves Gray coding by exploring reachable states, falling back to the XOR-shift pattern. — [PyPI](https://pypi.org/project/clockcross/). silytoxic open-CDC proves the encoder and a ±1 step. — [README](https://github.com/silytoxic-arch/open-CDC). OpenCDC (Ayoub) matches the shape `x ^ (x >> 1)` heuristically. — [README](https://github.com/Ayoubbelguellaoui/CDC)
- **Handshake / MUX recirculation / qualified data**: crux traces the `$adffe` enable to a synchronized control signal and downgrades the finding to a warning. — [crux](https://github.com/jyrj/crux). checkrtl's `qualified` kind applies when the capture register's enable is synchronized from the data's clock, possibly through two destination registers (edge detector, state). Its `not_held` kind applies when the source register loads every cycle, so the data is not held while the enable crosses. — [checkrtl](https://github.com/chipsalliance/uhdm2rtlil/blob/main/src/plugins/checkrtl/docs/clocks_resets.md). OpenCDC (Ayoub) has no recirculation-mux recognition. — [README](https://github.com/Ayoubbelguellaoui/CDC)
- **Async FIFO**: silytoxic open-CDC recognizes memory plus Gray pointers in both directions, or a write pointer committed through a handshake. — [README](https://github.com/silytoxic-arch/open-CDC). checkrtl reports the read multiplexer of an async FIFO as `qualified`, and reports memory written in one clock and read through a clocked port in another as `memory`. — [checkrtl](https://github.com/chipsalliance/uhdm2rtlil/blob/main/src/plugins/checkrtl/docs/clocks_resets.md)

**Reconvergence**
- crux runs a forward BFS from synchronizer outputs with sync provenance; `--max-recon-depth` defaults to 2, and a finding is only info when it passes through a MUX. — [crux](https://github.com/jyrj/crux). silytoxic open-CDC uses `reconvergenceDepth` (default 2, range 0–8 register levels after synchronizer outputs, bit-level). — [README](https://github.com/silytoxic-arch/open-CDC). checkrtl has a reconvergence rule but notes that its `cdc` rule itself does not check reconvergence of separately synchronized signals. — [checkrtl](https://github.com/chipsalliance/uhdm2rtlil/blob/main/src/plugins/checkrtl/docs/clocks_resets.md). vyges-cdc does not check reconvergence yet. — [vyges-cdc](https://github.com/vyges-tools/cdc)

**Resets / RDC**
- vyges-cdc `rdc` defines a reset domain structurally. It traces the net on a flop's async reset pin back through buffers and inverters to its origin (a primary input or a reset synchronizer output). Async reset pins come from the Liberty `ff` group's `clear`/`preset`. Synchronous resets are deliberately not counted as reset domains. It ran on nine sky130 blocks (5,901 flops) in 0.05–0.25 s each. — [vyges-cdc](https://github.com/vyges-tools/cdc)
- crux recognizes a reset synchronizer by the "async assert, sync de-assert" pattern (Q drives the ARST of a same-domain FF). — [crux](https://github.com/jyrj/crux)
- clockcross assigns each flop a reset domain traced back through synchronizers and reset logic. It reports unreset storage only when its contents can reach logic that keeps running, and accepts declared `reset_order` and `reset_groups`. — [PyPI](https://pypi.org/project/clockcross/)
- checkrtl does **not** check async resets as CDC crossings. It has separate rules for RDC, reset synchronizers, `rstglitch`, `rstmix`, `rstenable` and `xctrl` (unreset control registers). — [checkrtl](https://github.com/chipsalliance/uhdm2rtlil/blob/main/src/plugins/checkrtl/docs/clocks_resets.md)
- Open Formal CDC checks "selected" reset faults formally, such as async FIFO failures caused by independent resets. — [README](https://github.com/shchuchkin-pkims/open-formal-cdc)
- An example of a real RDC issue in open IP: TRST_N asynchronous de-assertion in [pulp-platform/riscv-dbg issue #209](https://github.com/pulp-platform/riscv-dbg/issues/209).

**Formal augmentation**
- Open Formal CDC uses per-scheme property templates (gray, nonew, handshake, FIFO, …). It runs both a tick model and `clk2fflogic`, and models metastability explicitly as old-or-new value. — [README](https://github.com/shchuchkin-pkims/open-formal-cdc)
- crux emits SymbiYosys files with `$countones` Gray assertions and handshake data-stability properties. — [crux](https://github.com/jyrj/crux)

### Inferences
- The most reusable pieces are:
  - the "feeds nothing but a second flop" chain rule;
  - qualifier tracing through register enables (checkrtl's `qualified` and `not_held` split is the most refined);
  - the flop census and coverage disclosure;
  - set-of-roots domains for clock muxes;
  - SDC-driven synchronous and asynchronous relations (generated-clock families, `set_clock_groups`);
  - a forward BFS with bounded register depth for reconvergence.
- Gray recognition by pattern breaks after optimization. State exploration (clockcross) or emitting a formal check (Open Formal CDC, crux) is more robust.

### Gaps
- Exact algorithms for icarium's 36 rules were not read (the rule reference is at https://adibis.github.io/icarium/docs/rules/ and was not fetched).
- No tool found implements full MUX-recirculation recognition as a named scheme, except possibly checkrtl's `qualified` handling of enable-based holds.

## Q3. Known limitations and false-positive problems

### Takeaway
Every tool is structural. They prove that a structure exists, not that its protocol is correct. The common gaps are:
- wide 2FF chains (Gray pointers) flagged as violations;
- handshake payloads flagged;
- hierarchy false negatives;
- generated clocks folded silently;
- flattened analysis that cannot scale to full SoCs;
- Gray detection that depends on how the netlist is optimized;
- no reset-sequencing awareness.

### Cited Findings
- OpenCDC (Ayoub) lists measured gaps in `benchmarks/expected/manifest.json`:
  - wide 2FF chains (Gray FIFO pointer syncs) are not classified as synchronizers, so correct FIFOs still raise a CDC001 error;
  - the handshake payload still fires CDC001 and CDC002;
  - a hierarchical false negative (child to child through a parent wire);
  - CDC006 is effectively unreachable;
  - a proper 2FF under a different synchronized reset still reports CDC009;
  - there is no Ibex/OpenTitan FP/FN review yet.

  — [README](https://github.com/Ayoubbelguellaoui/CDC)
- crux: analysis is flattened only. Gray detection fails if Yosys folds the logic into LUTs (conservatively, giving a false violation). Python limits it to roughly 10K–50K FFs. It is "Structural, not semantic." — [README](https://github.com/jyrj/crux)
- vyges-cdc:
  - multi-bit crossings are reported but never judged safe;
  - only the 2FF synchronizer is recognized, so handshake, FIFO and Gray transfers are reported as unsynchronized;
  - bus grouping needs `base[i]` names;
  - divided and gated clocks must be declared;
  - `rdc` does not analyse reset sequencing, so a reported crossing may be safe.

  — [README](https://github.com/vyges-tools/cdc)
- checkrtl:
  - on a technology-mapped netlist it finds no clock domains and warns that it found none;
  - top-level inputs have no domain, so a top-level input captured in two domains is not reported;
  - data read from a dual-clock RAM with no qualifier is reported and must be waived;
  - Gray coding of bit-synchronized buses is not checked;
  - registers with unidentifiable clocks are left out (the count is printed).

  — [checkrtl clocks_resets.md](https://github.com/chipsalliance/uhdm2rtlil/blob/main/src/plugins/checkrtl/docs/clocks_resets.md)
- icarium analyzes crossings bit pair by bit pair, so the full EarlGrey top takes about an hour. — [README](https://github.com/adibis/icarium)
- clockcross: reset crossings are checked only between same or related clocks; resets are assumed to assert at any time; the design is flattened; there is no Liberty support, no metastability injection and no formal protocol checks. — [PyPI](https://pypi.org/project/clockcross/)
- cdc_snitch: no check of DFFs with asynchronous inputs, no understanding of vendor primitives, and it cannot judge whether intentional crossings are designed correctly. — [Bedrock docs](https://berkeleylab.github.io/Bedrock/_gen_md/build-tools/cdc_snitch_md.html)
- Open Formal CDC makes no claim to signoff equivalence. Advanced RDC/MSI work is "in progress", and OpenTitan/PULP SoC scale is future work. — [README](https://github.com/shchuchkin-pkims/open-formal-cdc)
- Design philosophy repeated across the tools: "a checker that cries wolf is one nobody runs". vyges-cdc deliberately excludes synchronous resets from reset domains to avoid noise. — [vyges-cdc](https://github.com/vyges-tools/cdc)

### Inferences
- The biggest false-positive drivers are multi-bit qualified transfers (handshake, FIFO, quasi-static configuration). Tools handle them with qualifier tracing, attributes such as `cdc_static`, or waivers. A new tool needs all three, plus waiver hygiene: a required reason, an expiry, and reporting of stale waivers (vyges-cdc).
- Hierarchical (non-flattened) analysis is still an open problem in open source. checkrtl's per-module summary plus per-instance context is the only scalable model found.

### Gaps
- There is no independent, cross-tool false-positive study, apart from Open Formal CDC's self-run comparison against Jasper CDC 2019.06.

## Q4. Open-source metastability injection / CDC simulation approaches

### Takeaway
I found no general open-source metastability-injection (MSI) plug-in for Verilator, cocotb or Icarus. Open approaches are formal: an old-or-new-value nondeterministic model in SymbiYosys (`multiclock on`, `clk2fflogic`). Two exceptions: a `--cdc-random` simulation mode in the Arch HDL toolchain, and an opt-in behavioural simulation oracle in rtl-buddy-cdc's tests.

### Cited Findings
- Open Formal CDC uses "an explicit old-or-new-value metastability model" with two time models (tick-based and `clk2fflogic`). — [README](https://github.com/shchuchkin-pkims/open-formal-cdc)
- ymt1001816-cyber/async-fifo-cdc (2026): an async FIFO with binary-crossed pointers passes cocotb simulation (3 seeds × 3 tests) but fails formal in step 11 with the metastability model. With Gray pointers, k-induction gives an unbounded proof for any clock ratio and phase. Its rationale: in RTL simulation a flop always captures a clean 0 or 1, while on silicon each bit resolves to old or new independently (0111→1000 may be read as 1111). Its model covers synchronizer sampling only, not glitches on combinational paths. — [README](https://github.com/ymt1001816-cyber/async-fifo-cdc); [search summary](https://github.com/ymt1001816-cyber/async-fifo-cdc)
- SymbiYosys `multiclock on` will "Create a model with multiple clocks and/or asynchronous logic". — [SBY reference](https://yosyshq.readthedocs.io/projects/sby/en/latest/reference.html)
- ZipCPU has formal write-ups on asynchronous reset and clock switching that use SymbiYosys. — [ZipCPU areset](https://zipcpu.com/formal/2018/04/12/areset.html); [ZipCPU clkswitch](https://zipcpu.com/formal/2018/05/31/clkswitch.html)
- The Arch HDL paper describes a simulator flag, `--cdc-random`, for stress-testing synchronizers. — [arXiv 2604.05983](https://arxiv.org/html/2604.05983)
- The cdc-rdc-tests suite backs behavioural verdicts with bounded SymbiYosys harnesses for event loss across a toggle synchronizer, Gray ordering and runt-free clock switching. — [cdc-rdc-tests](https://github.com/adibis/cdc-rdc-tests)
- rtl-buddy-cdc has "an opt-in behavioural simulation oracle (`tests/sim/`)". — [README](https://github.com/rtl-buddy/rtl-buddy-cdc)
- Commercial reference: metastability-injected regression using MSI models exported from Jasper and run on Xcelium. — [arXiv 2406.06533](https://arxiv.org/pdf/2406.06533)
- vyges-cdc and clockcross both list metastability-injection simulation as out of scope. — [vyges-cdc](https://github.com/vyges-tools/cdc); [PyPI clockcross](https://pypi.org/project/clockcross/)

### Inferences
- A Rust tool could close this gap by emitting an instrumented RTL wrapper: replace stage-1 synchronizer flops with a random old-or-new or extra-cycle-delay model, usable in Verilator or cocotb. Alternatively it could emit SBY jobs, as Open Formal CDC does.

### Gaps
- I found no maintained cocotb extension (`cocotbext-*`) for metastability injection. This was searched but not exhaustively.

## Q5. Open benchmarks or test suites for CDC/RDC tools

### Takeaway
**adibis/cdc-rdc-tests** (Apache-2.0, v0.1) is the only tool-neutral CDC/RDC conformance suite found. It has 213 cases, 36 rules and exact expected findings, including silence cases. It should be the primary benchmark for a new tool. Other sources of ground truth: OpenTitan's waived CDC findings, the curated suites inside Open Formal CDC, the expected-violation records of checkrtl, and the OpenCDC benchmark manifest.

### Cited Findings
- **cdc-rdc-tests** ([repo](https://github.com/adibis/cdc-rdc-tests)):
  - Tier 1 has 213 cases covering 36 rules, with 220 expected findings (176 violations, 44 notes). 62 are silence cases that plant an approved pattern and must report nothing.
  - By category: 113 safety, 38 protocol, 9 policy and 16 constraint violations. 16 cases rest on waiver attributes.
  - Each case is `design.sv` + `design.sdc` + `manifest.json`. Scoring is an exact match on rule id and location; rules map to `docs/rule-map.md`.
  - CI compiles every case with Verilator, Xezim and slang, and synthesizes with Yosys and yosys-slang.
  - Formal SymbiYosys harnesses back behavioural verdicts.
  - Tier 2 (OpenTitan waived crossings) and Tier 3 (clean production modules) are planned.
  - Only icarium v0.2.0 has been scored (213/213), and the same author wrote both, so the oracle's neutrality is not yet proven.
- **OpenTitan waivers as ground truth**: on full EarlGrey, icarium's findings land on waived endpoints for 269 of 444 waivers; for 174 more the expected rule fires elsewhere. — [icarium README](https://github.com/adibis/icarium)
- **Open Formal CDC benchmarks**:
  - a directed v2 suite of 19 variants (7 good controls, 12 faulty, 13 faults): 13/13 found versus Jasper CDC 2019.06 8/13;
  - a large suite: a 64-channel synthetic array, a RISC-V JTAG debug transport and an AXI SPI slave;
  - real-IP cases have no reviewed fault ledger yet.

  — [README](https://github.com/shchuchkin-pkims/open-formal-cdc)
- **checkrtl regression**: expected violations recorded per core for 68 cores in `test/checkrtl_regression/expected/`, run nightly. — [checkrtl README](https://github.com/chipsalliance/uhdm2rtlil/blob/main/src/plugins/checkrtl/README.md)
- **OpenCDC (Ayoub)**: `benchmarks/expected/manifest.json` with `known_gaps`. — [README](https://github.com/Ayoubbelguellaoui/CDC)
- **crux**: an OpenTitan validation target (`make validate-opentitan`) on `prim_pulse_sync`, `prim_fifo_async` and `prim_sync_reqack`. — [README](https://github.com/jyrj/crux)
- **clockcross**: 22 correct published blocks with no errors, plus seeded faults. — [PyPI](https://pypi.org/project/clockcross/)
- **Reference synchronizer RTL** for good patterns: [MahmouodMagdi/Clock-Domain-Crossing-Synchronizers](https://github.com/MahmouodMagdi/Clock-Domain-Crossing-Synchronizers) (75 stars, last push 2024-04), [pulp-platform/apb_asynch_cdc](https://github.com/pulp-platform/apb_asynch_cdc), [hdl-util/clock-domain-crossing](https://github.com/hdl-util/clock-domain-crossing). Metadata from GitHub search.

### Inferences
- A new Rust tool should ship a cdc-rdc-tests runner on day one (the input contract is `design.sv`/`design.sdc`/`top`, compared against `manifest.json`). It should also correlate against OpenTitan waivers. Both give oracle-backed metrics without a commercial license.
- Reusable design ideas collected from the tools above:
  - Yosys JSON (or slang) as the front end;
  - SARIF output for CI;
  - SV attributes and pragmas for designer intent (rtl-buddy-cdc's attribute set);
  - Accellera CDC/RDC 1.0 constraint import;
  - Meridian waiver import (icarium);
  - a flop census and a "nothing to check" distinction (vyges-cdc);
  - formal-template emission for Gray, handshake and FIFO schemes (Open Formal CDC, crux).

### Gaps
- No public industrial CDC/RDC benchmark (with commercial-tool golden results on large SoCs) was found.
