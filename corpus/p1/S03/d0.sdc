create_clock -name clk_a -period 10 [get_ports clk_a]
create_clock -name clk_b -period 7  [get_ports clk_b]
set_input_delay -clock clk_a 1 [get_ports {d[0] d[1]}]
