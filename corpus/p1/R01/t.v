// R01: RTL 2FF synchronizer with async resets
module t (input clk_a, input clk_b, input rst_n, output q);
  reg src, s1, s2;
  always @(posedge clk_a or negedge rst_n)
    if (!rst_n) src <= 1'b0; else src <= ~src;
  always @(posedge clk_b or negedge rst_n)
    if (!rst_n) begin s1 <= 1'b0; s2 <= 1'b0; end
    else begin s1 <= src; s2 <= s1; end
  assign q = s2;
endmodule
