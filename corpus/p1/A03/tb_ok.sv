`timescale 1ns/1ns
module tb;
  logic clk = 0, rst_n = 0, rst2_n = 0, s = 0, en = 0, mode = 1;
  logic [3:0] g = 0; logic [7:0] d = 0; logic [1:0] st = 0;
  always #5 clk = ~clk;
  ipc u(.*);
  initial begin
    #12 rst2_n = 1; #1 rst_n = 1;
    @(negedge clk) s = 1; repeat (3) @(negedge clk); s = 0;            // held 3 cycles
    repeat (3) @(negedge clk);
    g = 4'b0001; repeat (3) @(negedge clk); g = 4'b0011;               // one bit at a time, held
    repeat (3) @(negedge clk); g = 4'b0010; repeat (3) @(negedge clk);
    d = 8'h55; repeat (3) @(negedge clk);                               // setup 2 met
    en = 1; repeat (3) @(negedge clk); en = 0;                          // en held 3 cycles
    repeat (2) @(negedge clk); d = 8'hAA;                               // hold 1 met
    repeat (4) @(negedge clk);
    rst2_n = 0; #3 rst_n = 0;                                           // sequence: rst2_n first
    #40 $finish;
  end
endmodule
