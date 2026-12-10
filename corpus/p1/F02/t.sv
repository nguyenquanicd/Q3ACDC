// F02: unpacked dimension [N] (= [0:N-1]) and a constant parameter array
// with an assignment pattern. Expected: mem[s] write and T[s] lookup in
// clk_a; one 2FF synchronizer on q_a[0] (S01); q_a[1] is captured directly
// (U01).
module t(input wire clk_a, input wire clk_b, input wire [3:0] a, input wire [1:0] s,
         output logic [1:0] y);
  logic [3:0] mem [4];
  localparam logic [3:0] T [4] = '{4'd1, 4'd2, 4'd4, 4'd8};
  logic [3:0] q_a;
  always_ff @(posedge clk_a) begin
    mem[s] <= a;
    q_a <= mem[s] ^ T[s];
  end
  logic [1:0] sy;
  logic x_b;
  always_ff @(posedge clk_b) begin
    sy <= {sy[0], q_a[0]};
    x_b <= q_a[1];
  end
  assign y = {x_b, sy[1]};
endmodule
