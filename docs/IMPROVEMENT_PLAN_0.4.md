# Q3ACDC 0.4: improvement plan for the most important features

| | |
|---|---|
| Status | Phases A–C released in 0.4.0 (2026-12-12); D–G planned |
| Date | 2026-12-11 |
| Baseline | Release 0.3.0 (110 rules, 155 tests, 87 corpus cases) |

## 1. Why these features

Release 0.3.0 reads most synthesizable SystemVerilog and finds and classifies crossings soundly. The biggest remaining gaps are where Q3ACDC meets a real sign-off flow:

| Gap today | Consequence for a user |
|---|---|
| `set_false_path`, `set_max_delay`, `set_multicycle_path` are ignored (SDC-I01) | The tool cannot say whether the STA constraints match the crossings. A false path on a synchronous path, or a missing exception on a real crossing, goes unnoticed. This is a common sign-off escape |
| No collection commands (`all_inputs`, `all_clocks`, `foreach_in_collection`, `get_object_name`, `-filter`) and no `for`, `while`, `string`, `lappend`, `catch` or arrays | Many production SDC files stop with SDC-E01/E02 and must be rewritten by hand |
| `set_output_delay` is ignored | Output ports have no domain, so a crossing into an output port is not checked |
| No pulse-width check | A one-cycle pulse from a fast clock, synchronized into a slow clock, can be lost, and today it is reported as safe (CDC-S01) |
| Data-hold stability and FIFO full/empty logic are assumed | CDC-S05 and CDC-S07 rely on assumptions that the tool states but does not check |
| No clock-gating or clock-mux checks; the glitch check handles one source only | Glitches on clocks and multi-source glitches are not found |
| RDC has no reset-ordering input, and one severity for every RDC-C01 | Reset crossings that the design's reset sequence makes safe still need a waiver |

The plan orders the work by impact on a real flow. Phases A and B come first: they are what blocks adoption on production designs.

## 2. Phase A: SDC timing exceptions and constraint validation (highest priority)

**Principle.** A timing exception never makes a crossing safe. `set_false_path` tells STA not to time a path; it says nothing about metastability. Q3ACDC therefore uses exceptions for two things only: as declarations of the clock relationship, and as input to a *constraint validation* report that compares the SDC with the crossings found.

### A1. Parse and store the exceptions
- `set_false_path`, `set_max_delay` (with `-datapath_only`), `set_min_delay`, `set_multicycle_path` (`-setup`, `-hold`, `-start`, `-end`).
- Options `-from`, `-to`, `-through`, `-rise_from`, `-fall_to` and similar, with clocks, ports, pins, cells and nets as objects.
- Stored in `Constraints` as one `Exception` record each, keeping the source location.
- They are removed from the ignored list. Unsupported options give SDC-W03 (lenient) or SDC-E02 (strict), as for other commands.

### A2. Clock relationships from exceptions
- `set_false_path -from [get_clocks A] -to [get_clocks B]` in both directions declares A and B asynchronous, like `set_clock_groups -asynchronous`.
- In one direction only, the pair is still treated as asynchronous for CDC, and an info finding notes that the reverse direction is timed.
- If this contradicts another declaration, it is reported with the existing SDC-W02.

### A3. Constraint validation report (new rules)

| Rule | Severity | Finding |
|---|---|---|
| SDC-V01 | warning | An asynchronous crossing with no false path, `-datapath_only` max delay or asynchronous clock group: STA will time it as a synchronous path |
| SDC-V02 | warning | A false path or multicycle path that covers a synchronous path that is not a crossing: it may hide a real timing failure |
| SDC-V03 | error | An exception on the inside of a synchronizer (between stages, or from a stage to its load): it removes the timing that gives metastability time to resolve |
| SDC-V04 | warning | A Gray-coded bus, an asynchronous FIFO pointer or a data-hold bus crossing with no `set_max_delay -datapath_only` (or bus skew limit): bit-to-bit skew is not bounded |
| SDC-V05 | warning | A multicycle path on a data-hold crossing that is shorter than the qualifier's synchronizer latency |
| SDC-V06 | info | An exception that matches no path in the design |

Each finding names the crossing or path and the SDC line. Path matching uses the existing S-IR cone walk: `-through` is a set of nets that the path must pass through, checked in order.

### A4. Tests and corpus
- One corpus case per rule, with positive and negative variants.
- A realistic SDC that mixes `set_clock_groups`, false paths and `-datapath_only` constraints on a design with a Gray FIFO and a handshake.

## 3. Phase B: production SDC and Tcl coverage

### B1. Collections
- `all_inputs`, `all_outputs`, `all_clocks`, `all_registers` (`-clock`, `-edge_triggered`), `get_object_name`, `sizeof_collection`, `foreach_in_collection`, `add_to_collection`, `remove_from_collection`, `filter_collection`.
- `get_* -filter` with the common attribute expressions (`direction == in`, `is_hierarchical`, `ref_name =~ *SYNC*`), and `-of_objects` for pins, cells and nets.

