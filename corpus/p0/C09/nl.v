// C09: sources from two domains converge into stage 1
module t (clk_a, clk_b, clk_c, q);
  input clk_a, clk_b, clk_c;
  output q;
  wire fa_q, fa_n, fc_q, fc_n, x, s1_q;
  q3_inv ia (.A(fa_q), .Y(fa_n));
  q3_dff fa (.CK(clk_a), .D(fa_n), .Q(fa_q));
  q3_inv ic (.A(fc_q), .Y(fc_n));
  q3_dff fc (.CK(clk_c), .D(fc_n), .Q(fc_q));
  q3_or2 g (.A(fa_q), .B(fc_q), .Y(x));
  q3_dff s1 (.CK(clk_b), .D(x), .Q(s1_q));
  q3_dff s2 (.CK(clk_b), .D(s1_q), .Q(q));
endmodule
