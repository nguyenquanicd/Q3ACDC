create_clock -name B -period 7 [get_ports clk_b]
create_clock -name C -period 5 [get_ports clk_c]
set_clock_groups -asynchronous -group B -group C
set_input_delay 1 -clock B [get_ports {din raw ft_in rst_n}]
