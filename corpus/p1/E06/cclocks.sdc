create_clock -name C -period 4
set_clock_groups -asynchronous -group A -group B
set_false_path -from [get_clocks C] -to [get_clocks A]
