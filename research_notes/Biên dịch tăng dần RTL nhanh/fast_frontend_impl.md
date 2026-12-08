# Fast compiler front-end implementation techniques (cold start), for a std-only Rust SystemVerilog lexer, parser and elaborator

Scope note: about 17 tool calls (searches and fetches), as of 2026-12-07. Many well-known numbers (Jai and Odin claims, the Go compiler's concurrent backend, logos and rustc_lexer throughput, Zig tokenizer MB/s, Verilator parse speed) could not be confirmed from a primary source in this budget. They are listed under Gaps and were not presented as findings.

## 1. Fast lexing (SIMD/SWAR, DFA tables, keyword hashing, zero-copy tokens, throughput)

### Takeaway
The best published lexing results come from data-parallel character classification. simdjson's stage 1 compares 32 bytes per SIMD instruction and the full parse runs at 2-3 GB/s; a TU Delft SIMD lexer reports 12x the throughput of GCC's lexer. Compact token encoding gives a second, layout-based win: Zig stores 5 bytes per token (a u8 tag plus a u32 byte offset), keeps no token text and re-derives the end of a token on demand.

### Cited Findings
- simdjson stage 1 finds structural characters with SIMD compares, "comparing 32 pairs of bytes" per instruction, plus minimal branching. Full parsing reaches more than 2 GB/s on six datasets and 3 GB/s on gsoc-2018 (Skylake, 3.4 GHz). These figures are for full parsing, not stage 1 alone. — [Langdale & Lemire, Parsing Gigabytes of JSON per Second](https://arxiv.org/abs/1902.08318)
- Mison, an earlier design, also finds structural characters with SIMD but then walks bit-vectors in general-purpose registers with branch-heavy loops. simdjson's gain comes from removing those branches. — [simdjson paper](https://arxiv.org/pdf/1902.08318)
- A TU Delft research project built a SIMD-oriented lexer from "sub-lexers", each handling a subset of the grammar, and reports a 12x throughput speedup over GCC's lexer. The absolute GB/s figure could not be extracted because the PDF did not render. — [TU Delft repository (SIMD lexer)](https://repository.tudelft.nl/file/File_0dd21f86-ee80-49e2-b4d1-bdb56f84f265?preview=1)
- Zig token layout is a 1-byte tag plus a 4-byte byte offset, so 5 bytes per token in struct-of-arrays (SoA) storage. The token end and text are recomputed by re-scanning from the offset instead of being stored. — [Zig PR #7920](https://github.com/ziglang/zig/pull/7920)
- An unofficial summary of Andrew Kelley's "Practical DOD" talk: tokens optimized to 5 bytes "using out-of-band storage and computation over memoization", against an original AST node averaging about 120 bytes. — [coconote summary of the talk](https://coconote.app/notes/148a6c66-d149-474f-9d34-d537952f2d4a) (secondary source)
- Carbon's lexer produces a `Lex::TokenizedBuffer` from a `SourceBuffer` as a separate phase, with "vectorized storage" and flyweight handles passed around. — [Carbon toolchain architecture](https://docs.carbon-lang.dev/toolchain/docs/)
- Reported Carbon targets are lex plus parse at 10M LoC/s and semantic analysis at 1M LoC/s. Only secondhand sources state these: a Reddit summary of Chandler Carruth's CppNow 2023 talk, and a project citing the talk at "100 ns/line lex+parse, 1 µs/line semantics". No official Carbon document found states them. — [Reddit r/ProgrammingLanguages](https://redlib.hbubli.cc/r/ProgrammingLanguages/comments/1co8qpv/flat_ast_and_states_machine_over_recursion_is); [do-compiler README](https://github.com/v-pan/do-compiler); [CppNow 2023 session](https://schedule.cppnow.org/session/2023/modernizing-compiler-design-for-carbons-toolchain/)
- A Hacker News counterpoint: lexing is rarely the bottleneck, and semantic analysis, type checking and codegen dominate. — [HN thread 44560871](https://hn.svelte.dev/item/44560871)

### Inferences
- For SystemVerilog in std-only Rust:
  - Lex over `&[u8]` (the file is mostly ASCII; validate UTF-8 only inside strings and comments).
  - Emit `Token { kind: u8, start: u32 }` into SoA vectors, giving 5 bytes per token.
  - Re-scan to get a token's length when needed, or store a u32 end offset if re-scanning proves costly.
- A 256-entry byte-class table, `[u8; 256]`, plus a `match` on the class is the std-only way to build a table-driven DFA.
  - SWAR over `u64` (or `std::arch` SSE2/AVX2/NEON, which are std) can skip runs of identifier characters, whitespace and comment bodies.
  - `std::simd` was still nightly-only as last known; this could not be re-verified here.
- SystemVerilog has about 250 keywords, and the set depends on the `` `begin_keywords `` version.
  - A perfect hash of (length, first byte, last byte), or a match on length followed by a comparison of the bytes, is std-only and avoids a general HashMap.
  - Index the keyword table by the active `begin_keywords` version.
- The preprocessor (`` `define ``, `` `include ``, `` `ifdef ``) runs on the token stream in SystemVerilog. Macro expansion, not raw lexing, is likely the dominant cost in real HDL code, so budget the optimization effort there.
- Against the targets: 10M LoC/s at about 40 bytes per line is about 400 MB/s, which a scalar table-driven lexer can plausibly approach. simdjson-class 2-3 GB/s needs SIMD classification.

### Gaps
- No primary-source MB/s figures were found for rustc_lexer, logos, the Zig tokenizer, Carbon's lexer (measured), Jai or Odin.
- The TU Delft paper's absolute numbers and hardware were not obtained.

## 2. Parsing and AST layout (DoD, SoA, u32 indices, postorder arrays, Pratt, error recovery)

### Takeaway
Flattening the tree has measured wins.
- Zig's SoA AST rework: parse-only wall time 22% faster, `zig fmt` on the standard library 11.4% faster, peak memory 19.3% lower.
- A flattened Rust interpreter AST (arena plus u32 indices) ran 2.4x faster than a Box tree. 38% of the Box version's time went to `free`.
- Carbon stores its parse tree as a postorder array produced by an iterative, explicit-state-stack parser.

### Cited Findings
- Zig PR #7920 (merged February 2021): node = 1-byte tag + 4-byte `main_token` + two u32 children (lhs, rhs). That is 13 bytes per node with no padding to 16 because of SoA storage.
  - Parse only: 15% fewer cache misses, 28% fewer instructions, 26% fewer cycles, 22% faster wall clock.
  - `zig fmt` on the standard library: peak memory 84.7 down to 68.4 MiB (-19.3%), instructions -14.2%, cycles -11.8%, wall 0.390 down to 0.345 s (-11.4%).
  - Cache misses rose 34.5% in the `zig fmt` run, so the gain there came from fewer instructions. — [Zig PR #7920](https://github.com/ziglang/zig/pull/7920)
- Kelley's talk (secondhand quote from the Swift Forums) reports these figures after shrinking Zig IR instructions: -39% wall clock, -40% peak memory, -53% cache misses. — [Swift Forums post](https://forums.swift.org/t/what-are-the-benefits-of-minimizing-the-memorylayout-size-stride-of-a-struct/74205/3)
- A TU Delft thesis attributes "over 30%" improvement in type checking and IR generation to the Zig AST restructuring. — [TU Delft thesis](https://repository.tudelft.nl/file/File_5748302e-41df-4214-b489-32eca09e39bf)
- A later refinement, per Mitchell Hashimoto's write-up: an 8-byte node data field, with an array of four trees going from 32 to 20 bytes (-37.5%). — [mitchellh.com/zig/parser](https://mitchellh.com/zig/parser)
- Carbon parse tree layout:
  - Storage is postorder: parent nodes follow their children, and each node holds a kind, a token, a `has_error` bit and an optional `subtree_size`.
  - Each kind has either a bracketing opening node or a fixed child count.
  - It is "an efficient layout to produce with vectorized storage, requiring little context to be maintained during parsing."
  - The team may drop `subtree_size` if it is "a meaningful cost". — [Carbon parse.md](https://github.com/carbon-language/carbon-lang/blob/trunk/toolchain/docs/parse.md)
- Carbon parser design:
  - It is a state-stack loop with no recursion. It pops a state and dispatches to a `Handle*` function, and "the next state is always pushed last."
  - Operator precedence is kept on the same stack.
  - Error recovery:
    - `InvalidParse`, `InvalidParseStart` and `InvalidParseSubtree` nodes keep the tree structurally valid.
    - `ReturnErrorOnState` suppresses cascading diagnostics.
    - The parser must consume at least one token on an error to guarantee progress.
    - `SkipPastLikelyEnd` handles resynchronization. — [Carbon parse.md](https://github.com/carbon-language/carbon-lang/blob/trunk/toolchain/docs/parse.md)
- Carbon nodes live in `SmallVector<NodeImpl>`, indexed by an `int32_t` wrapper. Distinct phases each produce an output structure instead of using callbacks, for locality. — [Carbon toolchain architecture](https://docs.carbon-lang.dev/toolchain/docs/)
- Flattened versus Box AST in Rust (Adrian Sampson, about 100M nodes):
  - Box version 3.1 s, flat version 1.3 s (2.4x).
  - Skipping `free` brought the Box version from 3.1 to 1.9 s, so about 38% of its time was deallocation.
  - With no free in either build, the flat version was still 1.5x faster. — [Cornell: Flattening ASTs](https://www.cs.cornell.edu/~asampson/blog/flattening.html)
- Tweede Golf (Roc parser case study in Rust):
  - Replacing arena references with `Box` raised allocations from 46 to 399,862 and runtime from 25.1 to 42.5 ms; the arena version was 1.69x faster.
  - The full DoD rewrite (SoA, side arrays for whitespace, tagged u32 indices): 12% less memory and 1.12x faster.
  - The non-DoD parser ran out of memory under criterion. — [Tweede Golf DoD case study](https://tweedegolf.nl/en/blog/88/data-oriented-design/)

### Inferences
- Most of the win comes from arena or flat allocation, not removing Box alone; SoA gives a further 10-20% (Tweede Golf 1.12x, Zig 11-22%).
- Parse SystemVerilog into a postorder or preorder `Vec<Node { kind: u16, token: u32, a: u32, b: u32 }>`, with variable-length children in a side `extra: Vec<u32>`, following Zig's `extra_data`.
- An iterative state-stack parser (Carbon style) avoids stack overflow on deeply nested `begin`/`end` blocks or expressions without needing a thread with a large stack.
- Pratt parsing over SystemVerilog's roughly 20 precedence levels fits naturally into either a state stack or recursion.
- Keep trivia (whitespace and comments) out of the main node array (Tweede Golf "spaces in separate arrays"). Store it only if a formatter or language server needs it.

### Gaps
- No measured cost of error recovery in a production compiler was found.
- No primary-source per-node byte counts were found for slang, Verilator or rustc.

## 3. String interning, symbol tables and hashing

### Takeaway
rustc uses FxHash-family hashers. rustc-hash 2.x replaced Firefox's FxHash with a polynomial hash plus a final rotation, and a wyhash-inspired compression for strings, designed by Orson Peters; it was "slightly better" for rustc, and 2.1.1 fixed a large-map regression. The standard design is an arena of bytes plus a hash map from string to u32 symbol.

### Cited Findings
- rustc-hash 2.0 replaced the fxhash algorithm with a new hasher by Orson Peters, "measured to have slightly better performance for rustc" with better theoretical properties. 2.1 added a "significantly better string hasher". 2.1.1 fixed a regression on large hashmaps in rustc (rust-lang issue #135477). — [rustc-hash CHANGELOG](https://docs.rs/crate/rustc-hash/2.1.1/source/CHANGELOG.md)
- Current rustc-hash design: a polynomial hash finished with a single bit rotation, plus a wyhash-inspired compression function for strings and slices. — [rustc-hash repository](https://github.com/rust-lang/rustc-hash)
- In a downstream benchmark (Turbopack), the 1.1 to 2.1 upgrade gave a tiny regression within noise. — [Next.js commit via semanticdiff](https://app.semanticdiff.com/gh/vercel/next.js/commit/fd27e588bd968bc3e792b74ae40c36e327dee68c)
- mold interns symbol names in hash bins with thread-local buffers during parallel parsing. This avoids a shared concurrent map in the most allocation-heavy phase. — [mold paper, arXiv 2608.23228](https://arxiv.org/abs/2608.23228). The claim comes from a search snippet; the abstract page fetched did not show this detail.

### Inferences
- A std-only interner:
  - Store string bytes in a `Vec<u8>` arena, or in chunked `Vec<Box<[u8]>>` chunks so slices never move.
  - Keep a `HashMap<&'static str or (u32 start, u32 len), Sym, BuildHasherDefault<MyFxHasher>>` and a `Vec<(u32, u32)>` for reverse lookup.
  - Copy the roughly 20 lines of FxHash (`rotate_left(5) ^ word, wrapping_mul(0x517cc1b727220a95)`) or a wyhash-style mixer into the core. No crate is needed.
- SipHash, std's default, is DoS-resistant but slower on short keys. Compiler inputs are trusted enough that Fx or wyhash-style hashers are the norm (rustc).
- Pre-intern all SystemVerilog keywords and system task names (`$display` and so on) at startup, so their Sym values are constants.

### Gaps
- No primary-source table comparing FxHash, wyhash, aHash and SipHash on identifier-sized keys was found in this budget.

## 4. Parallelism in front-ends

### Takeaway
rustc's parallel front-end (Rayon, `-Z threads=8`) cuts compile time by up to 50%: Cargo's front-end went from 10.2 to 5.9 s. It costs 0-2% in single-threaded mode and up to 35% more memory. As of the 2026 project goals it is still not stabilized; testing and correctness block it. mold shows the most aggressive design: parse everything in parallel eagerly, then run symbol resolution as a separate parallel pass with CAS. It is 2.4-16.1x faster than lld, and no single optimization dominates.

### Cited Findings
- rustc parallel front-end (November 2023):
  - Up to 50% reduction with `-Z threads=8`. Cargo release build: front-end 10.2 down to 5.9 s, back-end 6.2 down to 5.3 s.
  - Up to 35% more memory.
  - The single-thread mode of the parallel build is 0-2% slower than the serial front-end.
  - Built on Rayon, mutexes, RwLocks and atomics, with a jobserver to cap total threads.
  - Changes were needed at "a relatively small number of key points." — [Rust blog](https://blog.rust-lang.org/2023/11/09/parallel-rustc/)
- 2025 H1 goals work fixed deadlocks and changed the work-stealing scheduler, and claims 20-30%+ overall compile time reduction. — [Rust project goals 2025h1](https://rust-lang.github.io/rust-project-goals/2025h1/parallel-front-end.html)
- 2026 goal:
  - Lacks "robust testing mechanisms to guarantee correctness and consistency."
  - Plans a new test suite, Cargo enablement and a stabilization report.
  - Treats performance as long-term work. — [Rust project goals 2026](https://rust-lang.github.io/rust-project-goals/2026/parallel-front-end.html)
- mold (Rui Ueyama, arXiv August 2026, accepted to ASPLOS 2027):
  - 2.4-16.1x faster than lld and up to 112x faster than GNU ld.
  - It "applies data parallelism systematically across the entire linking pipeline."
  - Decoupling symbol resolution from archive processing is the key structural change.
  - The ablation shows no single dominant optimization. — [mold paper](https://arxiv.org/abs/2608.23228)
- mold eagerly parses all input files, archive members included, in parallel. Only then does it resolve symbols as a separate parallel pass using atomic compare-and-swap; string merging uses a specialized concurrent hash table. — search snippet of the [mold paper PDF](https://arxiv.org/pdf/2608.23228)
- mold's earlier design doc used TBB `parallel_for_each` and `concurrent_hash_map`. Symbol resolution "throws all symbol strings into a hash table" and is among the most compute-intensive stages. — [mold design.md](https://github.com/rui314/mold/blob/main/docs/design.md); [LLVM-dev thread](https://lists.llvm.org/pipermail/llvm-dev/2021-April/149655.html)
- LLVM-dev advice for a hand-rolled concurrent map: "a simple array of hashmaps, one lock per map, sharded by key." — [LLVM-dev Concurrent Hashmap](https://lists.llvm.org/pipermail/llvm-dev/2021-April/149655.html)
- Surelog, a SystemVerilog front-end, does multithreaded parsing and splits large files, modules and packages for multithreaded compilation. — [Surelog README](https://github.com/QuantamHD/Surelog)

### Inferences
- SystemVerilog fits per-file parallel lex and parse well (compilation units are mostly independent), with these exceptions:
  - `` `define `` state leaks across files in single-compilation-unit mode.
  - `` `include `` requires preprocessing in order. Run a cheap serial pass over the macro and define dependencies, or parse in parallel with per-file preprocessor snapshots.
- Elaboration (parameter resolution and generate blocks) parallelizes per unique module and parameterization, mold-style: collect all modules in parallel, then resolve in a second pass.
- Std-only work distribution:
  - Use `std::thread::scope` with an `AtomicUsize` work index over a file list sorted by size, largest first. This is simpler than work stealing and enough for coarse per-file tasks.
  - Give each thread a local interner and merge the results, or use a sharded `[Mutex<HashMap>; 64]` keyed by the top hash bits.
- Expect rustc's lesson: memory rises and single-thread overhead must stay at or below 2%.

### Gaps
- The Go compiler's concurrent backend (`-c` flag) speedups, Zig's parallel semantic analysis status and Carbon parallelism plans were not verified in this budget.

## 5. I/O: mmap versus read, Windows file-system cost

### Takeaway
On Windows, per-file open and close is the dominant fixed cost, not bandwidth. Mercurial measured `CloseHandle` at 1-10 ms against under 100 µs for writes, worse with Defender active, and added a background closing thread. Excluding the build tree from antivirus halved one user's runtime.

### Cited Findings
- Mercurial: on Windows, `CloseHandle()` often takes 1-10 ms, while other I/O such as writes takes under 100 µs. Another measurement: about 1 µs for most operations against about 1 ms for close, roughly 1000x slower. — [mercurial-devel 2015-09](https://www.mercurial-scm.org/pipermail/mercurial-devel/2015-September/073677.html); [Mozilla dev-platform](https://groups.google.com/g/mozilla.dev.platform/c/yupx2ToQ5T4/m/WAMC_Q-DCAAJ)
- Big wins from background closing come "when anti virus (such as Windows Defender) is running". After adding the build tree to the exclusions, one user saw runtime halve. — [Mozilla bug 1304791](https://bugzilla.mozilla.org/show_bug.cgi?id=1304791)
- Mercurial added a background file closer thread for this reason. — [mercurial-devel patch](https://www.mercurial-scm.org/pipermail/mercurial-devel/2016-January/078038.html)
- A Rust crate exists for the same Windows close latency: `close_already`. — [docs.rs close_already](https://docs.rs/crate/close_already/0.2.1)

### Inferences
- For a read-mostly compiler:
  - Use `std::fs::read` (a single allocation sized from metadata) per file, issued from the worker threads so open and close latency overlaps.
  - Drop handles off the critical path; reads do not trigger the write-close scan as severely.
  - mmap is not in std (it needs `unsafe` plus OS FFI) and gains little for small source files.
- Defender-style scanning is an environment factor. Document a "Dev Drive / exclusion" recommendation instead of trying to work around it in code.

### Gaps
- No modern (2024-2026) primary benchmark of read versus mmap on NTFS against ext4 for many small files was found. Dev Drive (ReFS) numbers were not gathered.

## 6. Allocation: arenas, bump allocation, avoiding Box trees, bytes per token and node

### Takeaway
Arenas and flat vectors are the single biggest allocation win. Box to arena gave 1.69x (Roc). Freeing a Box tree cost about 38% of runtime (Sampson). Zig reports 5 bytes per token and 13 bytes per AST node.

### Cited Findings
- Box tree versus arena: 399,862 allocations against 46, and 42.5 against 25.1 ms. — [Tweede Golf](https://tweedegolf.nl/en/blog/88/data-oriented-design/)
- About 38% of time was spent freeing a Box-based AST; the flat version showed negligible free cost. — [Cornell: Flattening ASTs](https://www.cs.cornell.edu/~asampson/blog/flattening.html)
- Zig: 5 B per token and 13 B per node in SoA. Shrinking IR instructions gave -40% peak memory (talk, secondhand). — [Zig PR #7920](https://github.com/ziglang/zig/pull/7920); [Swift Forums](https://forums.swift.org/t/what-are-the-benefits-of-minimizing-the-memorylayout-size-stride-of-a-struct/74205/3)
- Carbon: vectorized storage "minimizes memory allocation overhead" and "enables better read caching". — [Carbon toolchain architecture](https://docs.carbon-lang.dev/toolchain/docs/)

### Inferences
- For a one-shot CLI, skip teardown entirely: `std::mem::forget` the big arenas, or `std::process::exit` after writing output. This captures the 38% free-cost lesson.
- Pre-size vectors from file length: tokens are roughly bytes/4 to bytes/6, nodes roughly tokens/2. This avoids reallocation churn. These ratios are heuristics; measure them on real RTL.

### Gaps
- No primary-source bytes per node for slang, rustc or Clang was found.

## 7. Published throughput benchmarks (general compilers and HDL front-ends)

### Takeaway
Hard numbers are scarce.
- TCC: 859k lines/s and 29.6 MB/s for compile, assemble and link on a 2.4 GHz Pentium 4, about 9x GCC -O0.
- Carbon targets 10M LoC/s lex+parse and 1M LoC/s semantics, according to secondhand reports.
- No published lines-per-second figure for slang or Verilator was found; slang only self-describes as "fastest".

### Cited Findings
- TCC 0.9.22: 1,950,947 lines (67.2 MB, header-inflated) in 2.27 s, giving 859,000 lines/s and 29.6 MB/s. GCC 3.2 -O0: 20.0 s, 98,000 lines/s, 3.4 MB/s. Pentium 4 at 2.4 GHz, including assembly and linking. — [TCC homepage](https://bellard.org/tcc/)
- Carbon goals: 10M LoC/s lex+parse, 1M LoC/s semantic analysis (secondhand, from the CppNow 2023 talk). — [Reddit summary](https://redlib.hbubli.cc/r/ProgrammingLanguages/comments/1co8qpv/flat_ast_and_states_machine_over_recursion_is); [do-compiler](https://github.com/v-pan/do-compiler)
- A 2019 hobby project blog claims a self-hosted parser at a million lines per second. — [Kammerdiener blog](https://kammerdienerb.github.io/blog/7-10-2019-self-hosting-a-million-lines-per-second-parser/7-10-2019-self-hosting-a-million-lines-per-second-parser.html) (title only, not read)
- slang: "the fastest and most compliant SystemVerilog frontend (according to the open source chipsalliance test suite)". No timing numbers were given. It provides `--parse-only` and `--time-trace` (Chrome trace JSON) for self-measurement. — [sv-lang.com](https://sv-lang.com); [slang GitHub](https://github.com/MikePopoloski/slang)
- Surelog: multithreaded parsing; its elaboration trees for BlackParrot and Ariane match Verilator's (a correctness claim, not a speed claim). — [Surelog README](https://github.com/QuantamHD/Surelog)

### Inferences
- A realistic bar for a new SystemVerilog front-end: beat slang on its own `--parse-only --time-trace` measurements on public corpora (CVA6/Ariane, BlackParrot, OpenTitan), and report MB/s and lines/s separately.
- Report results after preprocessing too, because `` `include `` inflates line counts (as the TCC header-inflated lines show).

### Gaps
- No primary-source numbers were found for Jai (claimed about 1M LoC/s), Odin, Go, the Zig tokenizer or parser in lines/s, Verilator parse time, or slang lines/s.
- The Carbon targets need the talk video or slides for confirmation.
