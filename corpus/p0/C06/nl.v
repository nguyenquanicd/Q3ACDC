// C06: combinational logic before the first stage
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  wire a1_q, a1_n, a2_q, a2_n, x, s1_q;
  q3_inv i1 (.A(a1_q), .Y(a1_n));
  q3_dff a1 (.CK(clk_a), .D(a1_n), .Q(a1_q));
  q3_inv i2 (.A(a2_q), .Y(a2_n));
  q3_dff a2 (.CK(clk_a), .D(a2_n), .Q(a2_q));
  q3_and2 g (.A(a1_q), .B(a2_q), .Y(x));
  q3_dff s1 (.CK(clk_b), .D(x), .Q(s1_q));
  q3_dff s2 (.CK(clk_b), .D(s1_q), .Q(q));
endmodule
