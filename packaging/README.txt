Q3ACDC - clock and reset domain crossing (CDC/RDC) checker for ASIC designs

Contents
  bin/q3acdc         the checker
  bin/q3acdc-check   independent DRAT proof checker for the formal results
  docs/              specification (Q3ACDC_SPEC_P0.md) and results
  install.ps1 / install.sh

Install
  Windows:      powershell -ExecutionPolicy Bypass -File install.ps1
                (installs to %LOCALAPPDATA%\Programs\Q3ACDC and adds bin to
                your user PATH; -Prefix <dir> to choose, -NoPath to skip PATH,
                -Uninstall to remove)
  Linux, macOS: ./install.sh
                (installs to ~/.local; --prefix <dir> to choose,
                --uninstall to remove)
  Or run bin/q3acdc from this folder as it is.

Use
  q3acdc check <manifest> [--json <file>] [--html <file>] [--sarif <file>] [--threads <n>]
  q3acdc model <manifest> --out <file>     block model of a design for reuse
  q3acdc abstract <manifest> [--out <f>]   Accellera CDC 1.0 Tcl abstraction of the top
  q3acdc sva <ip.tcl> [--out <f.sv>]       closed-box CDC assertions (Accellera CDC 1.0 clause 8)
  q3acdc ipxact <ip.tcl> [--out <f.xml>]   IP-XACT 1685-2022 + clause 7 extensions (draft namespace)
  q3acdc cone <manifest> --to <cell>      fanin cone of a destination (JSON)
  q3acdc templates [--out <dir>]          prove the synchronizer templates (CNF + DRAT for q3acdc-check)

GUI (separate build, GPUI): cargo build --release --manifest-path crates/q3acdc-gui/Cargo.toml
  q3acdc-gui <manifest.q3acdc | report.json> [--waivers <file>]
  q3acdc rules                             the rule catalog
  q3acdc version

  A manifest lists the design files, for example:
    q3acdc 1
    top "chip_top"
    rtl "rtl/top.sv"
    netlist "gates.v"
    liberty "cells.lib"
    sdc "constraints.sdc"
    accellera "ip/ip_cdc.tcl"     (an IP given by its Accellera CDC abstraction)

  Exit code: 0 no violation, 1 violations found, 2 input error, 3 internal error.
