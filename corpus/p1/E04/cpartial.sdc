set_max_delay 7 -datapath_only -from [get_cells wgray*] -to [get_cells wq1*]
set_max_delay 7 -datapath_only -from [get_clocks B] -to [get_clocks A]
