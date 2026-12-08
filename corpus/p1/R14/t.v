// R14: reset binary counter synchronized bit-by-bit: several bits change at once (formal counterexample)
module t (input clk_a, input clk_b, input rst_n, input inc, output reg [2:0] q2);
  reg [2:0] cnt, q1;
  always @(posedge clk_a or negedge rst_n)
    if (!rst_n) cnt <= 3'd0; else cnt <= cnt + inc;
  always @(posedge clk_b) begin q1 <= cnt; q2 <= q1; end
endmodule
