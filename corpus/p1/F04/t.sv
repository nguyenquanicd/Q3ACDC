// F04: `return` in a function (also inside a loop: first set bit wins).
// Expected: p_a[0] -> sy[0] is a 2FF synchronizer (S01).
module t(input wire clk_a, input wire clk_b, input wire [3:0] a, input wire [1:0] s,
         output logic y);
  function automatic logic [1:0] first_one(input logic [3:0] x);
    for (int i = 0; i < 4; i++) begin
      if (x[i]) return 2'(i);
    end
    return 2'd0;
  endfunction
  function automatic logic [3:0] g(input logic [3:0] x);
    g = x;
    return g;
  endfunction
  logic [1:0] p_a;
  always_ff @(posedge clk_a) p_a <= first_one(g(a));
  logic [1:0] sy;
  always_ff @(posedge clk_b) sy <= {sy[0], p_a[0]};
  assign y = sy[1];
endmodule
