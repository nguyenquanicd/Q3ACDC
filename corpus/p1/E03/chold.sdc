set_clock_groups -asynchronous -group A -group B
set_multicycle_path 1 -hold -from [get_cells bs1] -to [get_cells bs2]
set_min_delay 0 -from [get_cells bs1] -to [get_cells bs2]
