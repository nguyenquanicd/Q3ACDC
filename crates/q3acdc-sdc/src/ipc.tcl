accellera_cdc::set_module -name ipc
accellera_cdc::set_port -name clk -direction input -type clock
accellera_cdc::set_port -name rst_n -direction input -type async_reset -polarity low -associated_to_clocks clk
accellera_cdc::set_port -name rst2_n -direction input -type async_reset -polarity low -associated_to_clocks clk
accellera_cdc::set_port -name s -direction input -type data -associated_to_clocks clk -associated_to_reset rst_n -logic internal_sync
accellera_cdc::set_port -name {g[3:0]} -direction input -type data -associated_to_clocks clk -logic internal_sync -hamming1 true
accellera_cdc::set_port -name en -direction input -type cdc_control -polarity high -logic internal_sync \
    -associated_to_clocks clk -associated_inputs d -cdc_control_setup 2 -cdc_control_hold 1
accellera_cdc::set_port -name {d[7:0]} -direction input -type data -associated_to_clocks clk -cdc_control en
accellera_cdc::set_port -name mode -direction input -constant 1
accellera_cdc::set_port -name st -direction input -type data -cdc_static clk
accellera_cdc::set_reset_assertion_sequence -name seq -assert_sequence {rst2_n rst_n}
