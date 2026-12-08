# Incremental compilation and incremental computation: theory and frameworks (design input for a Rust SystemVerilog front-end in a CDC/RDC checker)

Scope: the algorithms and published designs behind demand-driven query engines, incremental parsing, fingerprinting, on-disk persistence and their measured costs. Every item is judged for fit with the pipeline parse -> elaborate -> structural netlist graph. Everything is studied as a design to reimplement, not as a library to import.
Research date: December 2026. Primary sources: the rustc-dev-guide, the salsa book, the rust-analyzer docs and blog, Build Systems à la Carte (the PDF was read in full), the Buck2 DICE docs, Eric Lippert on Roslyn, and the Wagner thesis abstract.

## Q1. Demand-driven query systems: rustc red-green, salsa, rust-analyzer layering, Adapton, self-adjusting computation, Build Systems à la Carte, Shake/Bazel/Buck2 DICE

### Takeaway
The proven pattern is a memoized query graph with dynamically recorded dependencies, plus a per-node value fingerprint, plus "try-mark-green" verification that propagates up from the inputs, plus early cutoff when a recomputed value equals its old one. Build Systems à la Carte calls this a suspending scheduler with verifying traces, the Shake cell of its table. Both rustc and salsa use it. Most of the speed comes from two things. The first is firewall or projection queries placed at a summary layer: rust-analyzer's ItemTree, rustc's projection queries. The second is skipping whole sub-graphs that depend only on inputs that rarely change, which salsa does with durability.

