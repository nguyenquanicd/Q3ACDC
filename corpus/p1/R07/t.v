// R07: req/ack handshake: data captured with an enable from the synchronized request
module t (input clk_a, input clk_b, input req_in, input [7:0] d, output reg [7:0] q, output ack);
  reg req, r1, r2, r3;
  reg [7:0] data;
  always @(posedge clk_a) begin req <= req_in; if (req_in) data <= d; end
  always @(posedge clk_b) begin r1 <= req; r2 <= r1; r3 <= r2; end
  wire take = r2 ^ r3;                 // toggle -> pulse
  always @(posedge clk_b) if (take) q <= data;
  reg a1, a2;                          // acknowledge back to clk_a
  always @(posedge clk_a) begin a1 <= r2; a2 <= a1; end
  assign ack = a2;
endmodule
