// R05: latch inferred in a combinational block
module t (input clk_a, input clk_b, input en, input d, output reg l);
  always @* if (en) l = d;
endmodule
