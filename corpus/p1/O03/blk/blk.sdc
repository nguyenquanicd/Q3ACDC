create_clock -name A -period 10 [get_ports clk_a]
create_clock -name B -period 7 [get_ports clk_b]
set_clock_groups -asynchronous -group A -group B
set_input_delay -clock A 1 [get_ports din_a]
set_input_delay -clock B 1 [get_ports din_b]
set_output_delay -clock A 2 [get_ports q_a]
q3_cdc_output_domain -clock B [get_ports q_b]
