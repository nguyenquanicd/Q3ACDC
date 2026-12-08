// C04: 3FF synchronizer, min_sync_stages 3
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  wire a_q, a_n, s1_q, s2_q;
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff src (.CK(clk_a), .D(a_n), .Q(a_q));
  q3_dff s1 (.CK(clk_b), .D(a_q), .Q(s1_q));
  q3_dff s2 (.CK(clk_b), .D(s1_q), .Q(s2_q));
  q3_dff s3 (.CK(clk_b), .D(s2_q), .Q(q));
endmodule
