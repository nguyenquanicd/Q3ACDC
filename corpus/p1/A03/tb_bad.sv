`timescale 1ns/1ns
module tb;
  logic clk = 0, rst_n = 0, rst2_n = 0, s = 0, en = 0, mode = 1;
  logic [3:0] g = 0; logic [7:0] d = 0; logic [1:0] st = 0;
  always #5 clk = ~clk;
  ipc u(.*);
  initial begin
    #12 rst2_n = 1; #1 rst_n = 1;
    // good: s held 3 cycles; bad: s pulse 1 cycle
    @(negedge clk) s = 1; repeat (3) @(negedge clk); s = 0;
    repeat (3) @(negedge clk); s = 1; @(negedge clk) s = 0;      // FAIL width
    repeat (3) @(negedge clk);
    g = 4'b0001; @(negedge clk) g = 4'b0011; @(negedge clk) g = 4'b0000;  // FAIL hamming (2 bits)
    repeat (2) @(negedge clk);
    d = 8'h55; repeat (3) @(negedge clk); en = 1; @(negedge clk) en = 0; repeat (2) @(negedge clk);   // good setup/hold
    d = 8'hAA; @(negedge clk) en = 1; @(negedge clk) en = 0; d = 8'h11;  // FAIL setup + hold
    repeat (3) @(negedge clk);
    st = 2'b01;                                                 // FAIL static
    repeat (2) @(negedge clk);
    rst_n = 0; #3 rst2_n = 0;                                    // FAIL sequence (rst_n before rst2_n)
    #20 mode = 0;                                                // FAIL constant
    #20 $finish;
  end
endmodule
