set_max_delay 7 -datapath_only -from [get_clocks A] -to [get_clocks B]
set_max_delay 7 -datapath_only -from [get_clocks B] -to [get_clocks A]
set_false_path -from [get_cells hd_a*] -to [get_cells hq*]
