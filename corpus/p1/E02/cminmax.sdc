set_clock_groups -asynchronous -group A -group B
set_min_delay 0.1 -from [get_cells a_q] -to [get_cells a_p]
set_max_delay 4 -from [get_cells a_q] -to [get_cells a_p]
