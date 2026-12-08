// R12: netlist MCP with a recirculation mux (D = sel ? src : Q) and a synchronized select
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  wire src_q, src_n, c_q, c_n, s1_q, s2_q, m_d;
  q3_inv i0 (.A(src_q), .Y(src_n));
  q3_dff src (.CK(clk_a), .D(src_n), .Q(src_q));
  q3_inv i1 (.A(c_q), .Y(c_n));
  q3_dff ctl (.CK(clk_a), .D(c_n), .Q(c_q));
  q3_dff s1 (.CK(clk_b), .D(c_q), .Q(s1_q));
  q3_dff s2 (.CK(clk_b), .D(s1_q), .Q(s2_q));
  q3_mux2 m (.A(q), .B(src_q), .S(s2_q), .Y(m_d));
  q3_dff cap (.CK(clk_b), .D(m_d), .Q(q));
endmodule
