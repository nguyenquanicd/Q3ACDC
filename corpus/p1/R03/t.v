// R03: parameterised synchronizer module instantiated in a generate loop
`define STAGES 2
module sync #(parameter W = 1, parameter N = `STAGES) (input clk, input [W-1:0] d, output [W-1:0] q);
  reg [W-1:0] st [0:N-1];
  integer k;
  always @(posedge clk) begin
    st[0] <= d;
    for (k = 1; k < N; k = k + 1) st[k] <= st[k-1];
  end
  assign q = st[N-1];
endmodule
module t (input clk_a, input clk_b, input [1:0] d, output [1:0] q);
  reg [1:0] a;
  always @(posedge clk_a) a <= d;
  genvar i;
  generate for (i = 0; i < 2; i = i + 1) begin : g
    sync u (.clk(clk_b), .d(a[i]), .q(q[i]));
  end endgenerate
endmodule
