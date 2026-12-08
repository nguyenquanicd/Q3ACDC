# Hand-written abstraction of a closed-box IP with RDC handling (clause 5)
accellera_cdc::set_module -name ipr
accellera_cdc::set_port -name clk -direction input -type clock
accellera_cdc::set_port -name rst1_n -direction input -type async_reset -polarity low -associated_to_clocks clk
# scenario 1: internal synchronizer
accellera_cdc::set_port -name d2 -direction input -type data -associated_to_clocks clk -associated_to_reset rst1_n -logic internal_sync
# no RDC handling
accellera_cdc::set_port -name d0 -direction input -type data -associated_to_clocks clk -associated_to_reset rst1_n
# scenario 4: interface RDC control
accellera_cdc::set_port -name rq -direction input -type rdc_control -blocking_polarity 0 -polarity low -associated_to_clocks clk -associated_to_reset rst1_n
accellera_cdc::set_port -name d1 -direction input -type data -associated_to_clocks clk -associated_to_reset rst1_n -rdc_control rq
