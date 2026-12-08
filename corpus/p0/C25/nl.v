// C25: quasi-static configuration register
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  wire cfg_q, cfg_n;
  q3_inv i0 (.A(cfg_q), .Y(cfg_n));
  q3_dff cfg (.CK(clk_a), .D(cfg_n), .Q(cfg_q));
  q3_dff dst (.CK(clk_b), .D(cfg_q), .Q(q));
endmodule
