// A13 (issue A3): dual-clock memory read, no following flop
module t(input wire clk_a, input wire clk_b, input wire we, input wire [1:0] wa, input wire [1:0] ra,
         input wire [3:0] wd, output logic [3:0] q);
  logic [3:0] mem [0:3];
  always_ff @(posedge clk_a) if (we) mem[wa] <= wd;
  always_ff @(posedge clk_b) q  <= mem[ra];
endmodule
