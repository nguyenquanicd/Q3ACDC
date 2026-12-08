// C33: blackbox output feeds a data cone (unknown domain)
module t (clk, q);
  input clk;
  output q;
  wire bo, d_q;
  bb_ip u_bb (.I(clk), .O(bo));
  q3_dff dst (.CK(clk), .D(bo), .Q(d_q));
  q3_and2 g (.A(d_q), .B(bo), .Y(q));
endmodule
