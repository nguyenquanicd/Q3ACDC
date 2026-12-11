# E08: a realistic constraint set for the FIFO + handshake design.
# Clock groups for everything A <-> B ...
set_clock_groups -asynchronous -group [get_clocks A] -group [get_clocks B]
# ... but the gray pointers need a skew bound, so they are written as
# -datapath_only max delays (overridden by the clock groups above: SDC-V04)
set_max_delay 7 -datapath_only -from [get_cells wgray*] -to [get_cells wq1*]
set_max_delay 7 -datapath_only -from [get_cells rgray*] -to [get_cells rq1*]
# handshake data: false path (no skew bound: SDC-V04)
set_false_path -from [get_cells hd_a*] -to [get_cells hq*]
# a false path into the synchronizer chain (SDC-V03)
set_false_path -from [get_cells rs1] -to [get_cells rs2]
# a stale exception (SDC-V06)
set_false_path -from [get_ports go] -to [get_ports full]
# a slow FIFO read register (SDC-V02)
set_multicycle_path 2 -from [get_cells rbin*] -to [get_cells q*]
