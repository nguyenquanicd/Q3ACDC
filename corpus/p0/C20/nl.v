// C20: clock used as data
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  q3_dff f (.CK(clk_b), .D(clk_a), .Q(q));
endmodule
