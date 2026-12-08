// R04: gray-coded pointer crossing (async FIFO style), binary pointer unsynced
module t (input clk_a, input clk_b, input inc, output reg [2:0] wq2, output reg [2:0] bq);
  reg [2:0] bin, gray;
  wire [2:0] bnext = bin + inc;
  always @(posedge clk_a) begin
    bin <= bnext;
    gray <= (bnext >> 1) ^ bnext;
  end
  reg [2:0] wq1;
  always @(posedge clk_b) begin
    wq1 <= gray;
    wq2 <= wq1;
    bq <= bin;
  end
endmodule
