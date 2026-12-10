// F06: generate case, at module level and inside a generate for.
// Expected: only gl[0] (2FF synchronizer, S01) and gl[1] (direct capture,
// U01) cross; gl[2] and gl[3] stay in clk_a.
module t(input wire clk_a, input wire clk_b, input wire [3:0] a, input wire [1:0] s,
         output logic [3:0] y);
  localparam int MODE = 1;
  logic [3:0] d_a;
  case (MODE)
    0:       begin : g0 always_ff @(posedge clk_a) d_a <= a; end
    default: begin : gd always_ff @(posedge clk_a) d_a <= ~a; end
  endcase
  for (genvar i = 0; i < 4; i++) begin : gl
    case (i)
      0: begin : sync
        logic [1:0] sy;
        always_ff @(posedge clk_b) sy <= {sy[0], d_a[i]};
        assign y[i] = sy[1];
      end
      1: begin : raw
        logic q;
        always_ff @(posedge clk_b) q <= d_a[i];
        assign y[i] = q;
      end
      default: begin : same
        logic q;
        always_ff @(posedge clk_a) q <= d_a[i];
        assign y[i] = q;
      end
    endcase
  end
endmodule
