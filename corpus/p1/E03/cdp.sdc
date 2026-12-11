set_clock_groups -asynchronous -group A -group B
set_max_delay 2 -datapath_only -through [get_nets as1] -to [get_cells as2]
