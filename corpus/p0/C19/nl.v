// C19: clock gated by a plain AND gate (derived clock)
module t (clk_a, en, q);
  input clk_a, en;
  output q;
  wire gclk, f_n;
  q3_and2 g (.A(clk_a), .B(en), .Y(gclk));
  q3_inv i0 (.A(q), .Y(f_n));
  q3_dff f (.CK(gclk), .D(f_n), .Q(q));
endmodule
