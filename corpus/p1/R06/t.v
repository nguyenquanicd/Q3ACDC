// R06: syntax error
module t (input clk_a, input clk_b, output q);
  assign q = clk_a & ;
endmodule
