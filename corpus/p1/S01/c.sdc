proc def_default {name value} {
  upvar #0 $name var
  if {![info exists var]} {
    set var $value
  }
}
def_default T_CLK  10.0
def_default N_SYNC 2
create_clock -name clk -period $T_CLK [get_ports clk]
if {$N_SYNC < 2} { error "N_SYNC must be 2 or more" }
