# Algorithms and Formal Methods for CDC/RDC Verification (catalogue for a high-performance Rust implementation)

Research date: 2026-12-07. Budget: about 20 tool calls. Primary texts read in full: Kumar/Khan/Mittra (arXiv 2406.06533, DVCon EU 2023), Viswanathan/Takara/Kwok/Ahmed (Mentor, DVCon 2018 RDC), Hsiung/Hari/Khare (MediaTek/Mentor DVCon glitch paper), Accellera CDC 0.5 public-review draft (112 pages, April 2025), IBM patent US9268889. Everything else comes from search snippets or abstracts and is labelled that way.

Labelling convention: anything under **Cited Findings** carries a source link. Anything under **Inferences** is my own engineering synthesis, including textbook CS algorithms (Lengauer-Tarjan, Kildall dataflow, IC3) that I did **not** re-verify against a source in this session. The report writer should treat those as design proposals, not as cited fact.

---

## 1. Clock and reset domain inference (dataflow, constant propagation, clock relationships, gating and muxes)

### Takeaway
None of the sources I could read publishes the internal clock-inference algorithm of a commercial tool. The published material defines the *inputs* and *outputs* of inference instead: clock and reset declarations, clock groups, constants or case analysis, static signals, and virtual clocks. The Accellera standard (1.0, approved March 2026) now gives a normative vocabulary for these, which a new tool should adopt as its internal schema.

