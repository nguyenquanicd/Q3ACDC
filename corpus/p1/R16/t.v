// R16: gray pointer with a multi-bit jump guarded by a reachable but deep counter
// value (c counts 0..199, the jump fires at 40): too deep for BMC at the default
// depth; PDR finds the counterexample.
module t (input clk_a, input clk_b, input rst_n, input inc, output reg [3:0] q2);
  reg [3:0] bin, gray, q1;
  reg [7:0] c;
  wire [3:0] bn = bin + inc;
  always @(posedge clk_a or negedge rst_n)
    if (!rst_n) begin bin <= 4'd0; gray <= 4'd0; c <= 8'd0; end
    else begin
      bin <= bn;
      c <= (c == 8'd199) ? 8'd0 : c + 8'd1;
      gray <= (c == 8'd40) ? ~gray : bn ^ (bn >> 1);
    end
  always @(posedge clk_b) begin q1 <= gray; q2 <= q1; end
endmodule
