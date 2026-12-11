# SDC-V with output ports as endpoints by clock
set_false_path -from [get_clocks A] -to [get_ports q_mix]
set_false_path -to [get_clocks A2]
