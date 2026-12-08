// C28: three hierarchy levels and escaped identifiers kept verbatim
module m_a (clk, q);
  input clk;
  output q;
  wire n;
  q3_inv i0 (.A(q), .Y(n));
  q3_dff \src_reg[0]  (.CK(clk), .D(n), .Q(q));
endmodule

module m_c (clk, d, o);
  input clk, d;
  output o;
  wire s1_q;
  q3_dff s1 (.CK(clk), .D(d), .Q(s1_q));
  q3_dff s2 (.CK(clk), .D(s1_q), .Q(o));
endmodule

module m_b (clk, d, o);
  input clk, d;
  output o;
  m_c u_c (.clk(clk), .d(d), .o(o));
endmodule

module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  wire x;
  m_a u_a (.clk(clk_a), .q(x));
  m_b \u_b$1  (.clk(clk_b), .d(x), .o(q));
endmodule
