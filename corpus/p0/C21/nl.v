// C21: sequential element whose clock pin is tied low
module t (q);
  output q;
  wire f_n;
  q3_inv i0 (.A(q), .Y(f_n));
  q3_dff f (.CK(1'b0), .D(f_n), .Q(q));
endmodule
