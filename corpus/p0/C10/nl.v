// C10: one source synchronized twice in the same destination domain
module t (clk_a, clk_b, q, r);
  input clk_a, clk_b;
  output q, r;
  wire a_q, a_n, s1_q, t1_q;
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff src (.CK(clk_a), .D(a_n), .Q(a_q));
  q3_dff s1 (.CK(clk_b), .D(a_q), .Q(s1_q));
  q3_dff s2 (.CK(clk_b), .D(s1_q), .Q(q));
  q3_dff t1 (.CK(clk_b), .D(a_q), .Q(t1_q));
  q3_dff t2 (.CK(clk_b), .D(t1_q), .Q(r));
endmodule
