// F09: elaboration tasks in generate blocks: only the taken branch
// counts. Expected: HDL-W09 for the $warning; the $error/$fatal branches are
// not taken; d_a -> sy[0] is a 2FF synchronizer (S01).
module t #(parameter int STAGES = 2)
  (input wire clk_a, input wire clk_b, input wire [3:0] a, input wire [1:0] s,
   output logic y);
  if (STAGES < 2) begin : chk
    $error("STAGES = %0d, need at least 2", STAGES);
  end else if (STAGES > 4) begin : chk2
    $fatal(1, "STAGES too large");
  end
  if (STAGES == 2) begin : note
    $warning("using the minimum of %0d stages", STAGES);
  end
  logic d_a;
  always_ff @(posedge clk_a) d_a <= a[0];
  logic [STAGES-1:0] sy;
  always_ff @(posedge clk_b) sy <= {sy[STAGES-2:0], d_a};
  assign y = sy[STAGES-1];
endmodule
