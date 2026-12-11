set_clock_groups -asynchronous -group A -group B
set_false_path -from [get_ports din_b] -to [get_cells b_q]
