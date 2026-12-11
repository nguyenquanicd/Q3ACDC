# IP abstraction for clock and reset domain crossing integration
# (Accellera CDC 1.0, Tcl format, clause 6)
# tool name q3acdc, tool version 0.3.0
# block analysis: 0 error(s), 0 warning(s), 2 info
accellera_cdc::set_module -name blk
accellera_cdc::set_port -name clk_a \
    -direction input \
    -type clock
accellera_cdc::set_port -name clk_b \
    -direction input \
    -type clock
accellera_cdc::set_port -name din_a \
    -direction input \
    -type data \
    -associated_from_clocks clk_a \
    -associated_to_clocks clk_a
accellera_cdc::set_port -name din_b \
    -direction input \
    -type data \
    -associated_from_clocks clk_b \
    -associated_to_clocks clk_b
accellera_cdc::set_port -name q_a \
    -direction output \
    -type data \
    -associated_from_clocks clk_a \
    -associated_to_clocks clk_a
accellera_cdc::set_port -name q_b \
    -direction output \
    -type data \
    -associated_from_clocks clk_b \
    -associated_to_clocks clk_b
