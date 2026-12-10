// A12 (issue A2): data-hold capture whose enable is a synchronized request
// ANDed with a decode of a held source-domain register: accepted, sel_a is held by the same handshake
module t(input wire clk_a, input wire clk_b, input wire rst_n, input wire [3:0] d_in, input wire go, input wire rdy,
         input wire clk_c, output logic [3:0] q);
  logic req_a; logic [3:0] data_a; logic [3:0] sel_a;
  always_ff @(posedge clk_a or negedge rst_n)
    if (!rst_n) begin req_a <= 1'b0; data_a <= '0; sel_a <= '0; end
    else if (go) begin req_a <= ~req_a; data_a <= d_in; sel_a <= d_in; end
  logic [3:0] sel_c;
  always_ff @(posedge clk_c) sel_c <= d_in;
  logic s1, s2, s3, ack_b, loc_b;
  always_ff @(posedge clk_b or negedge rst_n)
    if (!rst_n) begin s1 <= 0; s2 <= 0; s3 <= 0; loc_b <= 0; end
    else begin s1 <= req_a; s2 <= s1; s3 <= s2; loc_b <= ~loc_b; end
  wire en = s2 & (sel_a == 4'd3);
  always_ff @(posedge clk_b or negedge rst_n)
    if (!rst_n) begin q <= '0; ack_b <= 0; end
    else if (en) begin q <= data_a; ack_b <= s2; end
endmodule
