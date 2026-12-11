set_clock_groups -asynchronous -group A -group B
set_false_path -from [get_cells nothing*] -to [get_cells a_p]
