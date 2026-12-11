set_clock_groups -asynchronous -group A -group B
set_false_path -from [get_cells bs1] -to [get_cells bs2]