### Cited Findings
**rustc query system and red-green algorithm**
- Queries are pure functions that form an acyclic graph. Every access between queries goes through the query context, so the graph is recorded as a side effect of running the compiler — [rustc-dev-guide: Incremental compilation in detail](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- The basic "follow the edges to the inputs" check gives false positives. In the guide's example, `IntValue(x)` changes from 1000 to 2000 but `sign_of(x)` stays `+`, and dependents still re-run. Red-green fixes this by interleaving change detection with re-evaluation — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- How `try_mark_green(node)` works: for each dependency of the node from the previous session, a green dependency means continue, a red one means return false, and an unknown one triggers a recursive try_mark_green. If that recursive call fails, the dependency's query is re-executed and its color checked again; the dependency is red when its new fingerprint differs from the old one. When every dependency is green, the node is marked green without being executed — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- rustc keeps two dependency graphs. The previous graph is loaded immutable, and a new graph is built during the session. When a node is marked green, its node and outgoing edges are copied into the new graph, because normal tracking would have to run the query to record them. At the end of the session the new graph is serialized together with the query result cache — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- Cache promotion: before writing to disk, the results of all green nodes are loaded into memory so that the cache does not shrink. A green node may never have been loaded during the session — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- Query modifiers:
  - `eval_always` re-executes every time and never marks the node green. It is meant for external inputs, and for queries that read the whole source, where tracking would be wasted.
  - `no_hash` skips the fingerprint, so dependents always re-run. It suits results that almost always change, and monolithic collections whose projections are hashed anyway.
  - `cache_on_disk` stores the result, and `feedable` lets a value be fed in later.
  - Source: [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- Projection query pattern: a monolithic query, such as the indexed HIR, feeds small projection queries. The projections act as firewalls, so when the monolith changes only the dependents of changed projections re-run. The pattern combines with `eval_always` and `no_hash` on the monolith — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- The rustc backend (LLVM) is not built from queries. Instead, rustc records which queries ran while generating each codegen unit (CGU) and gives the CGU one dep-node. If that node is green, the object and bitcode files on disk are reused. Otherwise the whole CGU is recompiled — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- Early (2016) design: an "active node" lives in thread-local memory, and lookups create edges automatically. If developers forget to declare the active node, the result is "an overly conservative, but still 'correct'" dependency graph. At that stage the graph had "a single node for all methods in an impl", which is a granularity pitfall — [Rust blog, Incremental Compilation, 2016](https://blog.rust-lang.org/2016/09/08/incremental/)

**salsa**
- Revisions: the database has one global revision counter, which starts at R1. Setting any input bumps it, and each input records the revision in which it last changed. A memo stores its value, its dependencies and their change revisions — [salsa book: algorithm](https://salsa-rs.github.io/salsa/reference/algorithm.html)
- Backdating: if a re-executed function returns a value equal to its previous one, the memo keeps its old "changed-at" revision. Dependents then see it as unchanged. The book's example is adding a comment so that `parse_module` re-runs but produces an identical AST, and `type_check` is not invalidated — [salsa book: algorithm](https://salsa-rs.github.io/salsa/reference/algorithm.html)
- Durability: each input has a durability level, LOW by default or HIGH. salsa tracks, per level, the last revision in which some input of that level changed. A function whose transitive dependencies are all high-durability is verified in O(1) after a low-durability edit, without walking its edges. High durability is intended for data the user isn't actively editing, such as the standard library — [salsa book: algorithm](https://salsa-rs.github.io/salsa/reference/algorithm.html); [salsa book: durability](https://github.com/salsa-rs/salsa/blob/master/book/src/reference/durability.md)
- Cancellation: applying a change bumps the revision and waits for the other threads. A reader that sees the bump panics with a special `Cancelled` value, which the `ide` layer catches and turns into a `Result` — [rust-analyzer architecture.md](https://github.com/rust-lang/rust-analyzer/blob/master/docs/book/src/contributing/architecture.md)

**rust-analyzer layering and invalidation firewalls**
- The crates are layered as follows:
  - `base-db` holds the salsa inputs, with files as opaque `FileId`s.
  - `syntax` is a rowan-based value-type tree with no dependency on salsa.
  - `hir-expand`, `hir-def` and `hir-ty` do macro expansion, name resolution and type inference.
  - `hir` is the API facade.
  - `ide` exposes plain-old-data types.
  - Source: [rust-analyzer architecture.md](https://github.com/rust-lang/rust-analyzer/blob/master/docs/book/src/contributing/architecture.md)
- `ItemTree` condenses one syntax tree into a summary of its items that stays stable across function-body edits. `DefMap` holds the module tree and scopes, and `Body` holds the expressions of one function. The core invariant: "typing inside a function body never invalidates global derived data" — [rust-analyzer architecture.md](https://github.com/rust-lang/rust-analyzer/blob/master/docs/book/src/contributing/architecture.md)
- The parser never fails and returns `(T, Vec<Error>)`. Source inputs are "tens of megabytes at most" — [rust-analyzer architecture.md](https://github.com/rust-lang/rust-analyzer/blob/master/docs/book/src/contributing/architecture.md)
- Matklad's "Three architectures for responsive IDE":
  - The three models are map-reduce indexing (IntelliJ, Sorbet: per-file stubs merged into an index keyed by fully qualified name), header snapshots (clangd, Merlin) and query-based (rust-analyzer).
  - The query model's costs are complexity, slower runs due to dependency tracking, and cache bugs from non-deterministic procedural macros.
  - The article's key claim is that laziness, not incrementality, is what makes an IDE fast. Incrementality is mostly a cache-invalidation strategy.
  - Typing inside a macro does not invalidate caches unless the set of expanded items changes.
  - Source: [rust-analyzer blog 2020](https://rust-analyzer.github.io/blog/2020/07/20/three-architectures-for-responsive-ide.html)

**Build Systems à la Carte (Mokhov, Mitchell, Peyton Jones, ICFP 2018)**
- Definition 2.1 (minimality): a build system is minimal if it executes each task at most once per build, and only if the task transitively depends on inputs that changed since the previous build — [BSalC PDF](https://www.microsoft.com/en-us/research/uploads/prod/2018/03/build-systems.pdf)
- A build system is decomposed into a scheduler (topological, restarting or suspending) and a rebuilder (dirty bit, verifying traces, constructive traces or deep constructive traces). Table 2 places the existing systems:

  | Rebuilder \ Scheduler | Topological | Restarting | Suspending |
  |---|---|---|---|
  | Dirty bit | Make | Excel | — |
  | Verifying traces | Ninja | — | Shake |
  | Constructive traces | CloudBuild | Bazel | — ("Cloud Shake", the paper's proposal) |
  | Deep constructive traces | Buck | — | Nix |

  Source: [BSalC PDF](https://www.microsoft.com/en-us/research/uploads/prod/2018/03/build-systems.pdf)
- Table 1: Shake persists the previous dependency graph and is suspending, dynamic, minimal and supports cutoff. Bazel is restarting and not minimal, since it may restart a task several times as dependencies are discovered, but it does support cutoff. Excel is restarting and has neither minimality nor cutoff — [BSalC PDF](https://www.microsoft.com/en-us/research/uploads/prod/2018/03/build-systems.pdf)
- Verifying traces store only hashes: `recordVT :: k -> Hash v -> [(k, Hash v)] -> VT`. They support dynamic dependencies, minimality and early cutoff. Verifying-trace systems gain little from storing more than one trace per key, so `Map k Trace` is enough — [BSalC PDF](https://www.microsoft.com/en-us/research/uploads/prod/2018/03/build-systems.pdf)
- Constructive traces also store values, which enables shared caches. Deep constructive traces look only at terminal inputs. For n ≥ 2 dependency levels skipped they require deterministic tasks, and they "cannot support early cutoff" except at n levels — [BSalC PDF](https://www.microsoft.com/en-us/research/uploads/prod/2018/03/build-systems.pdf)
- With a dirty bit, early cutoff is hard or impossible: Excel has already marked dependents dirty recursively, and Make cannot mark a file clean without marking its dependents dirty. The suspending scheduler builds dependencies on demand by suspending the current task, which with memoization gives minimality — [BSalC PDF](https://www.microsoft.com/en-us/research/uploads/prod/2018/03/build-systems.pdf)
- Figure 3 is the canonical early-cutoff example: adding a comment to `main.c` stops the rebuild once the compiled object turns out identical — [BSalC PDF](https://www.microsoft.com/en-us/research/uploads/prod/2018/03/build-systems.pdf)

**Buck2 DICE**
- In DICE, keys carry compute and equality functions. Changing a leaf invalidates its reverse dependencies, and only invalidated nodes are recomputed on the next request. Values are versioned, with a history of node states. Early cutoff uses the key's equality — [Buck2: Modern DICE](https://buck2.build/docs/insights_and_knowledge/modern_dice/)
- Invalidated nodes run `check_deps`, which re-checks the recorded dependencies in order before deciding whether to recompute. Dependencies requested in parallel through `joinAll` merge into a series-parallel record: parallel branches are checked concurrently, and series nodes are checked in order with early exit. The checks are non-speculative, so no wasted work has to be cancelled — [Buck2: Modern DICE](https://buck2.build/docs/insights_and_knowledge/modern_dice/)
- A single-threaded core state replaced an earlier design with fine-grained locks, which the speaker found hard to manage — [Buck2: Modern DICE](https://buck2.build/docs/insights_and_knowledge/modern_dice/)
- Pitfalls DICE reports:
  - Key equality is the most error-prone area.
  - Untracked mutable state inside keys can let data flow past dependency tracking.
  - Changing global config invalidates nearly everything.
  - Source: [Buck2: Modern DICE](https://buck2.build/docs/insights_and_knowledge/modern_dice/)

**Adapton and self-adjusting computation**
- Adapton (Hammer, Phang, Hicks and Foster, PLDI 2014, pp. 156–166) is demand-driven and composable. It reports reliable speedups and, in many cases, dramatically outperforms earlier incremental-computation approaches. On "switching" and "swapping" patterns, traditional incremental computation slows down by roughly 4× to 500× while Adapton keeps its speedups. When all output is demanded, Adapton is about 1.5× to 3.5× slower than traditional incremental computation, but still faster than recomputing from scratch — [Adapton project](https://cs.umd.edu/~hammer/adapton); [paper listing](https://www.cs.umd.edu/~mwh/papers/hammer13adapton.html). These figures come from a search-result excerpt and the 2013 tech report; I could not fetch the final PDF (404).
- Acar's thesis (CMU-CS-05-129, 2005) contributes dependence-tracking data structures (dynamic dependence graphs), a change-propagation algorithm, and memoization. It reports O(1) overhead for dependence tracking and introduces "trace stability" as the technique for analyzing how well change propagation works — [Acar thesis](https://www.csd.cmu.edu/sites/default/files/phd-thesis/CMU-CS-05-129.pdf)
- Acar's semantics paper shows that reusing a computation through memoization triggers change propagation, which adapts the reused computation to the side effects that happened since it was created — [JFP: Consistent semantics of self-adjusting computation](https://www.cambridge.org/core/journals/journal-of-functional-programming/article/consistent-semantics-of-selfadjusting-computation/441A28C813BDA23B57F1ED2BB1A7E36E)

### Inferences
- The best fit for an HDL front-end is the Shake / rustc / salsa cell: suspending (demand-driven), verifying traces with 128-bit fingerprints, and early cutoff. Elaboration has dynamic dependencies — parameter values pick generate branches, and a module's parameterization decides which other modules are instantiated — and only a suspending or restarting scheduler handles that minimally. A topological scheduler with static dependencies, as in Make, would over-approximate.
- A suggested firewall layering, mirroring rust-analyzer:
  - `file_text(file)` (input) feeds `parse(file)` (lossless tree).
  - `parse(file)` feeds `file_item_tree(file)`. This holds the module, interface, package and class headers, the port lists with their types, the parameter declarations with default expressions as token-hashes, the instance statements (module name, parameter overrides, port connections as structural summaries), and the declared signals. It contains no source positions.
  - Then come `module_by_name(lib, name)`, the global name table, and `module_signature(def)` with ports and parameters.
  - Then `elaborate_instance(def, param_values)`, keyed by module plus a canonicalized parameter tuple, so instances with the same parameters are shared.
  - Then `module_netlist(def, params)`, a per-specialization structural graph, and `flatten / design_graph`.
  - CDC/RDC analyses are queries over the per-module netlist plus the clock and reset summaries of the instance boundaries.
  - An edit inside an `always` block should invalidate only that module's body netlist. If the module's port summary and its clock/reset summary are unchanged after the change, early cutoff stops propagation at the instance boundary.
- Granularity is the module (or interface or package) specialization, with a further split between the module "signature" (ports, parameters, its clock and reset domain summary) and its "body" (the logic). This is the analogue of rust-analyzer's signature/body split.
- Durability maps cleanly. Vendor or standard-cell libraries, UVM or IP packages, and `+incdir` third-party headers get HIGH durability. User RTL gets LOW. SDC or constraint files and tool options can be MEDIUM.
- Avoid Adapton-style eager dirtying of the full graph, and Acar-style total-order traces. Per-revision verification with global revision counters is simpler and well proven in Rust.
- A query engine with dynamic dependency recording, in the salsa style, can be built in roughly 2–4 kLOC. The key structures are an interned key table, memos holding (value, fingerprint, deps[], verified_at, changed_at, durability), a global revision counter per durability level, and an active-query stack for edge recording. This estimate is my inference, not from a source.

### Gaps
- I could not obtain the final Adapton PDF (the MPI-SWS URL returned 404), so the details of the demanded computation graph and its dirty and clean phases are not cited here.
- Salsa's deep-verify, LRU eviction and "tracked struct" identity rules are not covered in the algorithm page I fetched.
- Acar's measured speedup numbers for change propagation were not retrieved, only the abstract.
- I found no primary source on Bazel's Skyframe internals within budget.

## Q2. Incremental parsing: Wagner–Graham, tree-sitter, Roslyn red-green trees, rowan, reparse-only-changed-item, token diff

### Takeaway
The production pattern is an immutable, position-independent green tree that stores widths, not offsets, and shares subtrees, wrapped in on-demand red cursors that carry parents and absolute offsets. Incremental reparse is local: relex the edited token(s), reparse the smallest enclosing balanced block, and splice the result into the green tree. rust-analyzer reports that full reparse is usually fast enough, so the real incremental payoff comes downstream from fingerprints and early cutoff.

### Cited Findings
- Wagner's 1997 Berkeley thesis, behind the TOPLAS 1998 paper (Wagner and Graham, "Efficient and Flexible Incremental Parsing", TOPLAS 20(2), DOI 10.1145/293677.293678), provides "the first non-operational definition of optimal node reuse" in incremental parsing. It gives algorithms for retaining tokens and nodes during incremental lexing and parsing that are optimal in both space and time. Incremental non-deterministic (GLR) parsing builds a compact form that encodes syntactic ambiguity, which later syntactic or semantic disambiguation resolves — [Berkeley TR UCB/CSD-97-946](https://www2.eecs.berkeley.edu/Pubs/TechRpts/1997/5885.html); [DOI](https://www.doi.org/10.1145/293677.293678)
- In tree-sitter, editing is two steps. First `ts_tree_edit` with an `InputEdit` (start_byte, old_end_byte, new_end_byte and the matching row/column points) adjusts the ranges in the old tree. Then the reparse is passed the old tree and "will create a new tree that internally shares structure with the old tree." Copying a tree is cheap, one atomic reference-count increment — [tree-sitter docs: advanced parsing](https://tree-sitter.github.io/tree-sitter/using-parsers/3-advanced-parsing.html)
- In Roslyn's red-green trees, the green tree is immutable and persistent, built bottom-up, and knows widths but not parents or absolute positions. The red tree is an immutable facade, built top-down on demand and thrown away on every edit. It is usually a small fraction of the green tree: just the spines leading to nodes that callers look at. Green nodes are reused across edits. The cost is complexity, and memory if the red facades grow large — [Eric Lippert: Persistence, facades and Roslyn's red-green trees](https://learn.microsoft.com/en-gb/archive/blogs/ericlippert/persistence-facades-and-roslyns-red-green-trees); [ericlippert.com: red-green trees](https://ericlippert.com/2012/06/08/red-green-trees/)
- rowan (rust-analyzer):
  - It has three layers: GreenNode (untyped, a SyntaxKind tag plus `text_len: TextSize(u32)`, with header and children in one dynamically sized allocation and each child a tagged pointer), SyntaxNode (a cursor with parent and offset), and a typed AST layer.
  - Identical subtrees are deduplicated through an interner, per file for now.
  - SyntaxNode equality is identity: same offset and same green pointer.
  - A thread-local free list avoids allocations during traversal.
  - Memoizing red nodes was rejected because it "more than doubles" memory for fully realized trees.
  - Whitespace and comments are kept in the tree, so trees are lossless. The parser never sees trivia; a TreeSink attaches it, using a heuristic for comment ownership.
  - Incremental reparse is block-level: if an edit is contained in one `{}` block, only that block is reparsed and spliced in, relying on the invariant that braces stay paired.
  - The doc says incremental reparsing matters little for IDE use because full reparse is fast enough.
  - The AST layer has 117 generated node types, all fields optional for error tolerance.
  - Source: [rust-analyzer syntax.md](https://github.com/rust-lang/rust-analyzer/blob/master/docs/book/src/contributing/syntax.md)
- Background on Roslyn and rowan: rowan took its red-green terminology from Roslyn, and rust-analyzer moved from memoized red nodes to cursors — [rust-analyzer syntax.md (Fuchsia mirror)](https://fuchsia.googlesource.com/third_party/github.com/rust-lang/rust-analyzer/+/HEAD/docs/dev/syntax.md)

### Inferences
- For SystemVerilog, the natural reparse units are `module ... endmodule`, `interface/endinterface`, `package/endpackage`, `class/endclass`, `function/endfunction`, `task/endtask` and `begin/end`, which are keyword-balanced the way `{}` is in Rust. An edit inside one module only requires relexing the changed token window and reparsing that one `module...endmodule` span. A balance check on the old versus new token stream inside the span guards the splice; if it fails, fall back to a full-file reparse.
- The SystemVerilog preprocessor is the big complication. `` `define ``, `` `ifdef `` and `` `include `` make the token stream depend on cross-file macro state, so no published source covers incremental parsing under a C-like preprocessor. Recommended design:
  - Make `preprocess(file, macro_env_in)` its own query, whose output is a token stream plus a provenance map.
  - Fingerprint the outgoing macro environment, `macro_env_out`.
  - Treat `` `include `` as a dependency edge.
  - An edit that doesn't touch a directive leaves `macro_env_out` unchanged, so early cutoff stops propagation to later compilation-unit files.
- Since rust-analyzer finds full reparse fast enough, the incremental parser is lower priority than position-independent item trees and per-module fingerprints. A fast full-file parse, around 1–10 MB/s or better (an estimate), plus module-level reuse at the item-tree layer probably captures most of the benefit.
- Use `text_len` (widths) in green nodes, never absolute offsets. Then an edit earlier in the file doesn't change the green subtrees of later modules, which allows pointer or hash reuse.

### Gaps
- I did not retrieve the TOPLAS paper's body, so its exact time bound and the details of sentential-form parsing are not cited. The commonly quoted bound is roughly O(t + s·lg N) for t new terminals and s modification sites, but I could not verify it within budget, so it should not be quoted without checking.
- I found no measured numbers for tree-sitter reparse latency, and tree-sitter's `ts_tree_get_changed_ranges` is not documented on the page I fetched.
- I found no published work on incremental parsing of Verilog or SystemVerilog with a preprocessor.

## Q3. Content addressing and fingerprint design: stable hashing, what to hash, early cutoff

### Takeaway
Fingerprint each query result with a 128-bit stable hash. Anything that varies between sessions or is volatile (session-local ids, absolute source spans) must be hashed through a stable equivalent, such as a path-like id, or left out entirely. rustc itself names spans in query results as a key reuse killer. Early cutoff (salsa's backdating, rustc's green marking, Shake's cutoff) is what turns a whitespace or comment edit into a near-no-op.

### Cited Findings
- After each query computes, rustc computes a 128-bit `Fingerprint` of the result with stable hashing. Values that vary between sessions, such as a `DefId`, are hashed via their stable equivalent, such as the `DefPath`, through the `StableHash` infrastructure. Fingerprints are stored with the dependency graph, so old and new results can be compared without loading the old result — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- Stable ids: a `DefPath` (for example `std::collections::HashMap`) is stable across edits while a `DefId` is not. `DefPathHash` is a 128-bit hash of the DefPath, and on load it is mapped back to the current session's `DefId` through a hash table. `HirId` = owner DefPath + `LocalId`, so moving the owner doesn't change the local ids — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- Fingerprinting is costly and is a main reason incremental compilation can be slower than a non-incremental build. Hash collisions are possible in principle, but the guide says 128 bits make the risk negligible — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- Span information is volatile, and putting it in query results lowers the chance of reuse (rust-lang/rust#47389) — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- Salsa backdating covers the comment case: when a re-executed parse gives an equal AST, the memo keeps its old changed-at revision and dependents are not invalidated — [salsa book](https://salsa-rs.github.io/salsa/reference/algorithm.html)
- Verifying traces store `Hash v` instead of `v` to stay small. Many cloud build systems store hashes of values in their traces and keep a separate content-addressable cache for the contents — [BSalC PDF](https://www.microsoft.com/en-us/research/uploads/prod/2018/03/build-systems.pdf)
- The DICE word-count example: a file rename or typo fix doesn't change the per-directory counts, so equality-based cutoff stops propagation — [Buck2 DICE](https://buck2.build/docs/insights_and_knowledge/modern_dice/)

### Inferences
- Fingerprint rules for the HDL front-end:
  - Stable ids are `(library, module_name)` paths and `(owner_module, local_index)` local ids; `local_index` should be assigned in declaration order within the module.
  - Never put byte offsets, line numbers or `FileId`-dependent pointers in hashed query outputs. Keep spans in a side table, a separate "span map" query that isn't hashed or is marked `no_hash`. Diagnostics re-resolve spans lazily through the stable local ids.
  - Hash item-tree entries as structural content (kind, name, type structure, normalized parameter expressions), never as raw text with trivia, so whitespace and comment edits are cut off at the parse→item-tree boundary.
  - Separate the signature hash from the body hash for each module. Instantiating parents depend only on the signature: port names, directions, widths as parameter expressions, parameters and defaults, and the interface/modport shape. The netlist of a module depends on its body.
  - For CDC/RDC, add a "domain summary" per module specialization as its own fingerprinted query: which ports are clocks or resets, which output ports are registered in which domain, and the synchronizer cells it contains. Edits that don't change this summary cut off whole-design CDC re-analysis.
  - Use a 128-bit non-cryptographic hash, implemented in-house: for example a SipHash-1-3 128 variant, or a xxh3-style 128-bit hash. Hash in a canonical order, never a HashMap iteration order.
- The cost of fingerprinting large results suggests `no_hash` for results that almost always change, such as the full flattened design graph, and hashing only the projections.

### Gaps
- I found no published measurement of fingerprinting time as a share of rustc's incremental time, beyond the guide's qualitative "main reason".
- I did not retrieve the content of rust-lang/rust#47389.

## Q4. Persisting incremental state on disk (rustc incremental directory, formats, mmap) and its cost/benefit

### Takeaway
rustc persists the previous dependency graph (nodes, edges, fingerprints) plus a query result cache, rewriting both in full each session for a cost of a few percent of compile time. Dep-graph memory has been a recurring problem: tens of GB on huge crates, and the dominant item in memory profiles. Streaming or mmap-friendly fixed-size encodings were the fix.

### Cited Findings
- On-disk structures can't be updated in place. Each session rewrites the dependency graph and caches entirely, costing "a few percent" of compile time. Persisted data should be fixed-size plain-old-data to avoid expensive (de)serialization — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- Results flagged `cache_on_disk` are loaded only when their node is green. Green nodes' results are promoted, meaning loaded before the write, so the cache does not shrink — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- Memory problems reported in rustc:
  - A 2017 issue reported that most of the time, over 26 minutes, went to "serialize dep graph", with memory growing from about 10 GB to about 18 GB.
  - A later PR found that a `DepNode -> DepNodeIndex` hashmap accounted for 6 GB of peak memory on the `windows` crate, and cut the peak from 21 GB to 16 GB.
  - Another PR proposed memory-mapping the dep-graph file instead of reading it all up front.
  - A design note says the dep graph dominates memory profiles in incremental builds (a Firefox/Stylo report), and proposed streaming the new graph to disk during compilation.
  - Sources: [rust#39208](https://github.com/rust-lang/rust/issues/39208); [rust PR #109050](https://github.com/rust-lang/rust/pull/109050); [rust PR #95543](https://github.com/rust-lang/rust/pull/95543); [hackmd streaming dep-graph note](https://hackmd.io/9GgAXPtrRSiwBPsI6saa_A). These come from search-result summaries; I could not fetch the hackmd note (connection reset), and the attribution of each figure to a specific PR should be checked before quoting.
- Build Systems à la Carte: a verifying-trace store is the build's persistent "memory" and should be of modest size. Shake persists the previous dependency graph annotated with file content hashes — [BSalC PDF](https://www.microsoft.com/en-us/research/uploads/prod/2018/03/build-systems.pdf)

### Inferences
- For a CDC/RDC checker, the main use case is an interactive, long-lived process: a daemon or language-server-style process that keeps memos in RAM, with no serialization on the hot path. Persistence is then a secondary warm-start path for CI and first open.
- If persisting:
  - Write the dependency graph as a fixed-size columnar layout: a node array `{kind:u16, key_fp:u128, value_fp:u128, edge_start:u32, edge_len:u32}` plus an edge array of `u32` node indices. It can be mmapped and read without parsing.
  - Write the per-module netlist blobs into a content-addressed store keyed by value fingerprint, so unchanged modules aren't rewritten.
  - Include a header with the tool version and options hash, and invalidate wholesale on mismatch.
- Budget for streaming the new graph, or for appending only changed nodes, to avoid rustc's "rewrite everything" cost.

### Gaps
- I found no authoritative current (2025–2026) numbers for rustc's incremental-directory size or load time. One third-party page claimed a 5–10% cold-build overhead, but it had no primary source, so the figure is excluded.

## Q5. Reported speedups and pitfalls (dependency-tracking overhead, granularity, memory)

### Takeaway
Measured benefit depends heavily on the shape of the edit and the structure of the program. Early rustc reported incremental rebuilds at 22%, 16% and under 10% of full rebuild time on some crates, but only 3% faster on another. Adapton shows that demand-driven designs win big for partial demand but lose 1.5–3.5× when everything is demanded. The main pitfalls are coarse granularity, volatile data such as spans in hashed results, fingerprint cost, dep-graph memory, untracked state that breaks key equality, and global inputs that invalidate everything.

### Cited Findings
- Early rustc (2016) results:
  - The incremental rebuild took about 22% of full-rebuild time for `syntex-syntax`, 16% for `regex`, and under 10% for the `futures-rs` `all.rs` test case.
  - On the `futures-rs` library itself it was only 3% faster than compiling from scratch.
  - A first incremental compile can be slower than a normal one, because of tracking overhead.
  - Effectiveness is "very sensitive to the structure of the program being compiled and the change being made".
  - Source: [Rust blog 2016](https://blog.rust-lang.org/2016/09/08/incremental/)
- Granularity pitfall: one dep node for all methods of an `impl` meant that editing one method dirtied all of them — [Rust blog 2016](https://blog.rust-lang.org/2016/09/08/incremental/)
- Fingerprinting is a main reason incremental mode can be slower, and rewriting the on-disk state costs a few percent — [rustc-dev-guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html)
- Adapton: large speedups under partial demand; 1.5–3.5× slower than traditional incremental computation when all output is demanded; traditional incremental computation degrades 4×–500× on switching and swapping patterns — [Adapton project](https://cs.umd.edu/~hammer/adapton)
- Query-based IDEs pay for added complexity, slower runs due to dependency tracking, and cache bugs from non-deterministic inputs such as procedural macros. Laziness matters more than incrementality — [matklad 2020](https://rust-analyzer.github.io/blog/2020/07/20/three-architectures-for-responsive-ide.html)
- DICE pitfalls: key equality bugs, untracked mutable state, and global config invalidating everything. A structural pre-walk made cold runs slower but incremental runs much faster — [Buck2 DICE](https://buck2.build/docs/insights_and_knowledge/modern_dice/)
- Deep constructive traces lose early cutoff, and skipping more than one level of dependencies requires deterministic tasks — [BSalC PDF](https://www.microsoft.com/en-us/research/uploads/prod/2018/03/build-systems.pdf)
- Acar reports O(1) overhead per dependence-tracking operation, the asymptotic claim — [Acar thesis](https://www.csd.cmu.edu/sites/default/files/phd-thesis/CMU-CS-05-129.pdf)

### Inferences
- How this maps to RTL:
  - Instance fan-out acts like Rust's "change `Compiler::new()`" case. Editing a widely instantiated leaf module's signature, such as a synchronizer cell or a common FIFO, must legitimately re-elaborate every parent. The design target is that body-only edits of that leaf re-run only its own netlist and summary queries, then cut off.
  - Global inputs (top selection, `+define+` on the command line, the SDC clock definitions) behave like DICE's config. Model each `define` as a separate input keyed by name, not one blob, so changing one macro invalidates only the files that read it. That needs preprocessor dependency recording of which macros were tested.
  - Parameterized elaboration multiplies the node count by the number of distinct specializations. Key `elaborate_instance` by (module, canonical param tuple) to share them, and use LRU eviction for cold specializations to bound memory.
- Tracking granularity should stay coarse: per module, per item, or per process/always block at most. Never per expression or per net. Keeping dependency edges to thousands or tens of thousands avoids rustc-style dep-graph memory blowups on SoC-scale designs with millions of nets.
- Keep the CDC/RDC analysis itself incremental by splitting it into per-module-specialization local checks (memoized) plus a cross-boundary composition step over the domain summaries. The composition step is the only global pass and should run over summaries, not the flattened netlist.
- Testing discipline: run a "from-scratch vs incremental" differential test after random edits, asserting equal outputs. Without it, the key-equality and untracked-state bugs that DICE and matklad describe go unnoticed. This recommendation is my inference.

### Gaps
- I found no recent (2024–2026) public benchmark comparing incremental and from-scratch rustc on perf.rust-lang.org within budget.
- I found no published incremental-elaboration results for HDL compilers (Verilator, Slang, commercial tools) here; that falls outside this note's scope and may be covered by other researchers.
- I found no numbers on salsa's per-query tracking overhead (nanoseconds per edge).
