#!/bin/sh
# Simulate ipc_sva.sv bound to ipc with Verilator, print first failure of each
# assertion as "<time> <assertion>".  usage: sh sim.sh tb_ok|tb_bad [workdir]
set -e
here=$(cd "$(dirname "$0")" && pwd)
tb=${1:-tb_ok}
work=${2:-${TMPDIR:-/tmp}/q3acdc_a03_$tb}
rm -rf "$work"; mkdir -p "$work"
verilator --binary --timing --assert -Wno-fatal -O2 -CFLAGS -O2 --top-module tb \
    -Mdir "$work" "$here/$tb.sv" "$here/ipc.v" "$here/ipc_sva.sv" -o sim >"$work/build.log" 2>&1 \
    || { tail -20 "$work/build.log"; exit 1; }
"$work/sim" +verilator+error+limit+1000 2>&1 \
    | sed -n 's/^\[\([0-9]*\)\].*u_ipc_acc_sva\.\(a_[A-Za-z0-9_]*\).*/\1 \2/p' \
    | awk '!seen[$2]++'
