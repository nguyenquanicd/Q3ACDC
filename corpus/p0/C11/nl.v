// C11: 8-bit bus through 2FF synchronizers (one group)
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output [7:0] q;
  wire [7:0] a_q, a_n, s1_q;
  q3_inv i0 [7:0] (.A(a_q), .Y(a_n));
  q3_dff src [7:0] (.CK(clk_a), .D(a_n), .Q(a_q));
  q3_dff s1 [7:0] (.CK(clk_b), .D(a_q), .Q(s1_q));
  q3_dff s2 [7:0] (.CK(clk_b), .D(s1_q), .Q(q));
endmodule