### B2. Tcl
- `for`, `while`, `break`, `continue`, `incr`, `append`, `lappend`, `lsort`, `lsearch`, `lrange`, `join`, `split`, `format`, `string` (`match`, `equal`, `map`, `length`, `range`, `first`, `tolower`/`toupper`), `regexp`/`regsub` on a documented subset, `catch`, `array set/get/names/exists`, `switch`.
- The step budget and nesting limit already protect against runaway loops.

### B3. Units and modes
- `set_units` sets the time unit instead of assuming ns.
- `set_case_analysis` accepts `rising`/`falling` (treated as 1/0 for CDC, with an info finding).

### B4. Tests
- Unit tests per command.
- A corpus case with an SDC written in the style of a production flow: procs, collections and loops, all in one file.

## 4. Phase C: output port domains

- `set_output_delay -clock C [get_ports p]` gives the output port `p` the domain of `C`.
- A new constraint `q3_cdc_output_domain` covers outputs without delay constraints.
- A port driven from another domain is reported like any other crossing (CDC-U01, or safe with a recognised scheme). An output that leaves the design unsynchronized from a domain it is not declared in gets the new rule INP-W03, symmetric to INP-W01.
- Block models and the Accellera abstraction export carry the output domain.

## 5. Phase D: pulse loss and data-loss checks

- **CDC-P01 (error): pulse may be lost.**
  - The crossing's source is shown, by bounded model checking on the source domain, to produce a pulse shorter than one destination period plus one source period.
  - The clock periods come from the SDC.
  - The witness is a waveform with the short pulse.
- **CDC-P02 (info): pulse synchronizer recognised.**
  - Covers toggle-to-pulse: a toggle flop in the source, then an nff, then an XOR edge detector in the destination.
  - Classified as SAFE_STRUCT, scheme `pulse`, with a proven template like the nff schemes.
- **CDC-P03 (warning): data-hold capture too fast.** The source data can change again before the qualifier reaches the destination, given the clock ratio and the synchronizer depth.
- **Unknown periods:** P01 and P03 need clock periods. Without them, the check is skipped with an info finding naming the clocks that have no period.

## 6. Phase E: check what is assumed today

- **Data-hold stability (CDC-S05).** Prove, on the source domain, that the data registers do not change while the request is active. The request is the toggle or level that feeds the synchronizer. Use k-induction with DRAT certification, as for bus coherency.
  - Proved: the finding states it.
  - Refuted: a new error finding with a counterexample.
  - Unknown: a warning.
- **Asynchronous FIFO (CDC-S07).** Prove the pointer invariants on each side:
  - write pointer Gray-coded;
  - full flag raised before the write pointer laps the synchronized read pointer;
  - empty flag raised when the read pointer equals the synchronized write pointer.
  - The certificate changes from "assumed" to "proved" when all of them hold.
- **Bus coherency.** Lift the depth limit on proven buses by reusing PDR invariants across buses of the same structure. This is already cached by structure.

## 7. Phase F: clock structures

- **Integrated clock gating cells.** Recognise them from Liberty `clock_gating_integrated_cell`, or from the latch-plus-AND structure in RTL. The gated clock keeps its root's domain.
  - **CLK-W06:** an enable from another domain that is not synchronized.
- **Clock multiplexers.** CLK-W07 for a clock mux without a glitch-free structure, where the select changes asynchronously to the clocks. A recognised glitch-free mux (two cross-coupled synchronizers) is reported as safe.
- **Glitch check.** Extend it from one source to several sources from the same domain: the SAT model with every source free in one step.

## 8. Phase G: reset domain crossings

- **Reset order constraint.** `q3_rdc_reset_order -before rst_a -after rst_b`, or the Accellera reset-group order. A receiver whose reset is always asserted while the source's reset is asserted is not reported.
- **RDC-C02 (info).** Split out of RDC-C01 for receivers whose reset is in the same reset domain, so that only real crossings are warnings.
- **RDC-S02 (info).** A reset-crossing isolation scheme is recognised: the source's output is gated by a signal synchronized to the receiver's reset.

## 9. Rules for every phase

- Soundness first: no change may turn a real violation into a safe verdict. New "safe" verdicts need a structural template or a proof, and say which.
- Existing corpus results do not change, except where a phase changes a rule on purpose; every such change is listed with its reason.
- Reports stay byte-identical with 1 and 4 threads; the 1M and 2M benchmark reports stay identical, and their run time must not grow by more than 10%.
- The core stays std-only. fmt, clippy (`-D warnings`), all tests and CI on Windows and Linux pass.
- New rule IDs go into the catalog with their severity; the README, product specification and CHANGELOG are updated in the same change.

## 10. Order and releases

| Release | Phases | Content |
|---|---|---|
| 0.4.0 | A, B, C | SDC exceptions and constraint validation, production SDC and Tcl, output port domains |
| 0.5.0 | D, E | Pulse and data-loss checks; proofs for data-hold stability and FIFO invariants |
| 0.6.0 | F, G | Clock gating and clock mux checks, multi-source glitch, reset ordering |

Phases A and B change different parts of the SDC interpreter and can be developed in parallel; C is small and follows A. Phases D and E share the model-checking engine and run one after the other.
