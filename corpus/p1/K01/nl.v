// K01: one crossing source reconverges through (x & e) | (x & f) in front of
// a 2FF synchronizer; e, f are destination-domain flops. No static hazard:
// proven by the combinational SAT check (verdict SAFE_COMB).
module t (clk_a, clk_b, q);
  input clk_a, clk_b;
  output q;
  wire x, xn, e, en, f, fn, p, r, y, s1_q;
  q3_inv ix (.A(x), .Y(xn));
  q3_dff fx (.CK(clk_a), .D(xn), .Q(x));
  q3_inv ie (.A(e), .Y(en));
  q3_dff fe (.CK(clk_b), .D(en), .Q(e));
  q3_xor2 gf (.A(e), .B(f), .Y(fn));
  q3_dff ff (.CK(clk_b), .D(fn), .Q(f));
  q3_and2 g1 (.A(x), .B(e), .Y(p));
  q3_and2 g2 (.A(x), .B(f), .Y(r));
  q3_or2 g3 (.A(p), .B(r), .Y(y));
  q3_dff s1 (.CK(clk_b), .D(y), .Q(s1_q));
  q3_dff s2 (.CK(clk_b), .D(s1_q), .Q(q));
endmodule
