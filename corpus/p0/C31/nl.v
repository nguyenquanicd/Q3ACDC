// C31: flop without load is kept and reported
module t (clk, q);
  input clk;
  output q;
  wire f_n;
  q3_inv i0 (.A(q), .Y(f_n));
  q3_dff f (.CK(clk), .D(f_n), .Q(q));
  q3_dff f2 (.CK(clk), .D(q), .Q());
endmodule
