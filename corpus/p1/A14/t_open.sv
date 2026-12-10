// A14 (issue A4): the write enable is an input port, not held by the reset:
// one RDC-C01 per (source register, receiver register)
module t(input wire clk, input wire rst_n, input wire we, input wire [2:0] wa, input wire [2:0] ra,
         input wire [7:0] wd, output logic [7:0] q);
  logic       we_q;
  logic [2:0] wa_q;
  logic [7:0] wd_q;
  always_ff @(posedge clk or negedge rst_n)
    if (!rst_n) begin we_q <= 1'b0; wa_q <= '0; wd_q <= '0; end
    else begin we_q <= we; wa_q <= wa; wd_q <= wd; end
  logic [7:0] mem [0:7];                       // resetless payload
  always_ff @(posedge clk) if (we) mem[wa_q] <= wd_q;
  always_ff @(posedge clk) q <= mem[ra];
endmodule
