// C14: generated clock /2 from the same root: no crossing, CLK-I02
module t (clk_a, q);
  input clk_a;
  output q;
  wire a_q, a_n, div_q, div_n;
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff src (.CK(clk_a), .D(a_n), .Q(a_q));
  q3_inv idv (.A(div_q), .Y(div_n));
  q3_dff div (.CK(clk_a), .D(div_n), .Q(div_q));
  q3_dff dst (.CK(div_q), .D(a_q), .Q(q));
endmodule
