// F03: variable declarations inside procedural blocks, lowered as
// block-local nets `<block>.<name>` (`$blk<line>` for an unnamed block).
// Expected: b_a.n[0] -> sy[0] is a 2FF synchronizer (S01).
module t(input wire clk_a, input wire clk_b, input wire [3:0] a, input wire [1:0] s,
         output logic y);
  logic [3:0] c;
  always_comb begin
    logic [3:0] t;
    t = a ^ {2'b0, s};
    c = t;
  end
  always_ff @(posedge clk_a) begin : b_a
    logic [3:0] n;
    n <= c;
  end
  logic [1:0] sy;
  always_ff @(posedge clk_b) sy <= {sy[0], b_a.n[0]};
  assign y = sy[1];
endmodule
