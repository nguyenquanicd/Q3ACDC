set_clock_groups -asynchronous -group A -group B
set_min_delay 0.1 -from [get_cells a_q] -through [get_nets a_q] -to [get_cells a_p]
set_min_delay 0.1 -from [get_ports din_a] -to [get_cells a_q]
