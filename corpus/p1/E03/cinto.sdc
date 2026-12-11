set_clock_groups -asynchronous -group A -group B
set_false_path -to [get_cells bs1]
set_max_delay 3 -datapath_only -from [get_cells b_q] -to [get_cells as1]
