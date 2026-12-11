# Changelog

## 0.4.0 — 2026-12-12

SDC for real sign-off flows (`docs/IMPROVEMENT_PLAN_0.4.md`, phases A–C) and the fixes for the 0.3.0 issue report.

### Timing exceptions and constraint validation (phase A)
- `set_false_path`, `set_max_delay` (`-datapath_only`), `set_min_delay` and `set_multicycle_path` with `-from`/`-to`/`-through` are parsed and stored. They never make a crossing safe.
- A clock-to-clock false path declares the clocks asynchronous; in one direction only it adds SDC-V07.
- Constraint validation (when the SDC has an exception or an asynchronous clock group): SDC-V01 unconstrained asynchronous crossing, SDC-V02 exception on a synchronous path, SDC-V03 exception inside a synchronizer (error), SDC-V04 Gray/FIFO/data-hold bus without `-datapath_only` max delay, SDC-V05 multicycle longer than the qualifier latency, SDC-V06 exception matching no path. Corpus E01–E08.

### Production SDC and Tcl (phase B; issue B2 of the 0.3.0 report)
- Collections: `all_inputs`, `all_outputs`, `all_clocks`, `all_registers`, `foreach_in_collection`, `add_to_collection`, `remove_from_collection`, `filter_collection`, `get_object_name`, `sizeof_collection`, `get_attribute`; `get_* -filter` and `-of_objects`.
- Tcl: `for`, `while`, `break`, `continue`, `incr`, `append`, `lappend`, `lsort`, `lsearch`, `lrange`, `join`, `split`, `format`, `string`, `regexp`/`regsub` (subset), `catch`, arrays, `switch`, `eval`.
- `set_units -time`; `set_case_analysis rising|falling` read as 1/0 (SDC-I02). Corpus S02.

### Output port domains (phase C)
- `set_output_delay -clock` and the new `q3_cdc_output_domain` give output ports a domain; a source asynchronous to it is CDC-U01. INP-W03 flags undeclared outputs driven from a clock domain once any output is declared. Block models and the Accellera export carry output domains. Corpus O01–O03.

### Object names (issue B1 of the 0.3.0 report)
- In SDC object queries, waivers and `q3_cdc_fifo`, brackets are literal: `d[0]` is bit 0 of `d` (never the scalar `d0`), `d[*]` every bit, `d[3:0]` a range. Tcl `string match` keeps character classes.
- A constraint command whose objects match nothing is SDC-E04 (strict) or SDC-W05 (lenient). Corpus S03.

### Other
- 121 rules; 182 tests; 100 corpus cases (159 manifests). Existing results and the 1M/2M benchmark reports are unchanged; no measurable run-time change.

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
