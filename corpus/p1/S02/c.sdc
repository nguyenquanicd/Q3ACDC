# Production-style constraints: every clock and input delay comes from
# collections, filters and loops; times are in picoseconds.
set_units -time ps -capacitance pF

array set CLK_PERIOD {clk_core 2500 clk_io 8000}
set INPUT_DELAY_PCT 30

proc clock_of_port {port} {
  # clk_core -> core
  if {![regexp {^clk_(\w+)$} $port -> base]} {
    error "not a clock port: $port"
  }
  return $base
}

proc domain_of_input {port} {
  switch -glob -- $port {
    din* -
    data* { return core }
    cfg_* { return io }
    default { return "" }
  }
}

# clocks: one per clk_* input port
foreach_in_collection p [get_ports -filter {direction == in && name =~ clk_*}] {
  set pn [get_object_name $p]
  create_clock -name [clock_of_port $pn] -period $CLK_PERIOD($pn) $p
}
if {[sizeof_collection [all_clocks]] != 2} {
  error "expected two clocks"
}
set_clock_groups -asynchronous -group [get_clocks core] -group [get_clocks io]

# input delays: every data input but the reset
set inputs [remove_from_collection [all_inputs -no_clocks] [get_ports rst_n]]
set n_delays 0
foreach_in_collection p $inputs {
  set pn [get_object_name $p]
  set clk [domain_of_input $pn]
  if {[string equal $clk ""]} { continue }
  set per [get_attribute [get_clocks $clk] period]
  set_input_delay -clock $clk [expr {$per * $INPUT_DELAY_PCT / 100.0}] $p
  incr n_delays
}

# checks written the way flows write them
if {[catch {clock_of_port rst_n} msg]} {
  set bad_port_msg $msg
}
set sync_cells [get_cells -hierarchical -filter {ref_name == sync2 && is_hierarchical}]
set n_sync [sizeof_collection $sync_cells]
set io_regs [all_registers -clock io -edge_triggered]
set core_regs [all_registers -clock core]
for {set i 0} {$i < [sizeof_collection $core_regs]} {incr i} {
  lappend core_names [lindex [get_object_name $core_regs] $i]
}
set summary [format "%d delays, %d sync, %d io / %d core registers" \
  $n_delays $n_sync [sizeof_collection $io_regs] [llength $core_names]]
if {$n_delays != 3 || $n_sync != 1 || [sizeof_collection $io_regs] != 4} {
  error "unexpected design: $summary"
}
set first_stage [get_cells u_sync/m]
set clock_pin [get_pins -of_objects $first_stage -filter {is_clock_pin}]
if {![string equal [get_object_name $clock_pin] u_sync/m/CK] ||
    [sizeof_collection [get_nets -of_objects [get_pins -of_objects $first_stage]]] != 3} {
  error "unexpected synchronizer pins"
}

# the configuration input is static in functional mode
set_case_analysis falling [get_ports cfg_mode]
