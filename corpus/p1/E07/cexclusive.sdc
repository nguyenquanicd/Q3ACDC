set_clock_groups -logically_exclusive -group A -group B
set_false_path -from [get_clocks A] -to [get_clocks B]
set_false_path -from [get_clocks B] -to [get_clocks A]
