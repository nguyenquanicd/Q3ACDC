create_clock -name A -period 10 [get_ports clk_a]
create_clock -name B -period 7 [get_ports clk_b]
create_clock -name C -period 5 [get_ports clk_c]
set_clock_groups -asynchronous -group A -group B -group C
set_input_delay 1 -clock A [get_ports {d rst_n}]
