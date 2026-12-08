# C34: variables, foreach, expr and command substitution
set clks {clk_a clk_b}
set base 5
foreach c $clks {
  if {$c == "clk_a"} {
    set p [expr {$base * 2}]
  } else {
    set p [expr {$base + 2}]
  }
  create_clock -name $c -period $p [get_ports $c]
}
set_false_path -from [get_clocks clk_a] -to [get_clocks clk_b]
