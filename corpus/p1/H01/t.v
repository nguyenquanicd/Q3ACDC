// H01: hierarchical summary: one block synchronizes its input, the other does not
module good (input clk, input d, output reg q);
  reg s1;
  always @(posedge clk) begin s1 <= d; q <= s1; end
endmodule
module bad (input clk, input d, input e, output reg q);
  always @(posedge clk) q <= d & e;
endmodule
module t (input clk_a, input clk_b, input x, output qg, output qb);
  reg a, b;
  always @(posedge clk_a) begin a <= x; b <= ~x; end
  good u_good (.clk(clk_b), .d(a), .q(qg));
  bad  u_bad  (.clk(clk_b), .d(a), .e(b), .q(qb));
endmodule
