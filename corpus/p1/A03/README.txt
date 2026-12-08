p1/A03: simulation check of the closed-box SVA (Accellera CDC 1.0 clause 8)

ipc.tcl      abstraction of the closed box ipc (every SVA kind)
ipc.v        the closed box (ports only)
ipc_sva.sv   q3acdc sva ipc.tcl  (the test sva_matches_the_simulated_file keeps it current)
tb_ok.sv     stimulus that meets every attribute: no assertion may fail
tb_bad.sv    one violation per assertion kind
expected_bad.txt  first failure time (ns) and assertion of tb_bad.sv

Run (needs Verilator 5; not part of cargo test):
  sh corpus/p1/A03/sim.sh tb_ok    -> 0 failures
  sh corpus/p1/A03/sim.sh tb_bad   -> the list in expected_bad.txt

Checked 2026-12-08 with Verilator 5.050 (MSYS2 UCRT64, GCC 16.2):
tb_ok 0 failures, tb_bad exactly expected_bad.txt. On that MSYS2 toolchain
the C++ model must be built at -O2: GCC 16.2 at -Os references a
std::string move constructor its libstdc++ does not export, and the
compiler needs TMP set to a writable folder.
