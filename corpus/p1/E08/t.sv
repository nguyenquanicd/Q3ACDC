// E04/E08 (plan 0.4 A3/A4): asynchronous FIFO with gray-coded pointers
// (as A13) and a 2-phase request/acknowledge handshake carrying a 4-bit bus
module t(input wire clk_a, input wire clk_b, input wire rst_n,
         input wire we, input wire [3:0] wd, output wire full,
         input wire re, output logic [3:0] q, output wire empty,
         input wire go, input wire [3:0] hin, output logic [3:0] hq);
  logic [3:0] mem [0:3];
  // FIFO write side (clk_a)
  logic [2:0] wbin, wgray, rq1, rq2;
  wire  [2:0] wbin_next = wbin + {2'b00, we & ~full};
  always_ff @(posedge clk_a or negedge rst_n)
    if (!rst_n) begin wbin <= '0; wgray <= '0; end
    else begin wbin <= wbin_next; wgray <= (wbin_next >> 1) ^ wbin_next; end
  always_ff @(posedge clk_a) if (we & ~full) mem[wbin[1:0]] <= wd;
  always_ff @(posedge clk_a or negedge rst_n)
    if (!rst_n) begin rq1 <= '0; rq2 <= '0; end
    else begin rq1 <= rgray; rq2 <= rq1; end
  assign full = (wgray == {~rq2[2:1], rq2[0]});
  // FIFO read side (clk_b)
  logic [2:0] rbin, rgray, wq1, wq2;
  wire  [2:0] rbin_next = rbin + {2'b00, re & ~empty};
  always_ff @(posedge clk_b or negedge rst_n)
    if (!rst_n) begin rbin <= '0; rgray <= '0; end
    else begin rbin <= rbin_next; rgray <= (rbin_next >> 1) ^ rbin_next; end
  always_ff @(posedge clk_b or negedge rst_n)
    if (!rst_n) begin wq1 <= '0; wq2 <= '0; end
    else begin wq1 <= wgray; wq2 <= wq1; end
  assign empty = (rgray == wq2);
  always_ff @(posedge clk_b) q <= mem[rbin[1:0]];
  // handshake: request side (clk_a)
  logic req_a, as1, as2;
  logic [3:0] hd_a;
  always_ff @(posedge clk_a or negedge rst_n)
    if (!rst_n) begin req_a <= 1'b0; hd_a <= '0; as1 <= 1'b0; as2 <= 1'b0; end
    else begin
      as1 <= ack_b; as2 <= as1;
      if (go && (req_a == as2)) begin req_a <= ~req_a; hd_a <= hin; end
    end
  // handshake: capture side (clk_b)
  logic rs1, rs2, ack_b;
  always_ff @(posedge clk_b or negedge rst_n)
    if (!rst_n) begin rs1 <= 1'b0; rs2 <= 1'b0; ack_b <= 1'b0; hq <= '0; end
    else begin
      rs1 <= req_a; rs2 <= rs1;
      if (rs2 != ack_b) begin hq <= hd_a; ack_b <= rs2; end
    end
endmodule
