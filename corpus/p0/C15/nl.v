// C15: set_clock_groups -asynchronous between generated clocks of one root
module t (clk_a, q);
  input clk_a;
  output q;
  wire d1_q, d1_n, d2_q, d2_n, a_q, a_n, x_q;
  q3_inv i1 (.A(d1_q), .Y(d1_n));
  q3_dff d1 (.CK(clk_a), .D(d1_n), .Q(d1_q));
  q3_inv i2 (.A(d2_q), .Y(d2_n));
  q3_dff d2 (.CK(clk_a), .D(d2_n), .Q(d2_q));
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff src (.CK(d1_q), .D(a_n), .Q(a_q));
  q3_dff dst (.CK(d2_q), .D(a_q), .Q(x_q));
  q3_xor2 g (.A(x_q), .B(a_q), .Y(q));
endmodule
