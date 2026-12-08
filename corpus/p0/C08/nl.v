// C08: inverter between stage 1 and stage 2
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  wire a_q, a_n, s1_q, s1_n;
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff src (.CK(clk_a), .D(a_n), .Q(a_q));
  q3_dff s1 (.CK(clk_b), .D(a_q), .Q(s1_q));
  q3_inv iv (.A(s1_q), .Y(s1_n));
  q3_dff s2 (.CK(clk_b), .D(s1_n), .Q(q));
endmodule
