# Commercial CDC / RDC Verification Tools: Architecture, Rules, Methodology, Capacity, Hierarchy, Pain Points (as of Dec 2026)

Scope note: research was done with web search and fetch only (about 30 calls). Vendor rule manuals (SolvNet, SupportNet, Siemens Support Center) are behind logins, so detailed rule taxonomies are thinly sourced from public material. Anything not backed by a public source is listed under Gaps, including rule names known from background knowledge.

## 1. Product landscape and naming (current vs legacy)

### Takeaway
There are four major vendors. Synopsys sells VC SpyGlass CDC/RDC, the successor to the Atrenta SpyGlass line. Siemens sells Questa CDC/RDC, the former Mentor 0-In line, now under the Questa One umbrella. Real Intent sells Meridian CDC/RDC. Cadence sells the Jasper CDC/RDC apps (formal) and Conformal Litmus (constraints plus CDC). In March 2026 Accellera released a vendor-neutral CDC/RDC IP-abstraction standard. FPGA vendors ship lighter rule-based checkers.

### Cited Findings
- Synopsys positions VC SpyGlass CDC as offering "structural and functional CDC analysis using formal and simulation based solutions" with UPF- and SDC-based CDC analysis — [Synopsys VC SpyGlass CDC](https://synopsys.com/verification/static-and-formal-verification/vc-spyglass/vc-spyglass-cdc.html)
- Synopsys calls VC SpyGlass its "next-generation" RTL signoff platform. It uses design setup and Tcl commands consistent with Design Compiler and PrimeTime, supports multiple cores, and is natively integrated with Verdi for debug — [Synopsys hier CDC white paper, 2020](https://www.synopsys.com/content/dam/synopsys/verification/white-papers/achieving-cdc-signoff-with-hier-cdc-flow-wp.pdf)
- Legacy SpyGlass CDC (Atrenta-era, SGDC constraints) still has its own pages and datasheets — [SpyGlass CDC](https://synopsys.com/verification/static-and-formal-verification/spyglass/spyglass-cdc.html); [SpyGlass CDC datasheet page](https://www.synopsys.com/verification/resources/datasheets/spyglass-cdc.html)
- Siemens Questa CDC fact sheet and Questa RDC fact sheet — [Questa CDC fact sheet](https://resources.sw.siemens.com/en-US/fact-sheet-questa-clock-domain-crossing-fact-sheet); [Questa RDC fact sheet](https://resources.sw.siemens.com/en-US/fact-sheet-questa-rdc)
- Siemens announced the "Questa One smart verification solution" in May 2025, available June 2025. Its principles are connected, data-driven and scalable verification, and it includes lint with auto-correction and GenAI SVA generation — [Siemens Questa One press release](https://news.siemens.com/et-ee/siemens-questa-one/)
- In February 2026 Siemens announced the Questa One Agentic Toolkit, in early access. It includes a "CDC Agent" that "optimally configures, then runs" CDC verification, and the toolkit works with GitHub Copilot, Claude Code, Cursor, Cline and Siemens Fuse — [Microwave Journal on Questa One agentic AI](https://www.microwavejournal.com/articles/45426-siemens-accelerates-integrated-circuit-design-and-verification-with-agentic-ai-in-questa-one)
- Cadence: the Jasper CDC App is formal-based and does structural, functional and reconvergence analysis. It is packaged with the Jasper Superlint App in Cadence's RTL signoff flow — [Cadence Jasper CDC App](https://www.cadence.com/en_US/home/tools/system-design-and-verification/formal-and-static-verification/jasper-verification-platform/jaspergold-clock-domain-crossing-app.html); [Jasper static verification apps](https://www.cadence.com/en_US/home/tools/system-design-and-verification/formal-and-static-verification/jasper-static-verification-apps.html)
- Cadence introduced Conformal Litmus in 2019 as a next-generation constraint and CDC signoff tool covering early RTL through implementation. The 2025 Cadence academic licensing list still includes "Conformal Litmus Signoff 23.2" and Jasper 24.09 — [EEJournal on Conformal Litmus](https://www.eejournal.com/industry_news/cadence-introduces-conformal-litmus-to-deliver-fastest-path-to-full-chip-constraints-and-cdc-signoff/); [Cadence 2025 academic licensed materials](https://www.cadence.com/content/dam/cadence-www/global/en_US/documents/terms-and-conditions/2025-licensed-materials-academic-use.pdf)
- A Cadence community thread (2018 era) describes Conformal Litmus as implementation-side and Jasper CDC as RTL-verification-side, with overlap between them — [Cadence forum: Conformal Litmus vs JasperGold CDC](https://community.cadence.com/cadence_technology_forums/f/functional-verification/46788/conformal-litmus-vs-jaspergold-cdc)
- Excellicon was reportedly acquired by Siemens in May 2025. Siemens now lists a "Constraints Certifier" product with Excellicon-derived capabilities — [CB Insights](https://www.cbinsights.com/compare/blue-pearl-software-vs-excellicon); [Siemens Constraints Certifier](https://www.siemens.com/en-us/products/ic/ic-design/gencellicon/constraints-certifier/) (acquisition date not verified against a primary announcement)
- Real Intent's portfolio includes Ascent Lint, Meridian CDC and Meridian RDC. lowRISC deployed all three on OpenTitan — [Design & Reuse: lowRISC deploys Real Intent](https://design-reuse.com/news/news56213.html)

### Inferences
- The name "Conformal CDC" appears to be legacy and superseded by Conformal Litmus, the static constraints-plus-CDC tool, and the Jasper CDC app, the formal tool. No end-of-life notice was found.
- In current usage "SpyGlass CDC" (SGDC, Atrenta rule names) is legacy and "VC SpyGlass CDC" (Tcl/SDC, Verdi, VC Static) is current. Synopsys still publishes pages for both.
- "0-In CDC" is the historical Mentor name. Questa CDC is now part of the Questa One branding.

### Gaps
- No public Cadence end-of-life notice for Conformal CDC or for a legacy "Encounter Conformal CDC" was found.
- No 2026 Real Intent release news was found by search. The search index mixed up Meridian with unrelated companies.

## 2. Check categories, rule taxonomies, and synchronizer recognition

### Takeaway
All tools share a common taxonomy:
- Setup and clock/reset inference
- Unsynchronized crossings, single-bit and multi-bit
- Synchronizer structure checks, such as combinational logic before the sync, fanout before the sync, and multiple source clocks
- Reconvergence and convergence, plus divergence
- Glitch checks
- Reset synchronization and RDC
- Protocol and functional checks (handshake, FIFO, gray code), proven formally or by generated assertions

Synchronizers are recognized structurally by template matching, for example nDFF, MUX/enable, handshake, FIFO and custom user-defined synchronizers, and then optionally checked functionally.

### Cited Findings
**Synopsys (VC SpyGlass / SpyGlass)**
- The hier CDC white paper names the core issue classes: metastability from a missing synchronizer, reconvergence of independently synced signals (offset by one cycle), divergence (one source synced twice), glitches on CDC paths, and reset synchronization (synchronous de-assert) — [Synopsys hier CDC WP](https://www.synopsys.com/content/dam/synopsys/verification/white-papers/achieving-cdc-signoff-with-hier-cdc-flow-wp.pdf)
- Legacy SpyGlass rule Ac_unsync01 flags unsynchronized crossings. A Synopsys slide example shows it firing only in one mux mode. Clock_info05 flags clocks converging on a destination — [Synopsys "CDC Signoff using SDC" slides (Scribd copy)](https://www.scribd.com/document/707545781/CDC-Signoff-using-SDC)
- The same slides note that SDC assumes clocks are synchronous by default while SGDC assumes they are asynchronous, so the exceptions differ. A mapping command is used to match SDC pin names — [Scribd copy of Synopsys slides](https://www.scribd.com/document/707545781/CDC-Signoff-using-SDC)
- VC SpyGlass CDC can generate a "Static Database to verify CDC protocols and assumptions made for structural analysis", which links structural checks to formal or simulation checks — [Synopsys VC SpyGlass CDC page](https://origin-www.synopsys.com/verification/static-and-formal-verification/vc-spyglass/vc-spyglass-cdc.html)

**Siemens Questa CDC**
- Questa CDC follows a three-step methodology: static structural and reconvergence analysis, then simulation with CDC coverage monitors, then metastability-effects injection (CDC-FX) in simulation. In the last step only the tests found effective in step 2 are re-run — [TechDesignForums: Three steps to complete CDC verification](https://www.techdesignforums.com/practice/?p=11845)
- Questa CDC automatically generates protocol checkers (assertions) so CDC signal stability can be checked in simulation — [Mentor Questa CDC page](https://www.mentor.com/products/fv/questa-cdc)
- The CDC-FX app injects metastability into RTL functional simulation to check that the DUT tolerates the random delays metastability causes — [Siemens Questa CDC fact sheet](https://resources.sw.siemens.com/en-US/fact-sheet-questa-clock-domain-crossing-fact-sheet)
- Questa RDC identifies reset domains, their related clock domains and reset synchronizers, including UPF low-power structures. It checks exhaustively with formal methods on RTL only, needs no testbench, and auto-detects RDC synchronization structures — [Questa RDC fact sheet](https://resources.sw.siemens.com/en-US/fact-sheet-questa-rdc)
- Siemens RDC material: an RDC solution "must identify glitches due to combinational resets". Functional analysis of reset assertion sequences filters out safe crossings, and reset tree checks should be done before RDC analysis — [Siemens white paper: Faster reset verification closure with intelligent RDC](https://resources.sw.siemens.com/pl-PL/white-paper-faster-reset-verification-closure-with-intelligent-reset-domain-crossings); [Siemens WP: RDC issues for reset tree bugs](https://resources.sw.siemens.com/cs-CZ/white-paper-on-analysis-of-rdc-issues-for-identifying-reset-tree-design-bugs/)
- Siemens blog (Sept 2025) on RDC crossings into non-resettable registers (NRRs) — [Verification Horizons: No reset, no worries](https://blogs.sw.siemens.com/verificationhorizons/2025/09/16/no-reset-no-worries-smarter-ways-to-tackle-rdcs-to-nrrs/)

**Real Intent Meridian**
- Meridian CDC (2022) has multimode analysis: multiple clocks reaching a flop are analyzed for all modes in one run. Static engines "eliminate impossible clock and data combinations". It identifies metastability, loss of correlation and glitch propagation, and has multimode-aware dynamic CDC models for simulation, plus improvements to handshake, interface, glitch and reconvergence handling — [Design & Reuse: Meridian CDC multimode 10X](https://us.design-reuse.com/news/52135/real-intent-meridian-cdc-multimode-coverage.html)
- Meridian RDC (2022) runs multi-scenario RDC: one setup covers multiple reset scenarios in one run and produces one consolidated report. It does structural plus functional analysis for metastability, glitches and reset convergence, and has an "RDC Simportal" to check reset scenario specs against simulation — [Design & Reuse: Meridian RDC low noise](https://design-reuse.com/news/52081/real-intent-meridian-rdc-low-noise-reporting-debug.html)

**Cadence Jasper CDC/RDC**
- Jasper detects standard synchronizer schemes automatically (nDFF, MUX, handshake, FIFO) and generates structural and functional (formal) checks for each recognized scheme. It infers CDC/RDC intent from the design plus Tcl constraints or SDC. Metastability is modeled in both formal and simulation, users can write custom properties that are proven under metastability, and waivers are validated with an "auto/safe waiver flow" — [Cadence Jasper CDC App](https://www.cadence.com/en_US/home/tools/system-design-and-verification/formal-and-static-verification/jasper-verification-platform/jaspergold-clock-domain-crossing-app.html); [Cadence blog: metastability-aware verification](https://community.cadence.com/cadence_blogs_8/b/fv/posts/training-insights---metastability-aware-verification-elevate-your-signoff-with-jaspergold-cdc-app)

**AMD Vivado report_cdc (fully public rule table, a good taxonomy reference)**
- CDC-1 (Critical): single-bit unsynchronized or unknown circuitry
- CDC-2 (Warning): single-bit, 2+ stage synchronizer, ASYNC_REG missing on some or all flops
- CDC-3 (Info): single-bit, 2+ stage synchronizer, ASYNC_REG present
- CDC-4 (Critical): multi-bit unsynchronized or unknown circuitry
- CDC-5 (Warning): multi-bit synchronized, ASYNC_REG missing
- CDC-6 (Warning): multi-bit synchronized, ASYNC_REG present
- CDC-7 (Critical): asynchronous clear/preset unsynchronized
- CDC-8 (Warning): asynchronous clear/preset synchronized, ASYNC_REG missing
- CDC-9 (Info): asynchronous reset synchronized, ASYNC_REG present
- CDC-10 (Critical): combinational logic in the fanin of a synchronizer
- CDC-11 (Critical): fanout before a synchronizer
- CDC-12 (Critical): multi-clock fanin to a synchronizer
- CDC-13 (Critical): CDC on a non-FD primitive
- CDC-15 (Warning): clock-enable-controlled CDC
- CDC-16 (Warning): mux-controlled CDC
- CDC-17 (Warning): mux data-hold CDC
- CDC-18 (Info): HARD_SYNC primitive
- CDC-26 (Warning): LUTRAM read/write collision

Source for the whole table: [AMD UG906 2025.2: CDC report rules](https://docs.amd.com/r/2025.2-English/ug906-vivado-design-analysis/Understanding-the-Clock-Domain-Crossings-Report-Rules)
- Vivado groups CDC-1 and CDC-4 as "Unknown" and CDC-13 and CDC-14 as "Unsafe" in its rule-precedence scheme. `-all_checks_per_endpoint` reports every violation per endpoint — [AMD UG906 2023.1: CDC rules precedence](https://docs.amd.com/r/2023.1-English/ug906-vivado-design-analysis/CDC-Rules-Precedence)
- Users cannot change Vivado CDC rule severities, unlike DRC — [AMD UG906 2021.2](https://docs.amd.com/r/2021.2-English/ug906-vivado-design-analysis/Understanding-the-Clock-Domain-Crossings-Report-Rules)

**Intel Quartus**
- The Quartus Design Assistant uses CDC-500xx rule IDs, for example CDC-50001 "1-Bit Asynchronous Transfer Not Synchronized" — [Intel Quartus help: CDC-50001](https://www.intel.com/content/www/us/en/programmable/quartushelp/21.3/da_rules/cdc_50001.htm)

**Aldec ALINT-PRO**
- The ALDEC_CDC rule plug-in has two parts: constraint rules (clocks, resets, I/O delay analysis) and CDC/RDC rules (synchronizer structure analysis). Its core mechanisms are clock and reset auto-detection, clock-domain extraction and synchronizer pattern recognition. Users can define custom synchronizers. The tool generates CDC testbench assertions per synchronizer type (NDFF, MUX) and checks for glitch-free synchronizer inputs — [ALINT-PRO-CDC datasheet 2015.01](https://www.aldec.com/files/products/ALINT-PRO-CDC_Datasheet_2015.01.pdf); [Aldec CDC/RDC solutions page](https://aldec.com/solutions/functional_verification/cdc_and_rdc_verification); [Aldec custom synchronizers](https://support.aldec.com/en/support/resources/multimedia/presentations/2244); [Aldec reconvergence article](https://support.aldec.com/en/support/resources/documentation/articles/2140)

**Blue Pearl**
- The Visual Verification Suite covers RTL analysis, CDC checking, and SDC creation and validation. It has a visual environment for CDC issues and false and multicycle paths, and targets FPGA and DO-254 users — [EEJournal on Blue Pearl](https://www.eejournal.com/industry_news/6161/); [TechDesignForums sponsor page](https://www.techdesignforums.com/sponsors/?p=32)

### Inferences
- A common rule skeleton for a new tool is:
  - setup and clock-info rules
  - unsynchronized crossing rules, single-bit and multi-bit
  - sync-structure rules (combinational logic before the sync, fanout, multiple sources, missing ASYNC_REG-like attribute)
  - convergence and divergence rules
  - glitch rules
  - reset rules (async reset sync, RDC ordering, NRR)
  - protocol rules (handshake, FIFO, gray code)

  Vivado's public table is the clearest open template for severity levels and categories.
- Synchronizer recognition at all vendors is template matching on netlist structure: a chain of N flops on the destination clock with no logic between them, a mux or enable with a synchronized select, a handshake, or a FIFO with gray pointers. Functional verification of the protocol is a separate formal or simulation step.

### Gaps
- Legacy SpyGlass rule names were not verified from a public source beyond Ac_unsync01 and Clock_info05. From background knowledge only, and not to be treated as sourced:
  - Ac_sync01/Ac_sync02: synchronized single-bit and multi-bit
  - Ac_unsync01/02: unsynchronized scalar and vector
  - Ac_conv01-04: convergence of synced signals
  - Ac_glitch01-03: glitch-prone crossings
  - Ac_cdc01: data hold / fast-to-slow
  - Clock_sync01/Reset_sync01/02, Setup_* rules
  - goals cdc_setup / cdc_verify_struct / cdc_verify
  - SGDC commands clock, reset, abstract_port, qualifier, cdc_false_path, quasi_static
  
  A SolvNet rule reference is needed to confirm them.
- Questa CDC rule/check names (e.g. "no_sync", "combo_logic", "multi_bits", "reconvergence", "dmux", "two_dff") are also from background knowledge and were not verified publicly.
- No public rule list was found for Meridian CDC or Jasper CDC.

## 3. Internal algorithms and patents

### Takeaway
The patent record shows three families of approach. The first is metastability-effects injection: Mentor/0-In patents from 2004 onward cover pseudo-random inversion of register outputs, injectors combined with bounded model checking, and X-state insertion. The second is hybrid static structural-plus-functional CDC (Atrenta). The third is RDC detection and classification (Synopsys). Real Intent publicly describes a "minimally Boolean" engine, in contrast to full formal, as the source of its capacity advantage.

### Cited Findings
- US8438516 (family US7712062, US8914761, pub US2010/0287524), "Metastability effects simulation for a circuit description". Original assignee is Mentor Graphics, now Siemens Industry Software. Inventors are Tai An Ly, Ka Kei Kwok, Vijaya Vardhan Gupta and Lawrence Curtis Widdoes Jr. Priority date is June 1, 2004, and the patent has expired for unpaid fees. The method inserts "metastability injector" circuits with enable inputs on CDC paths, uses formal analysis (bounded model checking) to find a stimulus that violates an assertion with injection enabled, and replays the stimulus in an RTL simulator — [Google Patents US8438516](https://patents.google.com/patent/US8438516)
- The same family describes detectors for clock-edge alignment and for a CDC-receiving register's input changing. At those times the simulation "pseudo-randomly invert[s] outputs of registers receiving clock-domain-crossing signals" — [US20100287524A1 PDF](https://patentimages.storage.googleapis.com/d6/c5/05/d74f3fd325d68f/US20100287524A1.pdf)
- US9268889: a shadow network with an asynchronous transition detector, a sample detector and a metastability timer for asynchronous crossings. The assignee was not confirmed — [Google Patents US9268889](https://patents.google.com/patent/US9268889)
- US10755010, "Metastability insertion using the X-state": marks trigger events (clock glitches, async resets, CDC violations) and models them as X in simulation. The assignee was not confirmed — [Google Patents US10755010](https://patents.google.com/patent/US10755010)
- Atrenta US8984457 covers hybrid CDC verification: static CDC verification including structural and functional verification, plus a dynamic part. Atrenta US8448111 identifies destinations through clock-domain analysis — [Justia: Atrenta patents (search snippet)](https://patents.justia.com/assignee/atrenta-inc); [uspto.report US8448111](https://uspto.report/patent/grant/8448111)
- Real Intent patents US10935595 (filed Feb 20, 2019, granted Mar 2, 2021; inventors Vimjam, Sachdeva, Narain, Vyedin) and US10936774 (Katzir, Mahajan, Narain, Vimjam). Their subject matter was not confirmed — [Justia: Real Intent assignee](https://patents.justia.com/assignee/real-intent-inc)
- Synopsys US11907631, "Reset domain crossing detection and simulation": identifies RDCs between flip-flops that lead to an observation point, then classifies each RDC — [Justia US11907631](https://patents.justia.com/patent/11907631)
- VSYNC Circuit US8631364 automatically identifies the elements of a CDC synchronization circuit that need constraining — [Justia: VSYNC Circuit](https://patents.justia.com/assignee/vsync-circuit-ltd)
- Real Intent's CEO (Prakash Narain, DVCon/DeepChip panel, Feb 2026) describes a "minimally Boolean" engine with "a tremendous runtime and capacity advantage" over formal tools. The editor's note puts formal tools at about 2-3M gates of capacity — [DeepChip ESNUG 600 Item 2](https://deepchip.com/items/0600-02.html)
- A Mentor DVCon paper on emulation-based CDC jitter and metastability injection says injection can be applied independently at every CDC path — [DVCon: CDC jitter/metastability via emulation](https://dvcon-proceedings.org/wp-content/uploads/verification-of-clock-domain-crossing-jitter-and-metastability-tolerance-using-emulation.pdf)
- There is a patent on debugging metastability in digital circuits (US 11892504) — [USPTO 11892504](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/11892504)

### Inferences
- The early metastability-injection patents (2004 priority, US8438516 now expired) suggest the basic CDC-FX-style injection ideas are no longer patent-encumbered in the US, at least for that family. A freedom-to-operate review is still needed.
- Static CDC tools are mostly graph and structural (clock propagation, then crossing enumeration, then template matching), with limited Boolean reasoning used for pruning, for example impossible clock/data combinations and mode analysis. Formal is reserved for protocol checks. This is consistent with Real Intent's "minimally Boolean" framing and with Jasper's formal-first positioning.

### Gaps
- Google Patents and Justia assignee pages returned 403. I could not list all Synopsys, Siemens, Real Intent or Cadence CDC/RDC patents or read their claims, including whether Synopsys has ML-clustering patents.
- No public description was found of internal data structures such as clock-domain propagation algorithms or convergence-detection complexity.

## 4. Capacity, performance, multi-threading, incremental runs

### Takeaway
Most capacity numbers are vendor marketing claims: "billion gate" for VC SpyGlass, Questa CDC and RDC, and Meridian's 560M-gate flat run. Independent numbers are scarce. Formal-first tools are said to top out at a few million gates per proof.

### Cited Findings
- Synopsys: VC SpyGlass targets "multi billion gate designs". A GUS 2019 chart shows the share of designs above 1B gates growing. Multi-core support is claimed — [Synopsys hier CDC WP](https://www.synopsys.com/content/dam/synopsys/verification/white-papers/achieving-cdc-signoff-with-hier-cdc-flow-wp.pdf)
- VC SpyGlass RDC claims "Billion Gate Capacity", PrimeTime-compatible SDC, UPF-aware RDC through VC LP, and a low-noise option that skips reset-less sequential elements — [Synopsys VC SpyGlass RDC](https://origin-www.synopsys.com/verification/static-and-formal-verification/vc-spyglass/vc-spyglass-rdc.html); [VC SpyGlass RDC datasheet](https://origin-www.synopsys.com/content/dam/synopsys/verification/datasheets/vc-spyglass-rdc-ds.pdf)
- A Synopsys Japan article claims VC SpyGlass RDC has about 3x the performance of the previous-generation RDC solution and supports flat and SAM-based hierarchical flows — [Synopsys Japan: RDC Part 2](https://www.synopsys.com/ja-jp/japan/today-tomorrow/tt118-art6-reset-domain-crossing-2.html)
- Real Intent (SemiWiki DAC interview, undated) says Meridian CDC uses a flat approach and handles 560 million gates at a time — [SemiWiki: Real Intent at DAC](https://semiwiki.com/?p=2464)
- Meridian CDC 2022: root-cause grouping and incremental CDC give a claimed 10x efficiency gain. The 10x applies to refinement after setup. Incremental runs cut iteration time "from hours to minutes", and memory use dropped 30% — [Design & Reuse: Meridian CDC 10X](https://us.design-reuse.com/news/52135/real-intent-meridian-cdc-multimode-coverage.html)
- Meridian Physical CDC claimed "the largest flat capacity of any tool in the industry", with no number given — [Design & Reuse: Meridian Physical CDC](https://www.design-reuse.com/news/37428/real-intent-meridian-physical-cdc.html)
- A DeepChip user (DAC'17) said Real Intent "claims gigabyte capacity" but the user's chip was not large enough to test it. Users also said "There's no way Jasper can do 500 M CDC" — [DeepChip DAC'17 Item 6](https://deepchip.com/items/dac17-06.html)
- The DeepChip editor (2026) puts formal tools at about 2-3M gates of capacity, with full proofs that can take up to 12 months. Real Intent's Sentry (security) handles about 100M gates in about 5 hours — [DeepChip ESNUG 600 Item 2](https://deepchip.com/items/0600-02.html)
- The Questa CDC fact sheet mentions billion-gate-class hierarchical, formal-based CDC — [Questa RDC fact sheet (references CDC billion-gate)](https://resources.sw.siemens.com/en-US/fact-sheet-questa-rdc); [Questa CDC fact sheet](https://resources.sw.siemens.com/en-US/fact-sheet-questa-clock-domain-crossing-fact-sheet)

### Inferences
- A flat run of about 500M gates, plus hierarchical abstraction for designs above 1B gates, is the competitive bar. Incremental re-analysis and multi-threading are expected features.

### Gaps
- No independent, controlled runtime benchmark comparing the tools was found. EDA license terms generally forbid publishing benchmarks (background knowledge, unsourced).
- No details were found on thread counts or distributed processing for any vendor.

## 5. Hierarchical and abstract-model approaches and trade-offs

### Takeaway
All major vendors do bottom-up sign-off with block abstracts:
- Synopsys: Signoff Abstract Model (SAM)
- Siemens: Hierarchical Data Model (HDM)
- Real Intent: hierarchical flow without waivers, at full-chip precision
- Accellera: the new 2026 standard for portable IP CDC/RDC abstraction

The main trade-off is accuracy versus capacity. Abstracts keep the boundary logic so top-level convergence and glitch checks still work, but block assumptions must be validated against the top-level context.

### Cited Findings
- Synopsys SAM keeps the block logic relevant to CDC at the boundary. Top-level reports are "the same as flat run reports without the block-level reports" and catch every crossing, convergence and glitch issue except those lying entirely inside SAM blocks. Synopsys claims "100% coverage with CDC checks including sequential convergences" — [Synopsys hier CDC WP](https://www.synopsys.com/content/dam/synopsys/verification/white-papers/achieving-cdc-signoff-with-hier-cdc-flow-wp.pdf)
- SAM flow details:
  - SAMs are loaded at elaboration, and the rest is the same as a flat run, which Synopsys calls "more stable and less error prone".
  - Waivers created in the SAM flow can be transformed to apply to flat runs.
  - Encrypted modules are supported automatically, so IP vendors can ship encrypted abstracts.
  - After import, block assumptions (clock, reset, constant, quasi-static) are validated against the constraints propagated from the chip level, and mismatches are flagged.
  - The flow is bottom-up: IP, then mid-top subsystem SAMs, then SoC.

  Source: [Synopsys hier CDC WP](https://www.synopsys.com/content/dam/synopsys/verification/white-papers/achieving-cdc-signoff-with-hier-cdc-flow-wp.pdf)
- The Siemens Questa HDM is "equivalent to an abstract CDC model of the IP that captures the CDC intent of the block along with its integration rules". It can be reused across releases and designs, hides IP internals, and still verifies reconvergence at SoC level (Ping Yeung, 2019) — [Verification Academy: Comprehensive CDC Verification Using Advanced Hierarchical Data Models](https://verificationacademy.com/topics/clock-domain-crossing/comprehensive-cdc-verification-using-advanced-hierarchical-data-models/)
- Meridian CDC 5.0 added a hierarchical flow with partitioned analysis "without waivers or sacrifice of top-level full-chip precision", aimed at giga-scale sign-off. The 2022 release supports "complete, flat and hierarchical" sign-off — [SemiWiki: Real Intent at DAC](https://semiwiki.com/?p=2464); [Design & Reuse: Meridian CDC multimode](https://us.design-reuse.com/news/52135/real-intent-meridian-cdc-multimode-coverage.html)
- A Siemens DVCon presentation argues that constraints and waivers should be valid and consistent throughout, and recommends hierarchical CDC so that IP sign-off carries up to the top — [DVCon: Mind the gaps](https://dvcon-proceedings.org/wp-content/uploads/mind-the-gaps-creating-closing-gaps-between-design-and-verification.pdf)
- Accellera "Standard for IP Abstraction for Clock and Reset Domain Crossing Integration 1.0" was approved March 2, 2026. It provides vendor-neutral capture of CDC/RDC intent so results are reusable across tools, and it complements HDL and IP-XACT. The working group chair is Lee Fueng Yap — [Accellera press release](https://www.accellera.org/news/press-releases/427-accellera-approves-clock-and-reset-domain-crossing-standard-1-0-for); [CDC Standard v1.0 PDF](https://www.accellera.org/images/downloads/standards/cdc/CDC_Standard_v1.0.pdf); [Accellera CDC download page](https://www.accellera.org/downloads/standards/clock-domain-crossing)
- The Accellera quote sheet includes NVIDIA, Qualcomm, Siemens EDA, STMicroelectronics and Renesas. Some members call the standard "CDC LRM 1.0" — [Accellera quote sheet](https://accellera.org/news/press-releases/426-quotes-accellera-approves-clock-and-reset-domain-crossing-standard-1-0-for-release)
- A SemiWiki DVCon 2026 post dates the 1.0 release to March 2025, which conflicts with the official March 2026 date — [SemiWiki: Accellera updates at DVCon 2026](https://semiwiki.com/semiconductor-services/367882-accellera-updates-at-dvcon-2026/)

### Inferences
- Abstract models have to carry four things:
  - Port-to-clock and port-to-reset associations, including virtual and async attributes
  - Boundary sync status (synced, unsynced, or source is a flop)
  - Combinational boundary paths and convergence/glitch-relevant logic
  - Assumptions to validate at the integration level, such as constant or quasi-static ports and expected clock relationships

  Synopsys keeps the actual boundary logic, a gray-box approach. The Accellera standard aims for a portable, attribute-based form.
- Trade-offs: black-box is fast but loses top-level convergence. Gray-box or SAM keeps accuracy but needs assumption validation. Fully flat is the most precise but has capacity and report-volume problems.

### Gaps
- I did not read the Accellera standard's syntax, which may be Tcl-like commands or attributes, from the PDF. Which vendors have shipped support for it as of Dec 2026 was not confirmed.
- I did not access the full Siemens HDM paper with its consistency checks and numbers.

## 6. Constraint formats and setup

### Takeaway
The industry has moved from proprietary constraint files (Atrenta SGDC, Questa directives/Tcl) toward SDC plus Tcl compatible with implementation tools (PrimeTime-style). UPF is used for power-aware CDC and RDC. Mode and multimode handling is a key setup pain.

### Cited Findings
- VC SpyGlass uses DC/PrimeTime-consistent setup and Tcl, which Synopsys says reduces setup time between implementation and verification — [Synopsys hier CDC WP](https://www.synopsys.com/content/dam/synopsys/verification/white-papers/achieving-cdc-signoff-with-hier-cdc-flow-wp.pdf)
- Legacy SpyGlass SGDC treats clocks as asynchronous by default, while SDC treats them as synchronous. Mixing the two needs mapping commands — [Scribd Synopsys slides](https://www.scribd.com/document/707545781/CDC-Signoff-using-SDC)
- Synopsys has a webinar on "constraints-driven CDC and RDC verification" — [Synopsys webinar](https://www.synopsys.com/webinars/constraints-driven-cdc-and-rdc-verification.html)
- Jasper infers intent from the design plus Tcl constraints or SDC — [Cadence Jasper CDC App](https://www.cadence.com/en_US/home/tools/system-design-and-verification/formal-and-static-verification/jasper-verification-platform/jaspergold-clock-domain-crossing-app.html)
- A 2012 vendor claim says Meridian was the only tool set up with SDC constraints. In 2017 a user praised Real Intent Verix's "one single setup for multi-mode CDC" with multi-mode SDC — [DeepChip ESNUG 501 Item 3](https://www.deepchip.com/items/0501-03.html); [DeepChip DAC'17 Item 6](https://deepchip.com/items/dac17-06.html)
- A Siemens/Questa DVCon poster on configurable designs found that "constraints are not sufficient in a highly configurable design". CDC waivers grew from 94 for 1 core to 607 for 24 cores, and the poster recommends linking waivers to bug tickets — [DVCon: Avoiding Confounding Configurations, RDC methodology](https://dvcon-proceedings.org/wp-content/uploads/Avoiding-Confounding-Configurations-An-RDC-Methodology-for-Configurable-Designs.pdf)
- A 2014 user review ranked Excellicon Concert highly for timing-intent verification and multi-mode SDC — [DeepChip ESNUG 537 Item 1](https://deepchip.com/items/0537-01.html)
- In Vivado, the ASYNC_REG attribute decides whether a recognized synchronizer is classed as Info or Warning (CDC-2/3/5/6/8/9) — [AMD UG906](https://docs.amd.com/r/2025.2-English/ug906-vivado-design-analysis/Understanding-the-Clock-Domain-Crossings-Report-Rules)

### Inferences
- A new tool should accept SDC (create_clock, create_generated_clock, set_clock_groups -asynchronous, set_case_analysis for modes) plus a small CDC-specific Tcl extension for quasi-static signals, reset definitions, custom synchronizers and IP abstract ports. It should also plan for import and export of the Accellera standard.

### Gaps
- The full command syntax of SGDC, Questa CDC directives and Meridian's constraint commands was not publicly available.

## 7. Waivers, noise, reporting, ML and root-cause grouping

### Takeaway
Noise is the biggest complaint across tools. Vendors answer with grouping by root cause (Synopsys ML-RCA, Real Intent root-cause groups), data mining (Siemens), waiver validation (Jasper "auto/safe waiver"), and more recently agentic AI setup (Siemens CDC Agent). Users report weeks of waiver review.

### Cited Findings
- Synopsys ML-based root-cause analysis (ML-RCA) on VC SpyGlass groups millions of CDC violations into fewer root-cause signatures and gives debug hints. Synopsys claims "10X faster CDC analysis and RTL signoff", with the method details not public — [SemiEngineering: Achieve 10X Faster CDC Debug Leveraging ML](https://semiengineering.com/achieve-10x-faster-cdc-debug-leveraging-machine-learning/); [Synopsys WP page](https://www.synopsys.com/verification/resources/whitepapers/10x-cdc-debug-ml.html); [Synopsys glossary: CDC](https://www.synopsys.com/content/synopsys/en-us/glossary/what-is-clock-domain-crossing)
- Real Intent says root-cause groups make refinement 10x faster than manual methods. Meridian RDC (2022) reduces noise in metastability reports from reset assertion and de-assertion — [Design & Reuse: Meridian CDC](https://us.design-reuse.com/news/52135/real-intent-meridian-cdc-multimode-coverage.html); [Design & Reuse: Meridian RDC](https://design-reuse.com/news/52081/real-intent-meridian-rdc-low-noise-reporting-debug.html)
- Siemens used data mining on RDC results and cut verification closure from about 10 days to under 4 in a case study — [Siemens WP: RDC closure using advanced data analytics](https://resources.sw.siemens.com/en-US/white-paper-reset-domain-crossing-design-verification-closure-using-advanced-data)
- Jasper validates waivers with an auto/safe waiver flow and debugs in Jasper Visualize — [Cadence Jasper CDC App](https://www.cadence.com/en_US/home/tools/system-design-and-verification/formal-and-static-verification/jasper-verification-platform/jaspergold-clock-domain-crossing-app.html)
- Synopsys: SAM-flow waivers can be transformed to the flat context — [Synopsys hier CDC WP](https://www.synopsys.com/content/dam/synopsys/verification/white-papers/achieving-cdc-signoff-with-hier-cdc-flow-wp.pdf)
- The DeepChip editor (2026) says static analysis is noisy with false positives and an engineer may need about 3 weeks of review and waivers — [DeepChip ESNUG 600 Item 2](https://deepchip.com/items/0600-02.html)
- User comments (DAC'17):
  - SpyGlass CDC: "it takes a while for our designers to set up and clean up all noise messages in running CDC for every mode".
  - Meridian CDC: praised for "low noise" and "very fast performance".
  - Meridian criticism: defining waivers "takes a lot of clicks", and clicking in the wrong order "can change your results".
  - One user's ranking: Meridian CDC, Excellicon ConDor, Ausdia TimeVision CDC, SpyGlass CDC, Questa CDC.

  Source: [DeepChip DAC'17 Item 6](https://deepchip.com/items/dac17-06.html)
- Meridian 2022 debug: instant schematics with coloring and context-specific attributes — [Design & Reuse: Meridian CDC](https://us.design-reuse.com/news/52135/real-intent-meridian-cdc-multimode-coverage.html)
- Vivado: `report_cdc -details` and `-severity` filtering, `-all_checks_per_endpoint` — [AMD UG906 2023.1 precedence](https://docs.amd.com/r/2023.1-English/ug906-vivado-design-analysis/CDC-Rules-Precedence)

### Inferences
- Differentiators that matter most to users: grouping violations by root cause (e.g. a common source flop or a missing constraint), multimode merging of results, waivers that survive RTL edits and hierarchy changes (robust object naming), and actionable "fix the constraint vs fix the RTL" hints.

### Gaps
- No public detail was found on Synopsys ML-RCA features or model type, Real Intent "smart report" internals, or waiver file formats (e.g. SpyGlass .awl / waive -rule syntax, Questa cdc_waivers). These are known from background knowledge only and unverified.

## 8. Independent comparisons and user experiences

### Takeaway
No rigorous, recent, independent head-to-head benchmark is public. The evidence is anecdotal: DeepChip user rankings, mostly favorable to Real Intent on noise and speed, vendor-authored DVCon papers, and vendor panel comments.

### Cited Findings
- The DAC'17 DeepChip "Best of" user ranking is quoted in section 7. It is one user's view, and most tools got no written comments — [DeepChip DAC'17 Item 6](https://deepchip.com/items/dac17-06.html)
- 2016 and 2012 DeepChip items discuss CDC tools, with dated content — [DeepChip ESNUG 561 Item 7](https://deepchip.com/items/0561-07.html); [DeepChip ESNUG 501 Item 3](https://www.deepchip.com/items/0501-03.html)
- At the 2026 DVCon/DeepChip panel, Cadence (Paul Cunningham) said it will keep investing in Jasper CDC and lint but will work with Real Intent when customers want it. Synopsys would accept a third-party tool if a customer requests it. Siemens said its flows are open — [DeepChip ESNUG 600 Item 2](https://deepchip.com/items/0600-02.html)
- A RADAR SoC paper (arXiv) uses formal plus simulation, including Jasper apps, for verification — [arXiv 2404.15371](https://arxiv.org/pdf/2404.15371)

### Inferences
- The gaps between tools in practice come from setup ergonomics, noise level, mode handling and debug UI more than raw detection capability. All of them find the textbook bugs.

### Gaps
- No DVCon paper was found that directly benchmarks SpyGlass vs Questa vs Meridian vs Jasper on the same design.
- No 2024-2026 user reviews (DeepChip, Reddit, EDAboard) were retrieved within the time budget.
