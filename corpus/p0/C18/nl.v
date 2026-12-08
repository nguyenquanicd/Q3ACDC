// C18: clock mux without case analysis: two clocks on one flop
module t (clk_a, clk_b, sel, q);
  input clk_a, clk_b, sel;
  output q;
  wire mclk, f_n;
  q3_clkmux2 m (.A(clk_a), .B(clk_b), .S(sel), .Y(mclk));
  q3_inv i0 (.A(q), .Y(f_n));
  q3_dff f (.CK(mclk), .D(f_n), .Q(q));
endmodule
