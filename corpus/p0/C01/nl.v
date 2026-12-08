// C01: single clock, pipeline, no crossing
module t (clk, q);
  input clk;
  output q;
  wire a_q, a_n;
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff a (.CK(clk), .D(a_n), .Q(a_q));
  q3_dff b (.CK(clk), .D(a_q), .Q(q));
endmodule
