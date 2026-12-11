// O03 parent: the block is used through its block model; q_b leaves the
// block in B and is sampled in A
module top (input logic clk_a, input logic clk_b, input logic d, input logic e,
            output logic qa, output logic [1:0] qb);
  logic [1:0] bq;
  logic aq;
  blk u_blk (.clk_a(clk_a), .clk_b(clk_b), .din_a(d), .din_b(e), .q_a(aq), .q_b(bq));
  always_ff @(posedge clk_a) begin qa <= aq; qb <= bq; end
endmodule
