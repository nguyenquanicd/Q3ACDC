# Rust (and Rust-interoperable) Ecosystem for a High-Performance RTL CDC/RDC Static Analysis Tool

Research date: 2026-12-07. About 16 tool calls were used, so some sub-questions are only partly covered. Each gap is listed at the end of its section. Items marked "(background knowledge, not verified this session)" come from prior knowledge, not from sources fetched here. The report writer should treat them as lower confidence.

## 1. SystemVerilog/Verilog front-ends usable from Rust

### Takeaway
slang is the most compliant SystemVerilog front-end available: 99.9% on sv-tests as of 2026-12-06. For a CDC/RDC tool, the best elaborated-netlist route is slang's elaborator. That elaborator is now called **sv-elab** (formerly yosys-slang), and since v0.67 it is Yosys's official SystemVerilog path. The pure-Rust sv-parser passes only 89.6% and does no elaboration. The recommended architecture is to use slang/sv-elab (C++) as the front-end and keep all analysis in Rust. There are three ways to connect them: (a) Yosys + sv-elab, then `write_json`/RTLIL import, which is quickest to build; (b) a direct cxx bridge to slang's elaborated AST, which preserves the most source information; (c) slang `--ast-json` for prototyping.

### Cited Findings
**Compliance (CHIPS Alliance sv-tests dashboard, report dated 2026-12-06).** Pass rates have different denominators per tool:
- Slang 1640/1642 (99.9%); Slang_parse 1578/1579 (99.9%); tree_sitter_systemverilog 1474/1488 (99.1%); Surelog 1619/1642 (98.6%); yosys_slang 1129/1161 (97.2%); uhdm2rtlil 1224/1270 (96.4%); Verilator 1577/1646 (95.8%); Verible 1410/1488 (94.8%); SynligYosys 1139/1269 (89.8%); sv_parser 1415/1579 (89.6%); circt_verilog 1295/1642 (78.9%); moore_parse 1172/1488 (78.8%); Icarus 1211/1646 (73.6%); sv2v 1179/1642 (71.8%); moore 1044/1579 (66.1%); tree_sitter_verilog (old grammar) 938/1488 (63.0%); Yosys native read_verilog 585/1270 (46.1%); Odin 360/1579 (22.8%) — [sv-tests results](https://chipsalliance.github.io/sv-tests-results/)
- sv-tests covers Yosys, Odin II, Verilator, Icarus, slang, sv-parser, moore, verible, circt-verilog, yosys-slang and others — [sv-tests (ecosyste.ms)](https://awesome.ecosyste.ms/projects/github.com%2Fchipsalliance%2Fsv-tests)
- A fuzzing paper found Surelog grammar bugs (escaped identifiers) in categories where sv-tests reports full support, so a sv-tests score is not the whole story — [Quentin fuzzing paper](https://johnwickerson.github.io/papers/quentin_fuzzing.pdf)

**sv-parser (dalance, pure Rust)**
- It aims at full IEEE 1800-2017 compliance and returns a concrete syntax tree (`parse_sv` returns a `SyntaxTree`). Node names follow Annex A. It is licensed MIT/Apache-2.0 — [sv-parser README (docs.rs)](https://docs.rs/crate/sv-parser/0.13.5/source/README.md)
- The latest version is 0.13.5, with a docs.rs build dated 2026-03-30. lib.rs showed 0.13.3 (Nov 2023) as the newest, so the release cadence is slow — [docs.rs sv-parser](https://docs.rs/crate/sv-parser/latest/builds/3080475); [lib.rs](https://lib.rs/crates/sv-parser)
- svlint (linter), svls (language server), svinst and morty are built on it — [sv-parser README](https://docs.rs/crate/sv-parser/0.13.5/source/README.md)

**slang (C++, MIT) and Rust bindings**
- The slang CLI can dump the elaborated AST as JSON (`--ast-json <file>`). `--ast-json-scope` limits the dump to chosen hierarchy paths, `--ast-json-source-info` adds file/line, and `--ast-json-detailed-types` expands types. `--time-trace` writes Chrome-trace profiling data — [slang hello-world blog](https://ahmedalsawi.github.io/posts/2025/03/slang-systemverilog-language-services-hello-world)
- The project describes itself as the fastest and most compliant SV front-end, but gives no figures — [sv-lang.com](https://sv-lang.com)
- Rust bindings found:
  - **bender-slang** 0.1.0/0.2.0 (pulp-platform Bender) uses `cxx`/`cxx-build` and a C++ bridge. It is an internal crate used by `bender pickle` — [bender-slang 0.2.0](https://docs.rs/crate/bender-slang/0.2.0/source/README.md)
  - **slang-rs** (xlsynth project, up to 0.21.0) is a Rust API for parsing SV with slang. Its docs say it is "under development and subject to frequent changes" — [slang-rs](https://lib.rs/crates/slang-rs)
  - **svlang-sys** 0.1.0 (Nov 2024) is a single unstable release — [svlang-sys](https://lib.rs/crates/svlang-sys)

**sv-elab (formerly yosys-slang) + Yosys**
- sv-elab is a SystemVerilog elaborator that produces word-level netlists. It is built on slang and supports an informally defined synthesizable subset of IEEE 1800-2017/2023. It parses Black Parrot, Ibex, OpenTitan, CV32E40P and RSD. It is ISC licensed, has about 262 stars and 874 commits, and has an AI policy that forbids LLM-generated PR content — [sv-elab / yosys-slang GitHub](https://github.com/povik/yosys-slang)
- Yosys 0.67 release notes: "For SystemVerilog support now using sv-elab, built on top of slang library." Yosys 0.71 (12 Nov, latest) adds experimental `-target`/`-family` options to `read_slang` — [Yosys releases](https://github.com/YosysHQ/yosys/releases). Older docs and search snippets still describe it as a separately loaded plugin (`yosys -m slang`) — [Yosys load_design docs](https://yosyshq.readthedocs.io/projects/yosys/en/latest/using_yosys/more_scripting/load_design.html). Treat the bundling status as newly changed.
- ETH Zürich and the Koopa project have taped out chips with it — [search summary of povik/yosys-slang](https://github.com/povik/yosys-slang)

**Veryl**
- Veryl is a Rust-implemented alternative HDL that compiles to SystemVerilog. Releases: v0.17.2 (2026-01-05), v0.18.0 (2026-02-02, breaking), v0.20.1 (~2026-06-01), v0.20.3 on docs.rs — [Veryl 0.17.2 blog](https://veryl-lang.org/blog/announcing-veryl-0-17-2/); [Zenodo v0.18.0](https://zenodo.org/records/18452848); [docs.rs veryl 0.20.3](https://docs.rs/crate/veryl/0.20.3/source/README.md)
- Its toolchain integrates an IR-based semantic analyzer with simulation and synthesis — [Veryl SWoPP2026 paper](https://veryl-lang.org/docs/veryl_swopp2026.pdf); [arXiv 2411.12983](https://arxiv.org/pdf/2411.12983)

### Inferences
- **The CDC tool needs elaboration**: parameters, generate blocks, interfaces/modports, hierarchy flattening and per-bit drivers. sv-parser, tree-sitter and Verible only parse, so the tool would need its own elaborator, which is a multi-year job. Only slang, sv-elab, Surelog/UHDM and Verilator elaborate competitively.
- **Recommended layering:**
  1. Tier 1 (MVP): Yosys + sv-elab (`read_slang; hierarchy; proc; flatten (optional); opt_clean`), then `write_json` or RTLIL. The Rust tool parses the netlist with serde_json/simd-json or a custom RTLIL parser. Pros: free word-level cells ($dff/$adff/$dffe/$aldff/$mux), and clock/reset pins are explicit on flops, which suits CDC. Cons: original RTL names and line info are partly lost after `proc`/`opt`; `write_json` is slow and large for very big designs (not measured here); and the pipeline goes through an external process.
  2. Tier 2 (production): link slang directly through `cxx` (the bender-slang pattern). Walk the elaborated AST and build our own netlist IR, keeping source locations for waivers/reports. Link sv-elab as a library to reuse its netlist lowering. The GitHub page says it is moving toward use independent of Yosys.
  3. Tier 3 (quick prototyping/debug): `slang --ast-json --ast-json-scope` into serde. This is fine for small blocks, but the JSON is very large for SoCs.
- Surelog/UHDM (Apache-2.0) and Verilator (`--json-only`/XML) are viable alternatives. slang has better compliance and a simpler C++ API.
- moore/llhd and CIRCT's circt-verilog (which itself now uses slang as its front-end; background knowledge, not verified) score lower and are not recommended as the primary front-end.
- **Licensing:** slang is MIT, sv-elab is ISC, Yosys is ISC, sv-parser is MIT/Apache. All are permissive enough for a commercial Rust tool.

### Gaps
- No published speed/memory benchmarks were found for slang `--ast-json`, Yosys `write_json` or sv-elab on multi-million-gate designs.
- Surelog/UHDM, Verilator JSON output, moore/llhd activity and CIRCT were not researched in depth (call budget).
- tree-sitter-systemverilog's high score (99.1%) is a parse-only metric and does not mean semantic support.
- The exact year of the Yosys 0.71 release date and whether sv-elab is compiled into default Yosys builds were not confirmed.

## 2. Netlist/IR design for very large designs (10M–100M cells)

### Takeaway
A custom index-based IR (u32 IDs, SoA vectors, CSR adjacency built once after elaboration) beats general-purpose graph containers at this scale. petgraph is useful for algorithms on small subgraphs, and its `Csr` type is a valid frozen representation.

### Cited Findings
- petgraph 0.8.3 provides Graph, StableGraph, GraphMap, MatrixGraph and Csr. Index type defaults to u32 (u8/u16/u32/usize are allowed). StableGraph keeps indices stable on removal but may use more memory and lacks some features — [petgraph docs](https://docs.rs/petgraph/0.8.3)
- petgraph `Csr::from_sorted_edges` requires sorted, unique edges and runs in O(|E|+|V|). That suits a build-once, read-many workload — [petgraph csr.rs](https://docs.rs/petgraph/0.8.3/src/petgraph/csr.rs.html)
- A 2025 arXiv study compared PetGraph, SNAP, GraphBLAS and others on loading, cloning, updates and traversal. For a vector-of-vectors adjacency representation, about 74% of clone time was spent allocating edge memory, so per-node `Vec` adjacency is costly — [Performance Comparison of Graph Representations (arXiv 2502.13862)](https://arxiv.org/html/2502.13862v1)
- Memory-mapped CSR crates exist for graphs larger than RAM, for example `graph_csr` using easy_mmap — [graph_csr](https://docs.rs/crate/graph_csr/1.0.2)

### Inferences
- **Suggested layout** (background knowledge, sizes are estimates):
  - `CellId(u32)`, `NetId(u32)`, `PinId(u32)`; cell type as a `u16` enum; cell parameters in a side table.
  - Net-to-driver and net-to-loads as CSR offset/target arrays, about 8–12 B per pin. At 100M cells × ~4 pins, connectivity is roughly 4–5 GB, which is manageable on a 64–128 GB server.
  - Clock-domain and reset-domain tags per flop as small integers in a parallel `Vec<u16>`.
  - Hierarchical names: intern path *segments* (lasso `ThreadedRodeo` for parallel construction, `RodeoReader` frozen afterwards), plus a parent-pointer hierarchy tree. Never store full flattened strings, which would cost about 100 B × 100M = 10 GB.
- **Bitsets:**
  - `fixedbitset` (used by petgraph) for dense visited sets.
  - `roaring` for sparse sets of flop IDs per domain, or fan-in cone sets that need fast union/intersection.
  - `bitvec` for bit-level slicing of multi-bit nets.
  - Versions and benchmarks were not verified this session.
- **Arenas:** `la-arena`/`id-arena` (rust-analyzer style typed indices), `bumpalo` for temporary allocation, `typed-index-collections`/`index_vec` for type-safe IDs. Background knowledge, not verified.
- Bit-blast only where needed. Keep word-level nets and split to bit level lazily for CDC paths, such as multi-bit bus convergence checks. This avoids a 10–32× blow-up.

### Gaps
- No measured memory footprint for lasso/roaring/bitvec at 100M scale was found. Current crate versions for lasso, roaring, bitvec, fixedbitset, bumpalo and la-arena were not retrieved this session.

## 3. Parallelism and incremental computation

### Takeaway
Use rayon for data-parallel passes (per-flop cone traversal, per-clock-domain analysis). Consider salsa (now 0.28.x) for incremental re-analysis when constraints or waivers change. Note that rust-analyzer itself runs a fork of salsa.

### Cited Findings
- Upstream salsa's latest docs.rs version is 0.28.2, and its RELEASES file includes 0.26.2. Releases are tag-driven through GitHub Actions — [salsa 0.28.2](https://docs.rs/crate/salsa/latest); [salsa RELEASES.md](https://docs.rs/crate/salsa/0.26.2/source/RELEASES.md)
- rust-analyzer bumped salsa to 0.24 in one commit, and its 2025-03-17 release upgraded to the "new salsa", which enables future parallel evaluation and persistence. Older versions used the `ra_ap_salsa`/`rust-analyzer-salsa` fork — [rust-analyzer commit mirror](https://fuchsia.googlesource.com/third_party/github.com/rust-lang/rust-analyzer/+/a7234f8b3af8ad3811e1044aaff0b5bbcb90e61b%5E%21); [rust-analyzer 2025-03-17 release](https://newreleases.io/project/github/rust-lang/rust-analyzer/release/2025-03-17)
- rIC3 shows Rust parallelism in EDA: its competition version is a 16-thread portfolio of IC3, BMC and k-induction — [rIC3 paper arXiv 2502.13605](https://arxiv.org/abs/2502.13605)

### Inferences
- CDC analysis is mostly embarrassingly parallel:
  - clock propagation is a forward BFS from clock roots;
  - domain assignment, synchronizer pattern matching per crossing, and reconvergence checks per destination domain can all run in `par_iter`.
  - Use rayon plus atomic per-node domain bitmasks (`AtomicU64` when there are 64 or fewer domains), or a frontier-based level-synchronous BFS. The latter avoids lock-free worklist complexity.
  - `crossbeam` deques/`SegQueue` are available for irregular worklists (background knowledge).
- **salsa granularity:** queries at module/file level (parse → elaborate → netlist) and at constraint level (SDC → clock groups → crossing list). Per-cell queries would add too much overhead at 100M cells. A simpler alternative is content-hash caching of elaborated netlists on disk (`rkyv`/`bincode`, mmap for zero-copy loads).

### Gaps
- No published benchmarks of rayon-based dataflow on netlists were found. Current rayon/crossbeam versions were not verified.

## 4. SDC (Tcl) parsing in Rust

### Takeaway
Rust SDC parsers are immature: two small dalance crates with no full Tcl semantics. A production tool needs either an embedded Tcl interpreter (real Tcl through FFI, or a Rust Tcl subset such as `molt`) that evaluates SDC commands into Rust callbacks, or reuse of OpenSTA's SDC reader through FFI.

### Cited Findings
- **sdc-parser** 0.1.1 (dalance, MIT/Apache) is built on `combine`. `parse` turns unknown or vendor commands into "unknown command" entries, and `parse_strict` fails on invalid SDC. docs.rs build from May 2025 — [sdc-parser](https://docs.rs/sdc-parser/0.1.1/src/sdc_parser/lib.rs.html)
- **sdcx** 0.1.0 (dalance) is a CLI and library for SDC. Its only release was in Nov 2023 and it is marked unstable — [sdcx (lib.rs)](https://lib.rs/crates/sdcx)
- Neither source confirms support for Tcl variables, procs or `[...]` command substitution — [sdc-parser](https://docs.rs/crate/sdc-parser/latest/source); [sdcx](https://docs.rs/sdcx)

### Inferences
- Real customer SDC uses `foreach`, `set`, `[get_pins ...]` and `proc` heavily, so a static grammar parser will fail. Options:
  - (a) Embed real Tcl 8.6/9 through FFI and register `create_clock`, `set_clock_groups`, `get_*` and similar as commands implemented in Rust. This is what commercial tools and OpenSTA do (background knowledge).
  - (b) Use `molt`, a Rust Tcl subset. It is unverified here and probably inactive.
  - (c) Pre-flatten SDC with OpenSTA (`write_sdc`), then parse the flat output with sdc-parser.
- For CDC, the relevant SDC subset is small: create_clock, create_generated_clock, set_clock_groups, set_false_path, set_max_delay -datapath_only, set_input_delay/-clock, set_case_analysis. A Rust evaluator for this subset is feasible once Tcl control flow is handled.

### Gaps
- `molt` status, OpenSTA SDC reader FFI feasibility and any Rust Tcl bindings (e.g. `tcl` crate) were not researched this session.

## 5. Formal/SAT/SMT backends callable from Rust

### Takeaway
For formal checks inside a CDC tool (glitch-freedom, gray-code verification, handshake protocol, reset-sequence RDC proofs), the strongest options are RustSAT (with CaDiCaL/Kissat back-ends) for SAT and rIC3 for model checking. rIC3 is Rust, BSD-3, and won first place at HWMCC'24 (and claims '25). Bitwuzla/z3 cover word-level SMT.

### Cited Findings
- **rIC3** is a bit-level model checker: IC3 plus a BMC/k-induction portfolio, and its IC3 core is about 1700 LoC. The CAV 2025 paper reports it as top tool in both the bit-level track and the word-level BV track (via bit-blasting) at HWMCC'24 — [rIC3 paper (arXiv 2502.13605)](https://arxiv.org/abs/2502.13605); [Springer CAV 2025](https://link.springer.com/chapter/10.1007/978-3-031-98668-0_9)
- The README claims first place in both tracks at HWMCC 2024 *and* 2025. The 2025 claim is not independently verified. Other details: BSD-3-Clause; inputs are AIGER, BTOR, and SV via `ric3.toml` projects (building needs Yosys + Yosys-Slang, and Bitwuzla for `wlbmc`); `cargo install rIC3`; `check <file> portfolio` runs 16 threads — [rIC3 README](https://raw.githubusercontent.com/gipsyh/rIC3/master/README.md)
- GipSAT, the IC3-specialized SAT solver used in rIC3, was tested on 635 HWMCC'20/'24 cases. rIC3-GipSAT solved 392 vs ABC 357 vs nuXmv 353 (authors' own experiments) — [Deeply Optimizing the SAT Solver for IC3 (arXiv 2501.18612)](https://arxiv.org/pdf/2501.18612)
- rIC3 was earlier reported (DAC 2024) as competitive with IC3ref — [lemma prediction paper arXiv 2411.12749](https://arxiv.org/pdf/2411.12749)
- **RustSAT** has separate crates for its solver interfaces: `rustsat-cadical`, `rustsat-kissat`, glucose and minisat. A SAT 2025 tool paper compares its overhead with PySAT and C++ (MiniSat) — [RustSAT SAT 2025 paper (LIPIcs)](https://drops.dagstuhl.de/storage/00lipics/lipics-vol341-sat2025/LIPIcs.SAT.2025.15/LIPIcs.SAT.2025.15.pdf); [rustsat-benchmarks](https://github.com/chrjabs/rustsat-benchmarks)
- **splr** (pure-Rust CDCL, latest 0.14.0) has only self-reported results (SAT Race 2019) — [splr 0.14.0](https://docs.rs/crate/splr/0.14.0); [SAT-bench](https://github.com/shnarazk/sat-bench)
- Kissat, a condensed reimplementation of CaDiCaL, won the SAT Competition 2020 main track — [Kissat](https://fmv.jku.at/kissat/)

### Inferences
- **Integration strategy:**
  - Emit AIGER or BTOR2 from the Rust IR for the cone of interest, such as a synchronizer plus its source and destination FSMs. Then either call rIC3 in-process (it is a Rust crate, so it can be a library dependency if its API is exposed; unverified) or as a subprocess.
  - For combinational checks (gray-code one-hot transitions, mux-select stability), Tseitin-encode directly to RustSAT with CaDiCaL.
  - z3 crate / bitwuzla are useful for word-level properties but add heavy C++ dependencies. varisat looks unmaintained (background knowledge, not verified).
  - ABC / SymbiYosys stay external subprocess options.
- Avoid pure-Rust solvers (splr, varisat) for production performance. CaDiCaL/Kissat through RustSAT are the safe choice.

### Gaps
- The current status of varisat, the z3 crate, bitwuzla Rust bindings and aiger crates (e.g. `aiger`, `aig`) was not verified. The rIC3 crate version was not retrieved, and neither was the HWMCC'25 official result.

## 6. Existing Rust EDA projects to learn from

### Takeaway
Open-source Rust EDA reference points: rIC3 (formal; Yosys+slang front-end, Rust core), Veryl (full HDL toolchain with an IR-based analyzer), dalance's sv-parser/svlint/svls/sdc-parser family, and Bender (Rust package manager using slang via cxx). Together they validate the "C++ slang front-end + Rust core" hybrid.

### Cited Findings
- rIC3 uses Yosys + Yosys-Slang for its RTL front-end and a Rust model-checking core, which is exactly the hybrid architecture proposed here — [rIC3 README](https://raw.githubusercontent.com/gipsyh/rIC3/master/README.md)
- Bender's `bender-slang` crate shows a production cxx bridge to slang — [bender-slang](https://docs.rs/crate/bender-slang/0.2.0/source/README.md)
- The xlsynth project maintains slang-rs — [slang-rs](https://lib.rs/crates/slang-rs)
- The dalance ecosystem includes sv-parser, svlint, svls, svinst, morty, sdc-parser and sdcx — [sv-parser README](https://docs.rs/crate/sv-parser/0.13.5/source/README.md); [sdcx](https://awesome.ecosyste.ms/projects/github.com%2Fdalance%2Fsdcx)
- Veryl has frequent releases through 2026 (0.17 to 0.20.x) and includes a language server and semantic analyzer — [Veryl blog](https://veryl-lang.org/blog/announcing-veryl-0-17-2/); [Veryl SWoPP2026](https://veryl-lang.org/docs/veryl_swopp2026.pdf)

### Inferences
- **Recommended stack summary:**
  - Front-end: slang/sv-elab through cxx, with Yosys JSON as the MVP route.
  - IR: custom u32-indexed SoA plus CSR, with lasso-interned name segments.
  - Bitsets: roaring/fixedbitset.
  - Parallelism: rayon.
  - Incrementality: salsa at coarse granularity.
  - SDC: embedded Tcl evaluator.
  - Formal: RustSAT-CaDiCaL plus rIC3 via AIGER/BTOR2.
  - Reporting/waivers: serde.
- Spade, Marlin and RHDL (other Rust HDL/simulation projects) were not researched. They are less relevant to static CDC analysis.

### Gaps
- Spade, Marlin, LLHD/moore activity, and any Rust-based CDC/RDC tool (none was found in this pass) were not investigated because of the call budget.
