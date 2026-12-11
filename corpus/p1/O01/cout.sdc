set_units -time ns
set_output_delay -clock A -max 2 [get_ports q_own]
set_output_delay -clock B 1.5 [get_ports {q_x q_mix q_sync}]
set_output_delay -clock A2 -add_delay 1 [get_ports q_div]
