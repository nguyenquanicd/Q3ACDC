// C12: library synchronizer primitive q3_syncn
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  wire a_q, a_n;
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff src (.CK(clk_a), .D(a_n), .Q(a_q));
  q3_syncn #(.N(2)) sync (.CK(clk_b), .D(a_q), .Q(q));
endmodule
