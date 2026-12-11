# RTL front end: improvement plan after 0.2.0

| | |
|---|---|
| Status | Phases 1–4 implemented, released in 0.3.0 (2026-12-11) |
| Date | 2026-12-11 |
| Scope | `crates/q3acdc-hdl` (parser and lowering), with small follow-ups in `q3acdc-cdc` and the GUI |

Release 0.2.0 still rejects four groups of SystemVerilog constructs with HDL-E02:

1. keyed and replicated assignment patterns: `'{0: a}`, `'{N{a}}`;
2. `while`, `do…while`, `repeat`, `forever`, `break`, `continue`;
3. `output`, `inout` and `ref` function arguments, and `task`;
4. multi-dimensional unpacked arrays: `logic [7:0] m [4][2]`.

This plan removes all four in four phases, ordered by how often the construct appears in real RTL and by the size of the change. Each phase is committed and tested on its own.

## 1. Starting point

| Area | Today | Where |
|---|---|---|
| Memories | A declaration has at most one unpacked dimension. Lowering creates one variable per word, named `mem[k]`. A variable-index read is a compare-and-mux chain over the words | `ast.rs` (`VarDecl::array`), `lower.rs` (declaration expansion, `mem_read`) |
| Loops | `for` is unrolled when its condition is constant on every pass, at most 65,536 passes (`MAX_LOOP`) | `lower.rs` (`for` in `exec`) |
| Early exit | `return` uses a "done" guard: statements after it run only on paths where it did not fire | `lower.rs` (`exec_guarded`) |
| Patterns | `'{a, b, …}` and `'{default: x}` | `parse.rs` (pattern parsing), `lower.rs` (`param_array`) |
| Functions | Calls are expanded inline at each call site; only `input` arguments; no unpacked array arguments | `parse.rs` (`function_item`) |

## 2. Phase 1: keyed and replicated patterns

**Parser.** Accept every pattern item form:
- positional `'{a, b}`;
- index keys `'{0: a, 3: b}`;
- `default`;
- replication `'{N{a, b}}`;
- member names for packed structs `'{valid: 1, data: d}`;
- type keys `'{int: 0}`.

**Lowering.** Expand a pattern against the shape of its target: one value per element. Precedence is index or member key, then type key, then `default`, as IEEE 1800-2017 §10.9 specifies. Each element takes the width of its own slot, which also fixes the per-element width of `'{default: x}` on a packed target. Errors (HDL-E05):
- a duplicate key;
- an index out of range;
- an element without a value and no `default`;
- positional and keyed items mixed.

**Targets.** Constant parameter arrays, packed vectors and structs, and memories. A whole-memory assignment such as `mem <= '{default: '0};` in a reset branch becomes one assignment per word. This idiom is very common.

**Tests.**
- A unit test for each form and each error.
- Corpus case `F12`: memory reset with `'{default: '0}`, a struct pattern and a keyed parameter table.

## 3. Phase 2: `while`, `do…while`, `repeat`, `forever`, `break`, `continue`

**Parser.** New loop statements in the AST.

**Lowering.**
- **Unrolling:** loops unroll like `for`. The condition, or the `repeat` count, must be constant on every pass, under the same `MAX_LOOP` cap.
- **Signal-dependent condition:** a condition that depends on a signal is not synthesizable and gives HDL-E05 naming the loop.
- **`break` and `continue`:** two more guard flags beside `done`. `break` ends the loop on the paths where it fired; `continue` skips the rest of the current pass on those paths. Both also work in `for`.
- **`forever`:** accepted only if every path through its body leaves by `break` or `return`; otherwise HDL-E05.

**Tests.**
- A priority encoder written as `for` with `break`.
- A `repeat (N)` shift register.
- Nested loops with `continue`.
- The negative cases.
- Corpus case `F13`.

## 4. Phase 3: `output`/`inout`/`ref` arguments and `task`

**Parser.** Allow the three directions on function arguments. The actual argument of an `output`, `inout` or `ref` argument must be assignable; otherwise HDL-E05.

**Lowering.** After the inline expansion of a call, assign each output's final value to its actual argument, left to right, as the standard specifies. `ref` is lowered as `inout`; this is exact because the call takes no time.

**`task`.** Tasks without timing control (no `#`, `@`, `wait`) use the same inline expansion, from `always_comb` and `always_ff`. A task with timing control that only simulation code calls is left out with HDL-W10.

**Arrays.** Unpacked array arguments depend on phase 4; until then they keep a clear error.

**Tests.**
- A function that returns two results through outputs.
- A task called from combinational and sequential blocks.
- The wrong-argument errors.
- Corpus case `F14`.

## 5. Phase 4: multi-dimensional unpacked arrays

This is the largest change.

**AST.** The single unpacked dimension becomes a list, for declarations, ports and parameters: `[4][2]`, `[0:3][0:1]`.

**Names.** Each word is a variable named `m[i][j]`, so RTL names are kept.

**Reads.**
- Indices are applied from left to right. A constant index picks a slice directly; a variable index builds a decoder over that dimension only.
- A partial index such as `m[i]` gives a sub-array. It is valid only where an array is expected: whole-array assignment, a pattern, or an array argument.

**Writes.** Use the decoder approach of today's memory writes, with one guard per dimension.

**Ports and instances.** Array ports are connected word by word, and the shapes must match (HDL-E05 otherwise). Parameter arrays get several dimensions too.

**Analysis and reports.**
- The CDC/RDC engine groups words by stripping one trailing index today (FIFO recognition, RDC-C01 grouping); it must strip every trailing index.
- The GUI's grouping by register name gets the same change.

**Limit.** The cap of 1,048,576 words applies to the product of all dimensions.

**Tests.**
- Unit tests for reads, writes, partial indices and ports.
- Corpus case `F15`: a two-dimensional memory inside an asynchronous FIFO, recognised as CDC-S07.

## 6. Rules for every phase

- No existing corpus result changes.
- Reports stay byte-identical with 1 and 4 threads, and the 1M and 2M benchmark reports stay byte-identical.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace --release` pass; CI passes on Windows and Linux.
- The core stays std-only (no `source =` line in `Cargo.lock`).
- No new rule IDs: HDL-E02 (unsupported) and HDL-E05 (semantic error) cover every error.
- The README, the product specification and `CHANGELOG.md` drop each construct from the "not supported" lists when it lands.

## 7. Execution

| Step | Work | Delivery |
|---|---|---|
| 1 | Phases 1–3 together: they share the parser and statement lowering, so one developer avoids merge conflicts | One branch, merged after review and CI |
| 2 | Phase 4 | Second branch, on top of step 1 |
| 3 | Release 0.3.0 | Tag, packages for Windows and Linux, signed Windows binaries |
