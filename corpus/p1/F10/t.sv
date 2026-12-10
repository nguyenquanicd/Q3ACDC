// F10: simulation-only code does not stop the run: a function with a
// string argument that is never called (HDL-W11), an initial block and an
// always block without event control (HDL-W10) are left out.
// Expected: d_a -> sy[0] is a 2FF synchronizer (S01).
module t(input wire clk_a, input wire clk_b, input wire [3:0] a, input wire [1:0] s,
         output logic y);
  function automatic logic [3:0] h(input string x);
    $display("%s", x);
    h = 4'd0;
  endfunction
  logic c;
  initial begin
    c = 1'b0;
    repeat (2) @(posedge clk_a);
    #5 $display("start");
  end
  always begin #5 c = ~c; end
  logic d_a;
  always_ff @(posedge clk_a) d_a <= a[0];
  logic [1:0] sy;
  always_ff @(posedge clk_b) sy <= {sy[0], d_a};
  assign y = sy[1];
endmodule
