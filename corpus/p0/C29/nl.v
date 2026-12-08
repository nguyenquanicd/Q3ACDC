// C29: net with two drivers
module t (a, b, w);
  input a, b;
  output w;
  q3_buf b0 (.A(a), .Y(w));
  q3_buf b1 (.A(b), .Y(w));
endmodule
