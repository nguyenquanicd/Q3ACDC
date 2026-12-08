// X02: MTBF ranking: a 2-stage synchronizer at 3.3 GHz falls below 1e6 years, a slow one does not
module t (clk_a, clk_b, clk_c, q, r);
  input clk_a, clk_b, clk_c;
  output q, r;
  wire a_q, a_n, s1_q, t1_q;
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff src (.CK(clk_a), .D(a_n), .Q(a_q));
  q3_dff s1 (.CK(clk_b), .D(a_q), .Q(s1_q));
  q3_dff s2 (.CK(clk_b), .D(s1_q), .Q(q));
  q3_dff t1 (.CK(clk_c), .D(a_q), .Q(t1_q));
  q3_dff t2 (.CK(clk_c), .D(t1_q), .Q(r));
endmodule
