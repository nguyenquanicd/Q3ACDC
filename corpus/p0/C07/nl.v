// C07: first stage output has an extra load
module t (clk_a, clk_b, q, q2);
  input clk_a, clk_b;
  output q, q2;
  wire a_q, a_n, s1_q;
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff src (.CK(clk_a), .D(a_n), .Q(a_q));
  q3_dff s1 (.CK(clk_b), .D(a_q), .Q(s1_q));
  q3_dff s2 (.CK(clk_b), .D(s1_q), .Q(q));
  q3_buf b0 (.A(s1_q), .Y(q2));
endmodule
