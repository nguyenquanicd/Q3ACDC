// F07: `int unsigned` (and other typed) loop variables, procedural and
// generate. Expected: r_a[3] (from a[0]) -> gl[0].sy[0] is a 2FF
// synchronizer (S01).
module t(input wire clk_a, input wire clk_b, input wire [3:0] a, input wire [1:0] s,
         output logic y);
  logic [3:0] r_a;
  int unsigned n;
  always_ff @(posedge clk_a) begin
    for (int unsigned i = 0; i < 4; i++) r_a[i] <= a[3-i];
  end
  for (int unsigned g = 0; g < 1; g++) begin : gl
    logic [1:0] sy;
    always_ff @(posedge clk_b) sy <= {sy[0], r_a[3-g]};
    assign y = sy[1];
  end
endmodule
