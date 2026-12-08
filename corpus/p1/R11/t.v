// R11: single source gated by a destination-domain enable is glitch-free; two mixed sources are not
module t (input clk_a, input clk_b, input en_b, input a_in, input b_in, output y1, output y2);
  reg a, b, g1, g2, m1, m2;
  always @(posedge clk_a) begin a <= a_in; b <= b_in; end
  always @(posedge clk_b) begin g1 <= a & en_b; g2 <= g1; m1 <= a | b; m2 <= m1; end
  assign y1 = g2;
  assign y2 = m2;
endmodule