### Cited Findings
- Mentor/Questa-style setup declares clock and reset sources explicitly, e.g. `netlist clock clk1` and `netlist reset hrst -async -active_low`. Domain inference then propagates from these declared roots. — [Viswanathan et al., DVCon 2018](https://dvcon-proceedings.org/wp-content/uploads/a-specification-driven-methodology-for-the-design-and-verification-of-reset-domain-crossing-logic.pdf)
- Accellera CDC 0.5 draft defines a clock group as "a set of clocks that are synchronous to each other in a design", for example `cdc_set_clock_group -name large_domain -clocks {gck0;gck1}`. Clocks in different groups are treated as asynchronous. — [Accellera CDC 0.5 Public Review Draft, Table 6](https://www.eda.org/images/downloads/drafts-review/CDC_0.5_Public_Review_Draft_2025.04.14.pdf)
- The Accellera port `-type` enum is `{data, clock, virtual_clock, async_reset, cdc_control, rdc_control, virtual_reset}`. A synchronous reset is typed as `data`. `virtual_clock` "defines a virtual clock port that does not match an actual port in the module". The `-logic` attribute is `{combo, inverter, glitch_free_combo, internal_sync}`, and its absence means "the port directly reaches a sequential element". — [Accellera CDC 0.5 draft, §4.3](https://www.eda.org/images/downloads/drafts-review/CDC_0.5_Public_Review_Draft_2025.04.14.pdf)
- Port attributes also include `associated_from_clocks`, `associated_to_clocks`, associated resets, `ignore`, `cdc_static`, `constant`, `associated_outputs` and `cdc_data_from_clock` (mandatory for `cdc_control` ports, single clock only). — [Accellera CDC 0.5 draft TOC and §4.3](https://www.eda.org/images/downloads/drafts-review/CDC_0.5_Public_Review_Draft_2025.04.14.pdf)
- Kumar et al. list the CDC constraints designers write: false paths, static and constant signals, and so on. They note "a wrong CDC constraint or assumption could lead to an incorrect structural analysis". Their remedy is to auto-generate SVA that checks each constraint. A static signal with a condition, for example, becomes `assert property(@(posedge clk) !$stable(sig) |-> !sig_static_cond);`. — [Kumar, Khan, Mittra, arXiv 2406.06533](https://arxiv.org/pdf/2406.06533)
- A patent exists on identifying CDC failures "in the presence of multiple modes", which is the case-analysis or mode-merging problem for clock muxes. — [US10935595 (USPTO)](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/10935595) (title only seen; content not read)

### Inferences
- **Recommended algorithm: lattice-based forward dataflow over the netlist graph (Kildall-style worklist).** Each net carries a value from a finite lattice:
  - `ClockSet` is a set of (root clock, polarity, inversion/gating tag), with ⊥ = no clock and ⊤ = conflicting.
  - `Const` is the constant/X lattice {⊥, 0, 1, ⊤}, propagated first. This implements SDC `set_case_analysis` and `set_logic_*` and lets mux branches be pruned.
  - Transfer functions: a buffer or inverter passes the set through, flipping polarity on inversion. An ICG or AND gate whose enable is not a clock passes the clock and tags it "gated". A mux with a constant select passes the selected input. A mux with an unknown select takes the union of the inputs and marks the result a "clock-mux". A divider flop (Q fed back to D, clocked by c) creates a generated clock derived from c with ratio 1/2.
  - Complexity is O((V+E)·h), where h is the lattice height. With bit-sets over k clocks the join is O(k/64) words. This is linear in practice and parallelises across SCCs in topological order.
- **Constant propagation should run first**, as a separate sparse pass (SCCP-like: values plus executable edges). The clock lattice then runs on the pruned graph. Running them as one product lattice also works, but it is slower and harder to debug.
- **Clock relationship (sync/async) as union-find.** Each SDC `create_clock` is a root. `create_generated_clock -source X -divide_by/-multiply_by` unions the generated clock with its source and records a rational ratio p/q. `set_clock_groups -asynchronous`, `-logically_exclusive` and `-physically_exclusive` set pairwise relation flags. The relation matrix R[i][j] takes values from {sync(ratio), async, exclusive}. Two clocks are synchronous iff they share a union-find root and no async override exists. Rational ratios matter for MCP/enable synchronizer checks, because the hyper-period is lcm(Ti, Tj).
- **Reset domain inference** reuses the same engine with a different lattice: (reset source, polarity, sync/async usage, synchronizer depth). Accellera separately types `async_reset` versus sync reset (= `data`), so the inference must classify each reset net by whether it drives a flop's async pin or its D-cone.
- **Clock mux handling:** for each mux with a non-constant select, either (a) fork the analysis per mode (case analysis; exponential in the number of independent muxes, so use it only when SDC gives modes), or (b) take the union and mark crossings between the mux's own inputs as exclusive. Option (b) is the common default and is linear.

### Gaps
- I found no published paper giving a vendor's exact clock-propagation algorithm or a benchmark of its runtime. Commercial tools treat these as trade secrets.
- I did not fetch the full text of the multi-mode patent (US10935595).

---

## 2. Crossing extraction and synchronizer recognition (pattern matching, structural signatures)

### Takeaway
Industry recognises synchronizers by structural templates anchored at the destination flop: a 2FF/NFF chain, pulse/toggle, handshake, mux/enable (MCP) and gray-code async FIFO. Each template is then paired with a generated protocol assertion. Academic work (Grenoble, FDL 2015 "enabler-based synchronizer model") generalises the mux/MCP family as an *enabler* structure.

### Cited Findings
- The Kumar et al. CDC code generator has one checker class per synchronizer family: `ndff_sync_check` (N-flop), `pulse_sync_check`, `mux_sync_check`, `async_fifo_check`, `clock_gate_check` and `signal_config_check`. The synchronizer type and the CDC pairs are taken from the Jasper CDC structural analysis. — [arXiv 2406.06533](https://arxiv.org/pdf/2406.06533)
- In a data-mux synchronizer, "a control signal is synchronized in the receiver domain and data is transferred … when the multiplexer is enabled by a synchronized control signal". Its protocol is "the transmit data should not change when the multiplexer is enabled". FIFO and handshake synchronizers legitimately contain combinational logic on the crossing path. — [Hsiung, Hari, Khare, DVCon](https://dvcon-proceedings.org/wp-content/uploads/preventing-chip-killing-glitches-on-cdc-paths-with-automated-formal-analysis.pdf)
- FDL 2015 paper: "Enabler-based synchronizer model for clock domain crossing static verification" (IEEE, DOI 10.1109/FDL.2015.7306080). Only the title was retrievable. — [IEEE/unpaywall](https://unpaywall.org/10.1109%2FFDL.2015.7306080)
- HAL paper: "Conclusively Verifying Clock-Domain Crossings in Very Large Hardware Designs" proposes "a novel semi-automatic methodology to formally verify clock-domain synchronization protocols in industrial-scale hardware designs". Full text was blocked by bot protection. — [HAL hal-01375436](https://hal.archives-ouvertes.fr/hal-01375436)
- A netlist-CDC patent notes that "the most commonly used synchronizer is based on the well-known two-flip-flop circuit" and mentions handshake- and FIFO-based synchronizers. — [US9721057 (USPTO)](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/9721057) (search snippet)
- Cummings SNUG 2008 Boston covers two styles of gray-code counters, a multi-bit 1-deep/2-register FIFO synchronizer, "MCP formulation with ready-acknowledge", and async FIFOs. Only the table of contents was seen. — [Scribd mirror of Cummings SNUG 2008](https://www.scribd.com/doc/166684246/CummingsSNUG2008Boston-CDC)
- Gray encoding works only for control buses (counters/pointers), not arbitrary data buses. Data uses handshake, FIFO or mux-recirculation. — [Verma & Dabare (Scribd mirror)](https://www.scribd.com/doc/233017505/CDC)
- Accellera adds `-logic internal_sync` and `-sampling_edge {pos|neg}` so a black-boxed IP can declare that an input is synchronized internally, which removes the need to see the structure. — [Accellera CDC 0.5 draft, §8.2](https://www.eda.org/images/downloads/drafts-review/CDC_0.5_Public_Review_Draft_2025.04.14.pdf)

### Inferences
- **Do not use general subgraph isomorphism** (NP-complete; VF2 or Ullmann worst case exponential). Every synchronizer template is a rooted, bounded-radius pattern anchored at a destination flop, so anchored matching costs O(#crossings · d^r) for template radius r and fanin degree d. In practice this is linear.
- **Two-phase extraction:**
  1. Build a flop-to-flop graph by collapsing combinational cones. For each flop F_d, compute the clock domains of its D-cone sources. For a high-performance engine, compute cone sources once with a reverse DFS that memoizes per combinational net, using bitset-of-domains summaries.
  2. Classify each crossing (src domain ≠ dst domain and relation = async) by testing templates in priority order: FIFO > handshake > mux/enable > pulse/toggle > NFF > none.
- **Signatures (pseudocode):**
```
is_nff(Fd): chain = [Fd]; while fanout(last(chain)) == {single flop G}
             and clk(G)==clk(Fd) and no comb between: chain.push(G)
           return len(chain) >= N_min and D(Fd) driven by flop/port in other domain
             and no combo on D(Fd) (else "combo before sync" violation)
is_mux_enable(Fd): D-cone(Fd) contains MUX/AND whose select/enable s has
             is_nff(source_flop(s)) in dst domain, and data inputs from src domain
             (hold-loop: other mux input == Q(Fd))  -> MCP/enable sync
is_toggle_pulse(Fd): src side has T-flop (Q^D feedback), dst side NFF + XOR of
             last two stages  -> pulse sync
is_handshake: req path NFF src->dst, ack path NFF dst->src, data qualified by req_sync
is_async_fifo: two pointer buses, each gray-encoded (bin2gray = b ^ (b>>1)) and
             each bit crossing via NFF; data from a memory read under the dst pointer
```
- **Gray-code verification structurally:** check that the pointer register's next-state function is `g' = bin2gray(gray2bin(g)+1)`, or that the register is a binary counter followed by an XOR-shift stage registered before the crossing. Combinational gray conversion *after* the source register but before the synchronizer is a glitch violation. Functionally, prove with SVA `$onehot0(g ^ $past(g))` (see section 4).
- **Divergence (one source fanning to several synchronizers)** falls out of the same graph: group crossings by source flop and flag any group whose synchronizers are later recombined (section 3).

### Gaps
- I could not obtain the FDL 2015 enabler-model text, the HAL paper text, or the Cummings PDF itself. The exact published template definitions remain unconfirmed.
- I found no published benchmark comparing template-matching runtimes.

---

## 3. Reconvergence and divergence analysis

### Takeaway
The public material describes reconvergence as finding points where independently synchronized signals from the same source domain meet again. Tools bound the search depth: Aldec documents a "convergence analysis depth" and advises against values above 4. No peer-reviewed algorithm was found. Dominator- or bitset-label propagation is the natural efficient implementation.

### Cited Findings
- Problems documented for multi-clock designs include "functional errors due to convergence of synchronized signals" and "functional errors due to divergence through multiple synchronizers". — [arXiv 2406.06533](https://arxiv.org/pdf/2406.06533) citing [Ginosar, "Fourteen ways to fool your synchronizer", ASYNC 2003](https://doi.org/10.1109/ASYNC.2003.1199169)
- Aldec ALINT-PRO exposes a "convergence analysis depth" for reconvergence search. Its documentation advises not setting the depth above 4, and notes that convergent logic in the source domain can pass a glitch to the destination. — [Aldec article 2140](https://support.aldec.com/en/support/resources/documentation/articles/2140) (search snippet)
- Patent "Techniques for modeling and verification of convergence for hierarchical domain crossings" (US12197840) covers convergence across hierarchy boundaries. — [USPTO](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/12197840) (title only)
- Kumar et al. found a real bug of the type "Reset signal converged before reaching the destination unit" using structural analysis. — [arXiv 2406.06533, Table I](https://arxiv.org/pdf/2406.06533)

### Inferences
- **Bitset label propagation (recommended):** assign each synchronizer output s_i in destination domain D a bit. Propagate forward through combinational logic and up to k flop stages of D, OR-ing label sets. A node where |labels| ≥ 2 and the labels share a source domain (or a source register) is a reconvergence point. The cost is O(k·(V+E)·w/64) for w labels. Split by destination domain so w stays small.
- **Dominator variant (exact, unbounded):** on the destination-domain DAG, with SCCs condensed, a reconvergence point is a node with ≥ 2 synchronizer ancestors and no single synchronizer dominating it in the reverse graph. Lengauer-Tarjan dominators run in O(E·α(E,V)). The bounded-depth version is generally preferred because real designs re-synchronize state after a few cycles, and the unbounded search is noisy.
- **Waiver-aware filtering:** suppress a reconvergence report if the converging signals are gray-coded (one bit changes at a time) or qualified by a common enable. Checking this needs either a formal check (section 4) or the template info from section 2.
- **Divergence:** group crossings by source register. One source feeding ≥ 2 distinct synchronizers into the same destination domain is a divergence warning. This is a hash-group pass, O(#crossings).

### Gaps
- I found no published algorithm or complexity analysis for reconvergence in a peer-reviewed venue. The Aldec depth limit is the only quantitative datum.

---

## 4. Formal CDC (protocol assertions, engines, metastability modelling, glitch)

### Takeaway
The proven industrial pattern has three stages. First, structural analysis yields synchronizer types and CDC pairs. Second, SVA protocol checks are auto-generated per synchronizer type. Third, the same assertions are re-proven with *metastability injection* (MSI), which models setup and hold violations as a nondeterministic ±1-cycle shift of the sampled value. A passing-then-failing assertion isolates metastability as the cause. Formal glitch analysis at gate level uses structural pruning, then expression analysis, then a formal proof, and scales to 1M–100M-gate SoCs hierarchically.

### Cited Findings
- **Kumar et al. formal flow (Infineon/Cadence, DVCon EU 2023).** Jasper needs (i) a formal setup with *passing* assertions and (ii) the CDC pairs from structural analysis. "The MSI model generated by the tool automatically handles both the setup and hold timing violations for every CDC pair… any assertion failure after running MSI enabled formal proofs clearly indicates metastability effects to be the reason for failure." The MSI model files are then exported to Xcelium simulation at SoC level. — [arXiv 2406.06533](https://arxiv.org/pdf/2406.06533)
- Semantics of the metastability model: under a setup violation, simulation captures the new value but silicon may produce 0 or 1, so "the output transition … may get delayed by a cycle". Under a hold violation, "the output transition … may occur one cycle early". "Most standard MSI models only mimic setup violations, which are incomplete." — [arXiv 2406.06533](https://arxiv.org/pdf/2406.06533)
- CDC coverage model bins per CDC pair: setup violation→0, setup violation→1, hold violation→0, hold violation→1 at the destination flop. — [arXiv 2406.06533](https://arxiv.org/pdf/2406.06533)
- Bugs found: missing CDC and RDC synchronizers, combo logic on CDC and RDC paths, reset converged before destination, a signal declared static that wasn't, a signal not stable long enough, a pulse wider than 1 cycle (pulse sync), data loss from wrong clock frequencies, and an assertion not tolerating the extra metastability delay. Designs: common cells, an Ethernet controller and SPI. — [arXiv 2406.06533, Table I](https://arxiv.org/pdf/2406.06533)
- **IBM shadow-logic method (US9268889, Meil, granted 2016).** It adds a shadow network to the RTL for simulation or formal:
  - Asynchronous transition detectors (ATD) and asynchronous sample detectors (ASD).
  - "X-channel" logic propagating transition and glitch events through combinational logic.
  - Metastability *timers* counting receive-clock periods of possible metastability, with random injectors substituting values in that window. Multi-stage synchronizers are supported.
  - A nondeterministic path-delay block bounded below by hold time and above by a timing rule.
  - Binary/X three-value encoding, and assert/cover boxes keyed to attributes such as `async_glitchless` and `async_gated`.
  — [Google Patents US9268889](https://patents.google.com/patent/US9268889)
- Earlier patents on metastability injectors for formal: the design is transformed with injector circuitry, then bounded model checking searches for stimulus violating an assertion (US7454728, US7243322). Simulation-only injection without rewriting the design is in US8438516. Debug by injecting on CDC pairs in the COI of a failing assertion and disabling pairs to isolate the culprit is in US11892504. — [US7454728](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/7454728); [US7243322](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/7243322); [US8438516](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/8438516); [US11892504](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/11892504) (search snippets)
- Siemens Questa CDC "generates assertions and metastability models for formal analysis", and its CDC-FX app injects metastability into RTL simulation. — [Questa CDC fact sheet](https://resources.sw.siemens.com/en-US/fact-sheet-questa-clock-domain-crossing-fact-sheet) (snippet)
- **Formal glitch analysis (MediaTek/Mentor DVCon).** The flow has three stages:
  1. Static CDC prunes paths with no combinational logic at gate level.
  2. Expression analysis of the combinational tree finds where "the signal and its complementary term are expected to converge" (static-hazard candidates).
  3. Formal engines prove that the glitch-propagation condition is reachable and produce counterexamples.
  A static-0 hazard example: a mux synthesized to OR/AND with an inverted TX can glitch when SEL=0 and RX=1. The fix is a consensus term inserted by ECO. — [Hsiung, Hari, Khare](https://dvcon-proceedings.org/wp-content/uploads/preventing-chip-killing-glitches-on-cdc-paths-with-automated-formal-analysis.pdf)
- Glitch-analysis scalability data (7 SoCs, 1M–100M gates, hierarchical runs): 641–1155 clock domains, 1241–2846 glitch sources reported out of "over a million" gate-level CDC paths, and total runtime 53–103 h (maximum per partition 6–38 h). Two real bugs were found: a data-mux glitch fixed by ECO on 288 paths, and a no-sync glitch fixed by ECO on 166 paths. Netlist static checks that flag all combo logic are described as "very noisy". — [Hsiung, Hari, Khare, Table 1](https://dvcon-proceedings.org/wp-content/uploads/preventing-chip-killing-glitches-on-cdc-paths-with-automated-formal-analysis.pdf)
- The glitch-expression patent builds a "glitch expression" from an input and its inverted value to find combo logic that can glitch across domains. — [US10635767](https://patents.google.com/patent/US10635767) (snippet)
- The Siemens white paper "The three witches: preventing glitch nightmares on CDC paths" describes a formal, hierarchical, multi-stage gate-level glitch flow that pinpoints the convergence point. — [Siemens white paper](https://resources.sw.siemens.com/en-US/white-paper-the-three-witches-preventing-glitch-nightmares-on-cdc-paths) (snippet)
- Accellera §8 defines SVA requirements for black-box CDC integrity: a sampling-edge requirement, implementation headroom (`cdc_control_setup`, `cdc_control_hold`) and a verification clock. The sampling rule is: with a 2-flop synchronizer the signal "should conservatively be wider than two destination clock cycles"; the relaxed rule is stability for ≥ 1.5 destination periods plus setup and hold, generalised to "four clock edges of the destination clock" for an N-flop synchronizer. — [Accellera CDC 0.5 draft §8.2–8.3](https://www.eda.org/images/downloads/drafts-review/CDC_0.5_Public_Review_Draft_2025.04.14.pdf)
- Litterick (DVCon US 2006), "Pragmatic Simulation-Based Verification of Clock Domain Crossing Signals and Jitter using SystemVerilog Assertions", is the classic SVA-plus-jitter reference cited by Kumar et al. A later paper is Litterick, "Full Flow Clock Domain Crossing – From Source to Si", DVCon 2016. — references in [arXiv 2406.06533](https://arxiv.org/pdf/2406.06533) and the [DVCon proceedings PDF](https://dvcon-proceedings.org/wp-content/uploads/full-flow-clock-domain-crossing-from-source-to-si.pdf)

### Inferences
- **Protocol assertion library (SVA-equivalent; for a Rust tool, emit SVA or encode directly as BTOR2/AIGER safety properties):**
```
// NFF / level: source stable >= N+1 dst edges (Accellera "conservatively > 2 dst cycles")
src_changed |-> ##0 $stable(src)[*MIN_DST_EDGES] @(posedge dst_clk)   // sampled on dst clk
// gray-code bus (FIFO pointer): at most one bit toggles per src cycle
@(posedge src_clk) $onehot0(gptr ^ $past(gptr))
// data stability under enable/MCP: data held while enable asserted/propagating
@(posedge src_clk) (req_toggled ##1 !ack_sync[*0:$]) |-> $stable(data)
// pulse sync: input pulse must be 1 src cycle, and spaced > (N+1) dst cycles
@(posedge src_clk) $rose(p) |=> !p ;  $rose(p) |-> ##1 !p[*GAP]
// handshake: req held until ack; no new req before ack deasserts (4-phase)
@(posedge src_clk) req && !ack_s |=> req ;  !req && ack_s |=> !req
// static/quasi-static: !$stable(sig) |-> !sig_static_cond   (Kumar et al. Listing 1)
```
- **Metastability model as a netlist transform (cheap, engine-agnostic):** for each first-stage synchronizer flop q sampling async d, replace `q' = d` with
  `q' = sel ? d : $past_dst(d)` where `sel` is a free (nondeterministic) input. This models a setup violation as a one-cycle delay. Adding a hold-violation option (taking the *next* value one cycle early) requires sampling d via a source-clock-registered copy. Constrain `sel` to change only when d changed (i.e. `d != $past(d)`), so that stable inputs are not perturbed. This matches the delay/advance semantics in Kumar et al. and the "random injector" in the IBM patent.
- **Engine selection for implementation** (standard model-checking knowledge, not re-verified here):
  - BMC (SAT, unrolled to depth k) for bug-hunting with counterexamples. Cost grows with k × COI size.
  - k-induction for full proofs on shallow synchronizer protocols. It often needs strengthening invariants, for example pointer-range invariants for FIFOs.
  - IC3/PDR is the most robust unbounded engine for safety properties on medium COIs.
  - Practical choice: emit AIGER/BTOR2 and call existing engines (ABC `pdr`, rIC3 written in Rust, Yosys-SBY backends) rather than writing a new SAT-based engine.
- **Local cone abstraction:** prove each crossing on its COI cut at the synchronizer boundary. Abstract source-domain registers outside the cone as free inputs constrained only by the source-clock enable, and model the two clocks with a free "which-clock-ticks" input (global clock with per-domain enables). This keeps per-crossing problems small (hundreds to low thousands of latches) and embarrassingly parallel, so a thread pool over crossings maps well onto Rust.
- **Glitch analysis implementation:** at gate level, compute for each combinational cone feeding a destination flop the source-literal polarities reaching each reconvergent AND/OR. A literal reaching in both polarities is a static-hazard candidate (expression analysis). Then build a SAT query: "∃ input assignment where the cone output is steady (f(x)=f(x')) while a hazard-sensitive literal toggles (x ≠ x' in that literal only) and the side-inputs enable both paths". This reproduces the three-stage prune → expression → formal flow of Hsiung et al.

### Gaps
- I did not find a public Kwok/Litterick/Cummings DVCon paper whose full formal-CDC algorithm I could read in this session. Only reference lists were seen.
- No published comparison of BMC versus k-induction versus IC3 runtimes on CDC protocol properties was found.
- I could not fetch the "three witches" white paper or the Choudhury & Hari "Accelerating CDC Verification Closure on Gate-Level Designs" (DVCon 2017) text.

---

## 5. Metastability math (MTBF, multi-stage, simulation injection, jitter)

### Takeaway
The standard single-stage synchronizer formula is MTBF = e^(S/τ) / (T_W · f_c · f_d). A two-sided (send plus receive) synchronizer combines its sides reciprocally. Ginosar's group shows that classical multi-stage formulas mis-estimate MTBF (most underestimate it) and recommends simulating the whole synchronizer. Simulation-side "jitter" or MSI models randomise the ±1-cycle capture.

### Cited Findings
- Single flip-flop synchronizer: MTBF(FF single) = e^(S/τ) / (T_W · F_c · F_d), with S = resolution time allowed, τ = resolution time constant, T_W = aperture (window) width, F_c = clock frequency and F_d = data toggle rate. For a two-sided synchronizer, MTBF_total = 1 / (1/MTBF_send + 1/MTBF_rcvr). — [US9985774 (USPTO), as quoted in search results](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/9985774)
- Beer, Cox, Ginosar, Chaney, Zar, "Variability in Multistage Synchronizers" (IEEE TVLSI 2015) surveys multi-stage formulas. It reports that most underestimate MTBF, gives a lower-bound model with tighter margins, and notes that clock duty cycle and process variability are not handled by earlier formulas. — [Technion PDF](https://webee.technion.ac.il/~ran/papers/VariabilityInMultiStageSynchronizers-2014.pdf) (server refused connection during this session; the claim is from the search snippet)
- Related Ginosar-group work: "MTBF estimation in coherent clock domains" (Beer et al., ASYNC 2013), "Eleven ways to boost your synchronizer" (2014), and voltage and temperature variation effects (TVLSI 2015). — [MTBF coherent CDC, ASYNC 2013](https://webee.technion.ac.il/~ran/papers/MTBFCoherentCDC-beer-ASYNC-2013.pdf); [Eleven ways](https://webee.technion.ac.il/~ran/papers/ElevenWaysToBoostYourSynchronizer-2014.pdf); [VT variation](https://webee.technion.ac.il/~ran/papers/VT-var-effects-on-Sync-BeerGinosar2015.pdf)
- A Blendics/Technion tutorial notes that existing formulas treat inter-stage coupling conservatively and recommends simulating the full synchronizer. — [MSCAS 2012 session 2a](https://my.ece.utah.edu/~kstevens/mscas/mscas12-session2a.pdf) (snippet)
- Accellera ties the "missing synchronizer" failure mode explicitly to "propagation of metastability with a mean time before failure (MTBF) that is too low". — [Accellera CDC 0.5 draft §4.8](https://www.eda.org/images/downloads/drafts-review/CDC_0.5_Public_Review_Draft_2025.04.14.pdf)
- Simulation MSI: Kumar et al. export Jasper MSI models to Xcelium. Siemens CDC-FX injects metastability in RTL simulation. Patent US8438516 covers simulation-time injection without rewriting the design. — [arXiv 2406.06533](https://arxiv.org/pdf/2406.06533); [Questa CDC fact sheet](https://resources.sw.siemens.com/en-US/fact-sheet-questa-clock-domain-crossing-fact-sheet); [US8438516](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/8438516)

### Inferences
- For an N-flop synchronizer with destination period T_c, a first-order estimate is S ≈ (N−1)·T_c − t_setup − t_cq − t_logic per stage, giving MTBF ≈ e^(((N−1)T_c − t_overhead)/τ) / (T_W f_c f_d). Each extra stage multiplies MTBF by about e^(T_c/τ). Per the Beer et al. snippet, this is a model to report with a caveat, not a sign-off number.
- A tool can compute a per-crossing MTBF report if the user supplies τ and T_W per library cell plus f_d (toggle-rate) estimates. The system failure rate is Σ 1/MTBF_i over crossings, i.e. MTBF_sys = 1/Σ(1/MTBF_i), the same reciprocal-sum rule as the two-sided formula.
- A jitter or MSI simulation model is the same netlist transform as the formal model in section 4, with `sel` driven by a seeded PRNG instead of a free input.

### Gaps
- I could not read the Beer/Ginosar multi-stage formula directly (connection refused). The exact multi-stage equation is therefore not reproduced here.

---

## 6. RDC (reset domains, ordering, isolation, async reset metastability, reset convergence and glitch)

### Takeaway
An RDC path is a data path between flops in different async reset domains, even within one clock domain. Asserting the source reset asynchronously can make the destination flop sample an asynchronous event. The published fixes are reset ordering (the destination asserts first), isolation (a data or clock-gate enable generated in the receiving domain), staged or sequenced resets, and reset synchronizers. Real designs show huge raw RDC counts (up to 15,519 same-clock issues), so ordering- and isolation-aware filtering is the key noise reducer.

### Cited Findings
- Definition: "For RDC paths, an asynchronous reset at the source register may cause a destination register to sample an asynchronous event and become metastable", which can prevent reset to a known state and even cause excess power draw during reset. — [Viswanathan et al., DVCon 2018](https://dvcon-proceedings.org/wp-content/uploads/a-specification-driven-methodology-for-the-design-and-verification-of-reset-domain-crossing-logic.pdf)
- **Ordering rule:** `resetcheck order assert -from srst -to hrst` means srst asserts before hrst. Therefore "any RDC crossing from source reset domain 'hrst' to receiving reset domain 'srst' will not have any metastability issue … because the receiving reset domain is asserted before source reset domain. Such crossings are considered ordered RDC crossings and not reported." — [Viswanathan et al.](https://dvcon-proceedings.org/wp-content/uploads/a-specification-driven-methodology-for-the-design-and-verification-of-reset-domain-crossing-logic.pdf)
- **Isolation:** "an enable signal … generated in receiving register's clock and reset domain which isolates the receiving register from the transmitting register when the reset is asserted". Isolation may be through the data path or the clock path (clock gating). Command: `resetcheck isolation clockgate enable -rx_clock clk1 -rx_reset hrst`. — [Viswanathan et al.](https://dvcon-proceedings.org/wp-content/uploads/a-specification-driven-methodology-for-the-design-and-verification-of-reset-domain-crossing-logic.pdf)
- **Staged resets** enforce implicit de-assertion ordering between adjacent domains. **Reset sequencing by register delay** inside one domain can corrupt data: if RST is asserted for only 2 cycles but the structure assumes ≥ 3, DFF2 is corrupted by DFF1. — [Viswanathan et al.](https://dvcon-proceedings.org/wp-content/uploads/a-specification-driven-methodology-for-the-design-and-verification-of-reset-domain-crossing-logic.pdf)
- **Scale data** (Design 1 / Design 2): async RDC issues in the same clock domain 185 / 15,519; in multiple clock domains 318 / 584; RDCs with synchronizers 0 / 258; RDCs isolated through clock gating 503 / 7,293. RDC paths often overlap CDC paths, so CDC synchronizers may cover both. — [Viswanathan et al., Table I](https://dvcon-proceedings.org/wp-content/uploads/a-specification-driven-methodology-for-the-design-and-verification-of-reset-domain-crossing-logic.pdf)
- Earlier RDC references: Kwok, Viswanathan, Yeung, "Addressing the Challenges of Reset Verification in SoC Designs", DVCon US 2015; Mirsky, "Comprehensive and Automated Static Tool Based Strategies for the Detection and Resolution of Reset Domain Crossings", DVCon US 2016; Yeung & Marschner, "Multi-Domain Verification: When Clock, Power and Reset Domains Collide", DVCon US 2015; Yeung & Liu, "Reset and Initialization, the Good, the Bad and the Ugly", DVCon US 2016. — [Viswanathan et al. references](https://dvcon-proceedings.org/wp-content/uploads/a-specification-driven-methodology-for-the-design-and-verification-of-reset-domain-crossing-logic.pdf); [Siemens blog 2016](https://blogs.sw.siemens.com/verificationhorizons/2016/07/21/how-to-avoid-metastability-on-reset-signal-networks-aka-reset-check-is-the-new-cdc)
- Other DVCon RDC papers found (not read): NXP "Reset Sweep Verification for Elimination of RDC Blind Spots"; "Achieving Faster Reset Verification Closure with Intelligent Reset Domain Crossings Detection" (noise elimination); Big Fish "Build Reliable and Efficient Reset Networks…" (Questa RDC). Siemens white papers cover RDC to non-resettable flops and hierarchical-data-model RDC. — [DVCon 1084.pdf](https://dvcon-proceedings.org/wp-content/uploads/1084.pdf); [Intelligent RDC detection](https://dvcon-proceedings.org/wp-content/uploads/achieving-faster-reset-verification-closure-with-intelligent-reset-domain-crossings-detection.pdf); [Big Fish](https://dvcon-proceedings.org/wp-content/uploads/build-reliable-and-efficient-reset-networks-with-a-comprehensive-reset-domain-crossing-verification-solution.pdf); [Siemens non-resettable WP](https://resources.sw.siemens.com/en-US/white-paper-smart-handling-of-reset-domain-crossings-to-non-resettable-flip-flops/); [Siemens hierarchical RDC WP](https://resources.sw.siemens.com/et-EE/white-paper-scalable-reset-domain-crossing-verification-using-hierarchical-data-models)
- Accellera clause 5 covers RDC for abstracted IP: 4 scenarios with reset control outside the IP and 5 with control inside. It adds the port types `rdc_control` and `virtual_reset`, plus failure modes "missing reset synchronizer" and "combo logic driving clock/reset". — [Accellera CDC 0.5 draft](https://www.eda.org/images/downloads/drafts-review/CDC_0.5_Public_Review_Draft_2025.04.14.pdf)

### Inferences
- **RDC extraction algorithm:**
  1. Infer the reset domain for every flop (the async reset root plus polarity, from section 1).
  2. For each flop-to-flop edge (S→D) with RD(S) ≠ RD(D), where S has an async reset that D does not share: report a violation unless one of these holds:
     - (a) the order relation says RD(D) asserts before RD(S). Use a precomputed reachability (transitive closure) over the user-given order DAG, an O(1) bitset lookup.
     - (b) D's data path or clock path is gated by an enable whose domain is (clk(D), RD(D)), i.e. an isolation template match.
     - (c) a CDC-style synchronizer exists in RD(D).
     - (d) the source is quasi-static during reset.
  This is linear in edges after the domain labels are computed.
- **Non-resettable destination flops** are a common special case: D has no reset, so any source reset assertion is an RDC. Siemens has a dedicated white paper on this case.
- **Reset convergence** reuses the section 3 bitset propagation over reset-synchronizer outputs. Reset glitch reuses the section 4 hazard/expression analysis on reset cones (combo logic driving the reset is an Accellera failure mode).
- **Reset de-assertion checks** (recovery/removal) are handled by the reset-synchronizer template: async assert, sync de-assert NFF.

### Gaps
- I did not read the NXP reset-sweep, "intelligent RDC detection" or Big Fish papers. Their specific algorithms are unknown.

---

## 7. Hierarchical CDC/RDC, noise reduction and ML root-cause clustering

### Takeaway
Hierarchical flows analyse blocks in parallel and emit hierarchical data models (HDMs) or abstract models that are consumed at the top. Until 2026 these were vendor-proprietary. Accellera 1.0 standardises the interface collateral. Noise reduction is done through clustering by common root cause (for example, Synopsys claims 100,000 violations collapse to 50 clusters) and through formal pruning.

### Cited Findings
- Hierarchical flow: split the SoC, run CDC/RDC per sub-block, create an HDM per sub-block, and use the HDMs at top level for signoff. This enables parallel runs and "noiseless analysis". Today an HDM must come from the same EDA tool, which is a problem for third-party IP shipped without RTL. — [Siemens Verification Horizons blog, 2025-10-06](https://blogs.sw.siemens.com/verificationhorizons/2025/10/06/interchange-format-standard-in-hierarchical-cdc-and-rdc-analysis/)
- Glitch analysis at SoC scale used a hierarchical approach: propagate constraints top→block, do CDC and glitch analysis per block, then top-level glitch analysis, and reuse RTL directives transformed to gate level. Measured runtimes are in section 4. — [Hsiung, Hari, Khare](https://dvcon-proceedings.org/wp-content/uploads/preventing-chip-killing-glitches-on-cdc-paths-with-automated-formal-analysis.pdf)
- Patents: hierarchical bottom-up CDC verification (US8607173) and convergence across hierarchical domain crossings (US12197840). — [US8607173](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/8607173); [US12197840](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/12197840) (titles only)
- Synopsys VC SpyGlass ML-RCA groups violations sharing a root cause. Synopsys gives an example of 100,000 violations reduced to 50 clusters, with root causes inferred "without needing training data", and markets it as "10X faster CDC debug". These are vendor marketing claims. — [Synopsys blog](https://www.synopsys.com/blogs/chip-design/linting-tools-machine-learning.html); [Synopsys WP](https://www.synopsys.com/verification/resources/whitepapers/10x-cdc-debug-ml.html)
- Patent US10586001, "Automated root-cause analysis, visualization, and debugging of static verification results", names k-means, mean-shift and BIRCH clustering for CDC and other static violations. — [USPTO US10586001](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/10586001) (snippet)
- Kumar et al. note that incorrect black-boxing can hide CDC bugs, and generate SVA to validate constraints. This is the formal check on abstraction soundness. — [arXiv 2406.06533](https://arxiv.org/pdf/2406.06533)

### Inferences
- **Abstract model contents** (aligned to Accellera attributes): per port, the type, associated from/to clocks and resets, `logic` (combo / glitch_free_combo / internal_sync), static or constant flags, sampling edge, setup/hold headroom, and `associated_outputs` (the port-to-port combinational feedthrough with domains). Top-level analysis then treats each block as a small "port graph". This gives near-linear scaling in top-level glue size plus the number of block ports, instead of total flop count.
- **Root-cause clustering without ML:** most clustering signal is deterministic. Group violations by:
  - (source register's driving signal or bus base name, dst domain, rule)
  - the dominating missing-synchronizer point (a single unsynchronized net fanning out to N flops is one root cause)
  - the shared constraint gap (the same unconstrained clock or reset)
  Use union-find keyed on these. Feature-vector clustering (k-means or BIRCH per US10586001) can then be layered on for residuals.
- **Formal pruning** (prove "stable during transfer" or "gray-code" properties) removes false positives that structural rules cannot. The glitch paper's reduction from millions of paths to about 1–3k candidates is the quantitative evidence for prune-then-prove.

### Gaps
- I found no peer-reviewed (DAC/ICCAD/DATE) paper on ML clustering of CDC violations with measured precision and recall. Only vendor claims and patents.
- No public HDM format details before Accellera, and no numeric hierarchical-vs-flat runtime comparison, apart from the glitch study.

---

## 8. Standardization (Accellera CDC Working Group, 2024–2026)

### Takeaway
Accellera released the CDC LRM 0.5 for public review (15 April – 15 May 2025). The Board approved the "Standard for IP Abstraction for Clock and Reset Domain Crossing Integration 1.0" on 2 March 2026, with a DVCon US 2026 tutorial on 5 March 2026. It defines CDC attributes, a Tcl format, an IP-XACT format and SVA requirements for black-box integrity. It is the natural input/output format for a new tool.

### Cited Findings
- 1.0 press release (2 March 2026): a "vendor-neutral approach to capture CDC/RDC intent" for IP providers and integrators. It complements HDLs and IP-XACT, is downloadable immediately, and was accompanied by a DVCon US 2026 tutorial on 5 March 2026. No 1.1 or IEEE plan is stated. — [Accellera press release](https://www.accellera.org/news/press-releases/427-accellera-approves-clock-and-reset-domain-crossing-standard-1-0-for)
- 0.5 draft public review ran 15 April – 15 May 2025. — [Accellera May 2025 newsletter](https://accellera.org/news/newsletters/2025-may)
- SemiWiki states that 1.0 was released in March 2025, which **conflicts** with the March 2026 Accellera press release. The press release is authoritative. — [SemiWiki DVCon 2026](https://semiwiki.com/semiconductor-services/367882-accellera-updates-at-dvcon-2026/)
- 0.5 draft structure:
  - §4 CDC attributes: module, parameter and port attributes; async_reset; modelling of abstracted blocks; clock definitions and relationships; failure modes.
  - §5 RDC support: 4 plus 5 scenarios.
  - §6 Tcl commands: `cdc_set_module`, `cdc_set_port`, `cdc_set_clock_group`, `cdc_set_param`.
  - §7 IP-XACT format with vendor extensions.
  - §8 SVA requirements: sampling edge, implementation headroom, verification clock.
  - Annex B: CDC and RDC testcases.
  — [Accellera CDC 0.5 draft](https://www.eda.org/images/downloads/drafts-review/CDC_0.5_Public_Review_Draft_2025.04.14.pdf)
- Earlier concept-status presentation: "CDC RDC Standardization Concepts Status" (DVCon). — [DVCon PDF](https://dvcon-proceedings.org/wp-content/uploads/CDC-RDC-Standardization-Concepts-Status.pdf) (not read)

### Inferences
- A Rust tool should parse and emit the Accellera Tcl subset (`cdc_set_*`) as its abstract-model format. It should use Annex B testcases as a conformance suite, and generate §8 SVA for black-box integration checks.

### Gaps
- I did not verify whether the 1.0 text changed attribute names relative to 0.5. The 1.0 PDF was not fetched.

---

## Cross-cutting: which methods matter most for a high-performance implementation (synthesis)

### Takeaway
The highest-leverage design is a **linear-time structural core**: flattened netlist graph, constant propagation, lattice clock/reset propagation, anchored template matching and bitset reconvergence. Parallelise it per destination domain or partition. Feed only residual crossings to a **per-crossing formal back-end** (AIGER/BTOR2 to an external IC3/BMC engine) with an MSI netlist transform. Use Accellera-format abstract models for hierarchy.

### Cited Findings
- Evidence that prune-then-prove scales: a gate-level glitch flow on 1M–100M-gate SoCs with 641–1155 clock domains finished in 53–103 h total, and reported results reduced from over a million CDC paths to about 1.2k–2.8k sources. — [Hsiung, Hari, Khare](https://dvcon-proceedings.org/wp-content/uploads/preventing-chip-killing-glitches-on-cdc-paths-with-automated-formal-analysis.pdf)
- Evidence that structural RDC alone is noisy: 15,519 raw same-clock RDC issues on one SoC, with isolation-aware detection classifying 7,293 crossings as safe. — [Viswanathan et al.](https://dvcon-proceedings.org/wp-content/uploads/a-specification-driven-methodology-for-the-design-and-verification-of-reset-domain-crossing-logic.pdf)

### Inferences
| Phase | Recommended algorithm | Complexity | Notes |
|---|---|---|---|
| Constant / case analysis | Sparse conditional constant propagation on {⊥,0,1,⊤} | O(V+E) | Run before clock propagation |
| Clock/reset domain inference | Kildall worklist over bitset lattice, SCC-ordered | O((V+E)·h·k/64) | Parallel by SCC level |
| Clock relationships | Union-find with SDC overrides; rational ratio per generated clock | ~O(n α(n)) | Relation matrix for async/sync/exclusive |
| Crossing extraction | Memoized reverse cone summaries (bitset of source domains) | O(V+E) | Avoid per-flop DFS |
| Synchronizer recognition | Anchored bounded-radius templates (not general subgraph isomorphism) | O(#xings·d^r) | Priority FIFO > HS > MCP > pulse > NFF |
| Reconvergence | Bounded-depth bitset labels (k ≈ 4, per Aldec) | O(k·(V+E)·w/64) | Dominators optional |
| RDC | Domain-label edge scan + order-DAG transitive closure + isolation templates | O(E) | |
| Formal protocol / MSI | Per-crossing COI, free-input MSI transform, BMC then IC3/k-ind | Per-problem PSPACE in theory; small in practice | Thread pool; external engines |
| Glitch | Polarity/expression analysis then SAT hazard query | Linear prune + small SAT calls | Gate-level only |
| Hierarchy | Accellera Tcl abstract models per block | Top-level ~ glue + ports | |
| Noise | Union-find root-cause keys, then optional k-means/BIRCH | ~linear | |

### Gaps
- There are no public head-to-head performance benchmarks of commercial CDC engines (Questa CDC, VC SpyGlass CDC, Meridian CDC, Jasper CDC). Runtime numbers above come only from the MediaTek glitch study.
- I found no DAC/ICCAD/DATE academic paper in this session presenting a complete, benchmarked CDC structural-analysis algorithm. Industry DVCon papers and patents dominate the literature.
