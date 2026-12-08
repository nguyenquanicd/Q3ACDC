// C22: clock not declared in any SDC
module t (clk, q);
  input clk;
  output q;
  wire f_n;
  q3_inv i0 (.A(q), .Y(f_n));
  q3_dff f (.CK(clk), .D(f_n), .Q(q));
endmodule
