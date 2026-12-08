# Incremental Graph-Based Static Analysis for a CDC/RDC Checker After RTL Edits

Scope: algorithms and storage to recompute only what changed in five stages: (a) a monotone lattice fixpoint for clock, reset and constant domains, (b) backward fan-in cone crossing extraction, (c) synchronizer pattern matching, (d) bitset reconvergence labels, and (e) SAT/model-checking proofs on local cones with cached certificates. Research cut-off is December 2026. Sources are primary papers where I could reach them. Abstract-only items are marked.

## Q1. Incremental dataflow / abstract interpretation (DRed, counting, differential dataflow, IncA/Laddder, Soufflé, Flix, deletions in monotone lattices)

### Takeaway
There are three families for handling deletions:
- **Counting (support counts):** optimal for non-recursive rules.
- **DRed (over-delete, then re-derive) and its variants B/F and FBF:** handle recursion, but DRed can over-delete heavily.
- **Differential dataflow (timestamped difference timelines):** no DRed-style over-deletion, at a higher memory cost.

For custom lattices (needed for clock/reset/constant domains), the best published result is Laddder (PLDI 2021). It is built on differential dataflow and gives millisecond whole-program updates. Update time grows roughly with impact^1.5, and memory was several GB on Java programs.

### Cited Findings
- **Gupta, Mumick and Subrahmanian, "Maintaining Views Incrementally" (SIGMOD 1993, pp. 157–166):** this paper introduced two algorithms. [researchr](https://researchr.org/publication/GuptaMS93); [arXiv 1711.03987 summary](https://arxiv.org/pdf/1711.03987)
  - *Counting* stores the number of alternative derivations of each derived tuple. It is optimal in the sense that it computes exactly the tuples inserted or deleted.
  - *DRed* handles recursive views by deleting a superset of the affected tuples and then re-deriving some of them.
- **Counting's limitation:** its main drawback is that it cannot handle recursive rules. Hu, Motik and Horrocks proposed hybrids, DRed^c and B/F^c, that combine counting with DRed and B/F. These stay optimal on non-recursive rules and also handle recursion. [Hu, Motik, Horrocks, "Optimised Maintenance of Datalog Materialisations" (AAAI 2018, arXiv 1711.03987)](https://arxiv.org/pdf/1711.03987)
- **Backward/Forward (B/F) algorithm** (Motik, Nenov, Piro, Horrocks, AAAI 2015): it looks for alternative derivations immediately, by backward chaining, instead of over-deleting first. The authors report it was several orders of magnitude more efficient than the alternatives they tested. Later work says it beats DRed in many cases but not always. The 2019 "Maintenance revisited" paper adds a recursive counting algorithm, an optimised DRed and a Forward/Backward/Forward (FBF) algorithm. [AAAI 2015](https://ojs.aaai.org/index.php/AAAI/article/view/9409); [Motik et al. 2019](https://www.cs.ox.ac.uk/boris.motik/pubs/mnph19maintenance-revisited.pdf)
- **Differential dataflow** (McSherry, Murray, Isaacs, Isard, CIDR 2013): it extends incremental computation to nested iteration by putting a partial order on time, with pairs (input version, loop iteration). Inside a fixpoint loop, the work is roughly proportional to the number of records that changed in the previous iteration. Implemented in Naiad. [MSR page](https://www.microsoft.com/en-us/research/publication/differential-dataflow/); [summary](https://blog.acolyer.org/?p=979)
- **Shared arrangements** (McSherry et al. 2018): indexed views of maintained state that concurrent queries can reuse. Implemented in the reference Rust differential-dataflow library. [arXiv 1812.02639](https://arxiv.org/pdf/1812.02639.pdf)
- **IncA / DRedL** (Szabó, Bergmann, Erdweg, Voelter, OOPSLA 2018): DRedL extends DRed to recursive aggregation over custom lattices, not only the powerset lattice. It was evaluated on strong-update points-to and string analyses for Java. [TU Delft record](https://repository.tudelft.nl/record/uuid:03263723-4cdd-446f-8792-03ed6404cc85); [PDF](https://voelter.de/data/pub/inca-oopsla2018.pdf). The IncA repository is now archived. [GitHub](https://github.com/szabta89/IncA)
- **Laddder** (Szabó, Erdweg, Bergmann, "Incremental Whole-Program Analysis in Datalog with Lattices", PLDI 2021). All of the following come from the paper PDF. [PDF](https://www.pl.informatik.uni-mainz.de/files/2021/04/inca-whole-program.pdf)
  - **Problems it fixes:** the authors found two problems in IncA's earlier solver: unnecessary recomputation after deletions, and overly strict per-rule monotonicity. Laddder is based on differential dataflow.
  - **New semantics:** a new inflationary aggregation semantics for recursive lattice aggregation. It only requires "eventual ⊑-monotonicity", which the authors describe as the first relaxation of the standard per-rule monotonicity requirement. A k-update points-to analysis can run only under Laddder, not under DRedL.
  - **Support counts:** a count is kept per tuple per timestamp. Cumulative and differential "timelines" tell whether a tuple still has alternative derivations after a deletion.
  - **Results:** points-to, constant propagation and interval analyses were updated in milliseconds for most changes. Log-log fits showed update time roughly proportional to impact^1.5. Rare high-impact changes took more than 10 s.
  - **Memory:** 3.7–8.7 GB for points-to, 0.6–2.3 GB for constant propagation and 0.8–2.9 GB for interval analysis, on the JVM.
  - **Initialization overhead:** 15–86% over DRedL. For example, powerset points-to took 62.8 s versus 35.2 s, and constant propagation 2.6 s versus 1.4 s. Updates were faster and more consistent than DRedL.
  - **DRed versus differential dataflow:** DRed suffers from over-deletion, where many tuples are deleted only to be re-derived. This is especially bad when heavily used library functions are affected. Differential dataflow avoids this but may redo work when a change creates a new derivation at an earlier iteration, which shifts timestamps. Motik et al. conclude that neither is universally superior. Differential dataflow needs more memory, because it keeps a timeline per tuple rather than one support count.
  - **Related systems** (Laddder's related work): DDlog uses the differential-dataflow reference implementation and handles Doop analyses efficiently. 3DF also compiles Datalog to differential dataflow. Flix is a non-incremental Datalog-plus-lattices language whose compiler verifies lattice properties, such as monotone lub.
- **Soufflé:** the stock engine was not incremental. Zhao, Subotić and Scholz proposed a counting-based method for incremental evaluation of recursive Datalog in a Soufflé prototype (2019). Later work added incremental provenance to an incremental Soufflé, evaluated on DaCapo (TPLP 2025, "Provenance Guided Rollback Suggestions"). The thesis is "Provenance, Incremental Evaluation, and Debugging in Datalog" (Sydney, 2022). [Sapling 2019 abstract](https://comp.anu.edu.au/sapling/2019/abstracts/zhao-abstract.pdf); [Cambridge](https://www.cambridge.org/core/services/aop-cambridge-core/content/view/B95F33BD5A3D55E58F8B4A68F4437595/S147106842500002Xa.pdf/provenance-guided-rollback-suggestions.pdf); [thesis](https://davidwzhao.github.io/pdf/thesis.pdf)
- **Query-level memoization (Salsa / rust-analyzer):**
  - *Red-green validation with early cutoff ("backdating"):* if a recomputed value equals the old one, its "changed-at" revision is kept, so dependants are not invalidated.
  - *Durability levels:* a derived query takes the minimum durability of its inputs. Changing a low-durability input skips validation of queries that depend only on high-durability inputs, such as the standard library.
  - [rust-analyzer blog](https://rust-analyzer.github.io/blog/2023/07/24/durable-incrementality.html); [Salsa algorithm](https://git.joshthomas.dev/mirrors/salsa/raw/branch/gh-pages/reference/algorithm.html); [docs.rs salsa](https://docs.rs/salsa/=0.28.6/)

### Inferences
- **Stage (a), clock/reset/constant domain lattice.** The domain lattices are finite and shallow (for example ⊥ < {clkA, clkB, …} < ⊤-multi), and nodes number in the millions. A hand-written incremental Kildall is likely cheaper than a general Datalog engine, given Laddder's GB-scale memory. The algorithm:
  1. Collect the nodes touched by the diff.
  2. Compute their forward cone.
  3. Reset those nodes to ⊥. This is DRed's over-delete, limited to the cone.
  4. Re-seed the worklist from the unchanged boundary predecessors' current values.
  5. Re-run the worklist in topological or SCC order, with early cutoff when a node's new value equals its old value.

  Deletions are safe because the reset region is re-derived from boundary facts. Over-deletion is limited to the forward cone, which DRed would also touch.
- **Faster deletions with "join contributions".** For joins over a small domain set, keep per node a count of how many fan-in edges contribute each domain id. A deletion then just decrements the count. This is the Counting algorithm applied to set-valued lattices, and it avoids recomputation on acyclic regions. Feedback loops (flop-to-flop cycles) are handled by stratifying by SCC: use counting outside SCCs and DRed-style reset inside them.
- **Salsa-style early cutoff fits stages (b) to (e).** Key each crossing, synchronizer match and proof on a hash of its cone's content. If the recomputed cone hash is unchanged, backdate the result and skip downstream work.
- **Durability fits libraries.** Library cells and vendor IP rarely change, so mark them high-durability.

### Gaps
- I found no published incremental CDC/RDC domain-inference algorithm. Commercial tools such as SpyGlass, Questa CDC, VC CDC and Meridian are proprietary and do not document their incremental behaviour.
- I did not verify current DDlog maintenance status. My understanding, not verified this session, is that VMware stopped active development around 2021–2022.
- I found no source with benchmarks of Flix incremental modes.

## Q2. Incremental graph algorithms (SCC and topological order, reachability, dominators)

### Takeaway
- **Topological order:** Pearce–Kelly is the practical choice for sparse graphs. Haeupler et al. (O(m^{3/2}) for m insertions) and Bender–Fineman–Gilbert–Tarjan (O(min{m^{1/2}, n^{2/3})·m)) give the best insertion-only bounds, with SCC maintenance.
- **Dominators:** practical incremental and fully dynamic algorithms exist (Georgiadis et al.).
- **Deletions:** these are generally handled by cheap invalidation and recomputation, not by worst-case-optimal algorithms.

### Cited Findings
- **Pearce and Kelly, "A Dynamic Topological Sort Algorithm for Directed Acyclic Graphs" (ACM JEA vol. 11, 2007; WEA 2004 version):** a fully dynamic, online algorithm. It repairs only the affected region between the endpoints of an inserted edge. In experiments it was best on sparse graphs, while an alternative with weaker theory was slightly faster on dense graphs. C++ code is on GitHub. [publication page](https://whileydave.com/publications/pk07_jea/); [code](https://github.com/DavePearce/DynamicTopologicalSort)
- **Haeupler, Kavitha, Mathew, Sen and Tarjan (ACM TALG 2012):** incremental cycle detection, topological ordering and strong-component maintenance. Their sparse algorithm is O(m^{3/2}) over m arc insertions and their dense algorithm is O(n^{5/2}). [arXiv 1105.2397](https://arxiv.org/pdf/1105.2397); [MSR](https://www.microsoft.com/en-us/research/publication/incremental-cycle-detection-topological-ordering-and-strong-component-maintenance/)
- **Bender, Fineman, Gilbert and Tarjan (SICOMP 2015):** O(min{m^{1/2}, n^{2/3}}·m) for sparse graphs and O(n² log n) for dense graphs. They maintain a weak or pseudo topological numbering, and the authors call the algorithm considerably simpler than the earlier O(m^{3/2}) one. [arXiv 1112.0784](https://arxiv.org/abs/1112.0784); [SICOMP PDF](https://www3.cs.stonybrook.edu/~bender/newpub/2015-BenderFiGi-SICOMP-topsort.pdf)
- **Georgiadis, Italiano, Laura and Parotsidis, "An Experimental Study of Dynamic Dominators" (ESA 2012, extended arXiv 1604.02711):** the incremental algorithm handles k insertions in O(m·min{k,n} + kn) with O(1) dominance queries. A fully dynamic version combines it with a decremental algorithm. It was evaluated on real graphs. [arXiv](https://arxiv.org/pdf/1604.02711)
- **Decremental dominators:** O(mn log n) total time for edge deletions in flow graphs. [arXiv 1704.08235](https://arxiv.org/abs/1704.08235?context=cs)

### Inferences
- **Where ordering is needed.** Circuit graphs cut at flops are mostly DAGs. Topological order is needed for stage (a) worklist ordering and for stage (d) bitset label propagation. Practical recipe:
  - Keep the combinational graph and its order with Pearce–Kelly. Inserting an edge reorders only the window between the edge's endpoints.
  - On an edge whose insertion closes a cycle (a combinational loop or a latch), fall back to SCC condensation of that window.
  - Deletions never break a topological order, so they cost O(1) for ordering. Only SCC splits need a local Tarjan rerun on the affected SCC.
- **Reconvergence (stage d).** Dominator or post-dominator trees can tell whether diverging paths reconverge before a sync point. Incremental dominators make re-checks cheap after insertions. For deletions, recompute dominators on the affected cone only. Cones in CDC are typically small, bounded by flops.
- **Transitive closure is not worth maintaining.** Full incremental closure would be quadratic in memory for millions of nodes. Answer reachability on demand with bounded backward BFS over cones (stage b), memoised per cone hash.

### Gaps
- I did not fetch dedicated incremental-reachability literature (for example Roditty–Zwick or Italiano decremental transitive closure). Its asymptotics are not cited here.
- I found no published measurements of Pearce–Kelly on netlist-scale graphs (more than 10M nodes).

## Q3. Graph storage for updates (CSR with deltas, tombstones, compaction, segments, stable ids)

### Takeaway
Static CSR remains far faster and smaller for queries. A 2025 benchmark found CSR 2.4–11.0x faster and 3.3–10.8x smaller than dynamic graph stores. Packed CSR (a packed memory array) keeps CSR order with fast inserts at about 2x traversal cost. This supports a design of immutable per-module CSR segments plus a small edit overlay, with periodic re-compaction.

### Cited Findings
- **Su et al., "Revisiting the Design of In-Memory Dynamic Graph Storage" (arXiv 2502.10959, 2025):** [arXiv](https://arxiv.org/html/2502.10959v1)
  - Static CSR consistently outperformed dynamic graph stores, with 2.4–11.0x higher query performance and 3.3–10.8x less memory.
  - Aspen used 3.3–10.8x more memory than CSR.
  - LLAMA and Aspen focus on batched updates with a single writer, creating copy-on-write snapshots per update.
- **PCSR (Wheatman and Xu):** replaces CSR's edge array with a packed memory array. Inserts are orders of magnitude faster than CSR, and traversals are only about 2x slower. [PCSR paper](https://people.csail.mit.edu/hjxu/papers/pcsr.pdf)
- **PPCSR (parallel PCSR):** about 1.6x faster than Aspen on graph kernels. [ALENEX paper](https://people.csail.mit.edu/hjxu/papers/ppcsr-alenex.pdf)
- **Terrace:** degree-adaptive hierarchical storage, 1.7–2.6x faster than Aspen on queries. [Terrace paper](https://people.csail.mit.edu/hjxu/papers/terrace.pdf)

### Inferences
These are design recommendations, not cited results.
- **Segmented CSR per module definition (not per instance).**
  - Each module body is an immutable CSR block with local u32 ids.
  - Instances are stitched at ports through a small port-binding table.
  - An RTL edit to one module rebuilds only that module's CSR. Elaborated instances share the block, which needs a global id of the form (instance_base + local_id).
  - Uniquified or parameterised modules get their own blocks.
- **Delta overlay for edits within a session:**
  - Inserted edges go in a small sorted adjacency hash map per node.
  - Deleted edges are recorded as tombstone bits in a bitset parallel to the CSR edge array.
  - Readers iterate CSR minus tombstones, plus the overlay.
  - Compact, meaning rebuild that segment's CSR, when the overlay exceeds a few percent of the segment's edges. The 2–11x CSR query advantage above favours frequent compaction for read-heavy analysis.
  - Store forward and reverse CSR both, because stage (b) needs the reverse direction.
- **Stable ids across recompiles:**
  - Key each node by its hierarchical name path plus a bit or port index.
  - Keep a persistent name→id map. New names take fresh ids or reuse slots from a free list.
  - Use generational indices (a slot index plus a generation counter) so stale cached results that reference a deleted node are detected, not silently aliased.
  - Analysis results are keyed by stable id and by the content hash of the cone.
- **Structural fingerprints (Merkle-style).** Give each node a hash of its cell type, parameters and fan-in fingerprints, computed per SCC-condensed DAG. These hashes support the diff in Q5 and the cache keys in stage (e).

### Gaps
- I found no published EDA-specific study of CSR delta overlays or name-stable id schemes. Production tools (Yosys RTLIL, OpenROAD OpenDB, slang) use pointer or object graphs, and I did not verify their id-stability mechanisms in this session.

## Q4. Change impact in EDA (incremental STA, ECO, equivalence checking, incremental SAT, proof reuse)

### Takeaway
- **Incremental STA** uses levelisation plus a dirty frontier with lazy, query-driven propagation. OpenTimer v2 adds task-parallel incremental updates, up to 5.33x faster than v1.
- **Formal reuse** has two patterns. One is incremental SAT via assumptions and retained learnt clauses (MiniSat / Eén–Sörensson). The other is IC3 invariant or frame reuse across design versions: IBM's FMCAD 2011 work, reporting up to two orders of magnitude, and FuseIC3.
- **Changed constraints** must be checked before any reused result is trusted.

### Cited Findings
- **OpenTimer (Huang and Wong, ICCAD 2015):** supports incremental processing, CPPR, and block- and path-based timing. It reported an order-of-magnitude speedup on TAU 2015. [v2 TCAD PDF](https://tsung-wei-huang.github.io/papers/tcad21-ot2.pdf); [HKBU](https://scholars.hkbu.edu.hk/en/publications/opentimer-a-high-performance-timing-analysis-tool/)
- **OpenTimer v2 (TCAD 40(4):776–789, 2021):** task-based parallel incremental timing, up to 5.33x faster than v1 for incremental timing. v1 used OpenMP and v2 uses (Cpp-)Taskflow. [TCAD](https://tsung-wei-huang.github.io/papers/tcad21-ot2.pdf); [WOSET 2018](https://woset-workshop.github.io/PDFs/2018/a23.pdf)
- **iTAP (ASP-DAC 2025):** an incremental task-graph partitioner for task-parallel STA. Seen in search results only, not read. [PDF](https://tsung-wei-huang.github.io/papers/2025-ASPDAC-iTAP.pdf)
- **OpenSTA:** its README advertises "query based incremental update of delays, arrival and required times", which is lazy evaluation on query. [README](https://raw.githubusercontent.com/The-OpenROAD-Project/OpenSTA/master/README.md)
- **Classic incremental timing (US 5,508,937, 1993):** levelise so that no element precedes any element that feeds it, record "frontiers of change", and re-analyse only affected nodes. [patent](https://patents.google.com/patent/US5508937)
- **Eén and Sörensson, "Temporal Induction by Incremental SAT Solving" (ENTCS 2003):** a small modification lets a CDCL solver handle a sequence of related instances, such as induction depths. MiniSat exposes an incremental interface for series of related problems. [Chalmers](https://research.chalmers.se/en/publication/74330); [MiniSat paper](https://lara.epfl.ch/w/_media/projects/minisat-anextensiblesatsolver.pdf)
- **Chockler, Ivrii, Matsliah, Moran and Nevo, "Incremental Formal Verification of Hardware" (FMCAD 2011, IBM Haifa):**
  - It reuses results of a previous run and saves the relevant parts of an IC3 proof to reproduce the proof or counterexample on a modified model. The tool is called IVE.
  - It was evaluated on HWMCC'10 and on a real IBM design, with up to two orders of magnitude improvement over full verification. That figure is from an IBM abstract, not checked against the full text.
  - The related patent US 8,996,339 maps variables between the old and new models and re-checks which candidate invariants still hold.
  - [FMCAD PDF](https://www.cs.utexas.edu/~hunt/FMCAD/fmcad11/papers/8.pdf); [IBM](https://research.ibm.com/publications/incremental-formal-verification-of-hardware); [patent](https://patents.google.com/patent/US8996339)
- **FuseIC3 (Dureja and Rozier, FMCAD 2017; journal version FMSD 2022):**
  - It reuses repaired over-approximate reachable-state frames across related models, and the authors say it applies to regression verification.
  - It was faster than checking each model separately and faster than an incremental-IC3 baseline.
  - The journal version adds model ordering and property grouping by linear-time hashing.
  - [FMCAD 2017](https://www.cs.utexas.edu/~hunt/FMCAD/FMCAD17/preprints/s7p2.pdf); [FMSD preprint](https://par.nsf.gov/servlets/purl/10399826)
- **Equivalence-checking reuse:**
  - A logic-equivalence patent stores solved sub-problems, such as cone comparisons and state-element mappings, and reuses them on later runs with local changes. [US 7,266,790](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/7266790)
  - Structural hashing of AIG nodes by (fanin ids, complement bits) detects identical substructures. [arXiv 2512.06643](https://arxiv.org/pdf/2512.06643v1)
  - DeltaSyn (ECO) matches subcircuits and uses functional hashing to find similar logic. [Krishnaswamy/Markov ISQED'07](https://web.eecs.umich.edu/~imarkov/pubs/conf/isqed07-invers.pdf)
- **Constraint caveat:** incremental verification must account for changed constraints. An old target may have been unreachable only because of old constraints. [US 7,509,605](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/7509605)

### Inferences
- **Stages (b) and (c), crossing extraction and synchronizer matching.** Treat these like incremental STA: keep a dirty frontier of changed nodes and invalidate every crossing whose backward cone intersects it. The test is cheap with a reverse index from node to the crossings whose cone contains it, which can be stored as a bitset or a roaring bitmap per node. Recompute lazily when a report or query asks for it, as OpenSTA does.
- **Stage (e), proof certificate keys.** Key each certificate on:
  - the cone's Merkle or structural hash,
  - the property hash,
  - the environment and constraint hash (SDC, reset and constant assumptions), following the constraint caveat above.

  On a hit, accept the result without re-solving.
- **Stage (e), near hits.** On a near hit (the same stable-id property, but a changed cone):
  1. Re-check the cached inductive invariant on the new cone with one SAT call: is it inductive, and does it imply the property? This is the Chockler/IVE pattern.
  2. If that fails, seed IC3 with the old clauses that still hold, as FuseIC3 does.
  3. Keep one incremental solver per cone family and switch per-property constraints with assumption literals.
- **SAT is usually unnecessary.** Most CDC proofs (gray-code, MCP or handshake stability) are small. Hash-level skipping avoids SAT entirely for unchanged cones, which in an edit loop is likely most cones.

### Gaps
- I found no public documentation on JasperGold or VC Formal proof caching internals, such as Jasper "proof cache" or "incremental"/"regression" modes. Vendor material is behind logins, so their mechanism and speedups are unverified.
- I did not obtain OpenTimer's exact incremental algorithm (frontier and levelisation details) from the paper text; only summaries.
- I did not read the full text of the Chockler et al. paper, so the IVE algorithm details beyond abstract and patent level are unverified.

## Q5. Diffing two netlists or graphs to find the changed region

### Takeaway
Use a staged match, as GumTree does for trees:
1. Exact name or path matching.
2. Hash-based matching of identical subgraphs, using Merkle or structural hashes.
3. Similarity-based matching of what remains.

GumTree's heuristic is O(n²), versus O(n³) for optimal tree diff without moves, and the optimal diff with moves is NP-hard.

### Cited Findings
- **GumTree (Falleri et al., "Fine-grained and Accurate Source Code Differencing", ASE 2014, pp. 313–324):**
  - A top-down phase maps the largest isomorphic subtrees by hash, above a minimum height.
  - A bottom-up phase maps containers whose descendants are mostly matched.
  - A recovery phase finds precise differences in what is left.
  - It handles moves and renames.
  - [paper PDF](https://www.labri.fr/perso/xblanc/data/papers/ASE14.pdf); [slides](https://www.labri.fr/perso/falleri/img/slides/ase14.pdf); [repo](https://github.com/gumtreediff/gumtree)
- **Complexity** (authors' slides): optimal tree diff without moves is O(n³), with moves NP-hard, and the GumTree heuristic is O(n²). [slides](https://www.labri.fr/perso/falleri/img/slides/ase14.pdf)
- **Evaluation:** 12,792 differencing scenarios, more accurate than related work. [repo/paper](https://github.com/gumtreediff/gumtree)
- **Netlist structural hashing:** hashing by fanin ids and polarity detects identical substructures. [arXiv 2512.06643](https://arxiv.org/pdf/2512.06643v1)
- **ECO subcircuit matching:** DeltaSyn uses functional hashing to locate similar logic. [ISQED'07](https://web.eecs.umich.edu/~imarkov/pubs/conf/isqed07-invers.pdf)

### Inferences
- **Recommended diff pipeline for a name-preserving graph:**
  1. *Source-level diff:* hash each module's elaborated body, together with its parameters, and find the changed module definitions. Most edits touch one module.
  2. *Name-based node matching inside changed modules:* most nets and regs keep their names across edits.
  3. *Unmatched remainder:* match by bottom-up Merkle hash (cell type, parameters, multiset of fan-in hashes). This catches renames. A Weisfeiler–Lehman-style hash, iterated 2–3 rounds, handles graphs with cycles once flops are cut.
  4. *Changed region:* the unmatched nodes plus nodes whose fan-in hash changed. Stages (a) to (e) are seeded from this set.
- **Mapping for IC3 invariant reuse.** The node mapping from this diff is exactly the variable mapping that Chockler-style invariant reuse needs.

### Gaps
- I found no published netlist-diff tool that combines name matching with Merkle subgraph hashing for RTL-structural graphs. The Yosys or ABC structural hashing route (strash) is the closest, and I did not verify it here.
