create_clock -name A -period 10 [get_ports clk_a]
create_clock -name B -period 7 [get_ports clk_b]
set_input_delay -clock A 1 [get_ports {go din}]
set_clock_groups -asynchronous -group A -group B
