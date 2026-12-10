// F08: attributes with values, (* name = "value" *) and (* a = 1, b *).
// Expected: d_a -> sy[0] is a 2FF synchronizer (S01).
module t(input wire clk_a, input wire clk_b, input wire [3:0] a, input wire [1:0] s,
         output logic y);
  (* dont_touch = "true", keep *) logic d_a;
  always_ff @(posedge clk_a) d_a <= a[0];
  (* async_reg = "true" *) logic [1:0] sy;
  (* keep = 1 *)
  always_ff @(posedge clk_b) sy <= {sy[0], d_a};
  assign y = sy[1];
endmodule
