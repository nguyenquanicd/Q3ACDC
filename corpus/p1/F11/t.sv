// F11: the error-recovery example of the issue report, which is now
// supported: a size cast followed by a procedural case. Expected: w_a[0]
// -> sy[0] is a 2FF synchronizer (S01).
module t(input wire clk_a, input wire clk_b, input wire [3:0] a, input wire [1:0] s,
         output logic y);
  logic [3:0] w, w_a;
  always_comb begin
    w = $bits(w)'(a);
    case (s)
      2'd0: w = a;
      default: w = ~a;
    endcase
  end
  always_ff @(posedge clk_a) w_a <= w;
  logic [1:0] sy;
  always_ff @(posedge clk_b) sy <= {sy[0], w_a[0]};
  assign y = sy[1];
endmodule
