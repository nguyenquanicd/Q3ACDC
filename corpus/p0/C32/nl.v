// C32: two asynchronous reset sources
module t (clk, rst_a_n, rst_b_n, q1, q2);
  input clk, rst_a_n, rst_b_n;
  output q1, q2;
  wire n1, n2, r2;
  q3_inv i1 (.A(q1), .Y(n1));
  q3_dffr f1 (.CK(clk), .D(n1), .RN(rst_a_n), .Q(q1));
  q3_inv i2 (.A(q2), .Y(n2));
  q3_buf rb (.A(rst_b_n), .Y(r2));
  q3_dffr f2 (.CK(clk), .D(n2), .RN(r2), .Q(q2));
endmodule
