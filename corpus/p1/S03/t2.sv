module t(input wire clk_a, input wire clk_b, input wire [1:0] d, input wire d0,
         output logic [1:0] q, output logic q0);
  always_ff @(posedge clk_a) q  <= d;
  always_ff @(posedge clk_a) q0 <= d0;
endmodule
