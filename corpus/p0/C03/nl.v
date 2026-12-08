// C03: crossing without synchronizer
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  wire a_q, a_n, d_q;
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff src (.CK(clk_a), .D(a_n), .Q(a_q));
  q3_dff dst (.CK(clk_b), .D(a_q), .Q(d_q));
  q3_and2 g (.A(d_q), .B(a_q), .Y(q));
endmodule
