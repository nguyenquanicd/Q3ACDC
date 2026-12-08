create_clock -name ca -period 10 [get_ports ca]
create_clock -name cb -period 7 [get_ports cb]
set_input_delay -clock ca 1 [get_ports x]
