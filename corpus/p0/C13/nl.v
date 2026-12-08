// C13: Liberty cell declared with q3_cdc_sync_cell
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  wire a_q, a_n;
  q3_inv i0 (.A(a_q), .Y(a_n));
  q3_dff src (.CK(clk_a), .D(a_n), .Q(a_q));
  SYNC2X1 u_sync (.CK(clk_b), .D(a_q), .Q(q));
endmodule
