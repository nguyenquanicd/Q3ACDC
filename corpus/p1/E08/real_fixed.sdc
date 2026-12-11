# E08 (fixed): no clock groups; every crossing has a -datapath_only max delay
# (gray pointers and the handshake bus bounded); no exception inside a synchronizer.
set_max_delay 7 -datapath_only -from [get_clocks A] -to [get_clocks B]
set_max_delay 7 -datapath_only -from [get_clocks B] -to [get_clocks A]
