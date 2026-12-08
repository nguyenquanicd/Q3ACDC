create_clock -name clk_a -period 10 [get_ports clk_a]
create_generated_clock -name g1 -source [get_ports clk_a] -divide_by 2 [get_pins d1/Q]
create_generated_clock -name g2 -source [get_ports clk_a] -divide_by 4 [get_pins d2/Q]
set_clock_groups -asynchronous -group {g1} -group {g2}
