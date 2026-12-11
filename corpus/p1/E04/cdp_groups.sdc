set_clock_groups -asynchronous -group A -group B
set_max_delay 7 -datapath_only -from [get_clocks A] -to [get_clocks B]
set_max_delay 7 -datapath_only -from [get_clocks B] -to [get_clocks A]
