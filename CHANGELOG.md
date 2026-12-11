# Changelog

## 0.3.0 — 2026-12-11

RTL front end, the four phases of `docs/FRONTEND_IMPROVEMENT_PLAN.md` (corpus cases F12–F16):
- Assignment patterns in every form: index keys `'{0: a}`, replication `'{N{a}}`, struct member names, type keys and `default`, with per-slot element width; whole-memory assignment such as `mem <= '{default: '0};`.
- `while`, `do…while`, `repeat`, `forever`, `break` and `continue`, unrolled like `for`; a signal-dependent loop condition is HDL-E05.
- `output`, `inout` and `ref` function arguments; `task` without timing control (a timed task called only from simulation code is left out with HDL-W10).
- Multi-dimensional unpacked arrays (`m [4][2]`): variable indices per dimension, sub-arrays, nested patterns, array ports and array function/task arguments; word-select writes with a variable address.
- 155 tests; 87 corpus cases. Existing corpus results and the 1M/2M benchmark reports are unchanged.

## 0.2.0 — 2026-12-11

Fixes for the 16 issues of the 2026-12-10 review report. Every issue has a regression case in `corpus/p1` (F01–F11, S01, A11–A14).

### RTL front end (F1–F11)
- Size casts by any constant expression: `$bits(x)'(e)`, `(W+1)'(e)`.
- Unpacked dimension `[N]` (= `[0:N-1]`); constant parameter arrays with `'{a, b, …}` and `'{default: x}`.
- Declarations inside `begin…end` blocks and functions; `return` in functions.
- Variable-base `+:`/`-:` part select on the left-hand side, lowered as a decoder.
- Generate `case`, also inside generate `for`.
- Loop variables of any integer type (`int unsigned`, `integer`, `bit`…).
- Attributes with values, `(* a = "v" *)`.
- `$fatal`/`$error` (HDL-E05), `$warning` (HDL-W09) and `$info` (HDL-I02) in taken generate branches.
- Simulation-only code is left out with a warning instead of stopping the run: `initial`/`final` and `always` without an event control (HDL-W10), uncalled non-synthesizable functions (HDL-W11).
- Error recovery: one error per bad statement, procedural context kept.

### SDC (S1)
- Tcl `proc` (default and `args` parameters, `return`), `upvar`, `global`, `info exists`, `error` (SDC-E03).
- A `proc` that would redefine a built-in command is refused (SDC-W04).

### CDC / RDC analysis (A1–A4)
- Data-hold captures: an enable may use input ports or black-box outputs declared in the destination clock, and source registers held like the data inside the term gated by the synchronized control. Rejections name the offending leaf.
- A memory read through a destination-domain address is never taken for a synchronizer stage (CDC-U01 when unsafe).
- Asynchronous FIFOs: recognised automatically from Gray-coded pointer synchronizers, or declared with the new `q3_cdc_fifo -memory <glob>`; reported as CDC-S07 (SAFE_STRUCT, scheme `fifo`).
- RDC-C01 is reported once per (source register, receiver register), and not at all when the receiver cannot capture while the reset is asserted.

### Other
- Schematic layout: the destination stays in column 0 when its own output feeds back into its enable.
- 110 rules; 130 tests in 43 suites; 82 corpus cases.

## 0.1.0

First version: roadmap milestones P0–P4.
