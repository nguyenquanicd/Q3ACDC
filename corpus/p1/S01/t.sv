// S01: SDC written with a Tcl proc (issue S1). def_default uses upvar #0 and
// info exists to give T_CLK and N_SYNC default values; the clock must be
// created with period 10 and the `error` branch must not be taken.
module t (input clk, output y);
  reg [1:0] c;
  always @(posedge clk) c <= c + 2'd1;
  assign y = c[1];
endmodule
