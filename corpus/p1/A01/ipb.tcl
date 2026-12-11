# IP abstraction for clock and reset domain crossing integration
# (Accellera CDC 1.0, Tcl format, clause 6)
# tool name q3acdc, tool version 0.2.0
# block analysis: 3 error(s), 2 warning(s), 4 info
accellera_cdc::set_module -name ipb
accellera_cdc::set_port -name clk_a \
    -direction input \
    -type clock
accellera_cdc::set_port -name clk_b \
    -direction input \
    -type clock
accellera_cdc::set_port -name rst_n \
    -direction input \
    -type async_reset \
    -polarity low \
    -associated_to_clocks clk_b
accellera_cdc::set_port -name d_sync \
    -direction input \
    -type data \
    -logic internal_sync \
    -associated_to_clocks clk_b \
    -associated_to_reset rst_n
accellera_cdc::set_port -name d_raw \
    -direction input \
    -type data \
    -associated_to_clocks clk_a
accellera_cdc::set_port -name bus \
    -direction input \
    -type data \
    -associated_to_clocks clk_b
accellera_cdc::set_port -name q_a \
    -direction output \
    -type data \
    -associated_from_clocks clk_a
accellera_cdc::set_port -name q_b \
    -direction output \
    -type data \
    -associated_from_clocks clk_b
