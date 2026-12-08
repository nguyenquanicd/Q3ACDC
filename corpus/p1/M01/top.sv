// Parent: domain A drives the block's inputs and samples its outputs.
module top (input logic clk_a, input logic clk_b, input logic clk_c, input logic rst_n,
            input logic d, output logic q, output logic f, output logic [3:0] c);
  logic a1, a2, a3;
  always_ff @(posedge clk_a) begin a1 <= d; a2 <= ~d; a3 <= d ^ a1; end
  logic bd, bf;
  blk u_blk (.clk_b(clk_b), .clk_c(clk_c), .rst_n(rst_n),
             .din(a1), .raw(a2), .ft_in(a3),
             .dout(bd), .ft_out(bf), .cnt_o(c));
  // block output sampled in A without a synchronizer
  always_ff @(posedge clk_a) q <= bd;
  // feedthrough path sampled in A again
  always_ff @(posedge clk_a) f <= bf;
endmodule
