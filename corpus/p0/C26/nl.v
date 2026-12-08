// C26: first stage is an enable flop
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  wire a_q, a_n, e_q, e_n, s1_q;
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff src (.CK(clk_a), .D(a_n), .Q(a_q));
  q3_inv ie (.A(e_q), .Y(e_n));
  q3_dff en (.CK(clk_b), .D(e_n), .Q(e_q));
  q3_dffe s1 (.CK(clk_b), .D(a_q), .E(e_q), .Q(s1_q));
  q3_dff s2 (.CK(clk_b), .D(s1_q), .Q(q));
endmodule
