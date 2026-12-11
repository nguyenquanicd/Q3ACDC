set_clock_groups -asynchronous -group A -group B
set_multicycle_path 2 -setup -from [get_cells a_q] -to [get_cells a_p]
