create_clock -name A -period 10 [get_ports clk_a]
create_clock -name B -period 7 [get_ports clk_b]
set_input_delay -clock A 1 [get_ports {we wd go hin}]
set_input_delay -clock B 1 [get_ports re]
