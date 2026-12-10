// A13 (issue A3): the same FIFO with a binary write pointer synchronized bit by bit: not a FIFO
module t(input wire clk_a, input wire clk_b, input wire rst_n,
         input wire we, input wire [3:0] wd, output wire full,
         input wire re, output logic [3:0] q, output wire empty);
  logic [3:0] mem [0:3];
  // write side (clk_a)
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
  // read side (clk_b)
  logic [2:0] rbin, rgray, wq1, wq2;
  wire  [2:0] rbin_next = rbin + {2'b00, re & ~empty};
  always_ff @(posedge clk_b or negedge rst_n)
    if (!rst_n) begin rbin <= '0; rgray <= '0; end
    else begin rbin <= rbin_next; rgray <= (rbin_next >> 1) ^ rbin_next; end
  always_ff @(posedge clk_b or negedge rst_n)
    if (!rst_n) begin wq1 <= '0; wq2 <= '0; end
    else begin wq1 <= wbin; wq2 <= wq1; end
  assign empty = (rgray == wq2);
  always_ff @(posedge clk_b) q <= mem[rbin[1:0]];
endmodule
