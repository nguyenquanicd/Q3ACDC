// C23: input port without a declared domain (asynchronous by default)
module t (clk_b, din, q);
  input clk_b, din;
  output q;
  wire d_q;
  q3_dff dst (.CK(clk_b), .D(din), .Q(d_q));
  q3_and2 g (.A(d_q), .B(din), .Y(q));
endmodule
