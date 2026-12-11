set_clock_groups -asynchronous -group A -group B
set_multicycle_path 2 -from [get_clocks A] -to [get_clocks B]
