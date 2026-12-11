set_clock_groups -asynchronous -group A -group B
set_false_path -through [get_nets as2] -to [get_ports qa]
set_max_delay 3 -from [get_cells b_p] -to [get_cells as1]
