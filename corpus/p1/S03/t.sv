module t(input wire clk, input wire [3:0] d, input wire e, output logic [3:0] q);
  always_ff @(posedge clk) if (e) q <= d;
endmodule
