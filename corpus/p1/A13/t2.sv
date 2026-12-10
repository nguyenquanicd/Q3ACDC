// A13 (issue A3): dual-clock memory read followed by a flop: the read
// register is not the first stage of a synchronizer
module t(input wire clk_a, input wire clk_b, input wire we, input wire [1:0] wa, input wire [1:0] ra,
         input wire [3:0] wd, output logic [3:0] q2);
  logic [3:0] mem [0:3];
  logic [3:0] q;
  always_ff @(posedge clk_a) if (we) mem[wa] <= wd;
  always_ff @(posedge clk_b) q  <= mem[ra];
  always_ff @(posedge clk_b) q2 <= q;
endmodule
