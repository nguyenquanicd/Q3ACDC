q3_cdc_output_domain -clock A [get_ports q_a]
set_output_delay -clock A 1 [get_ports q_b]
q3_cdc_output_domain -clock B [get_ports q_b]
