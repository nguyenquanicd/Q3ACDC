// C27: first stage is a latch
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  wire a_q, a_n, l_q;
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff src (.CK(clk_a), .D(a_n), .Q(a_q));
  q3_latch l (.G(clk_b), .D(a_q), .Q(l_q));
  q3_dff s2 (.CK(clk_b), .D(l_q), .Q(q));
endmodule
