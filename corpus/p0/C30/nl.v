// C30: combinational loop
module t (q);
  output q;
  wire n1;
  q3_inv i1 (.A(q), .Y(n1));
  q3_inv i2 (.A(n1), .Y(q));
endmodule
