// F16 (front-end phase 4): unpacked array ports connected word by word,
// whole-array assignments in flops, and unpacked array function and task
// arguments. Four independent flags cross from clk_a to clk_b, each through
// its own two-flop synchronizer inside an array-port child (CDC-S01).
module sync_arr(input logic clk, input logic rst_n,
                input logic d [2][2], output logic q [2][2]);
  logic s1 [2][2];
  always_ff @(posedge clk or negedge rst_n)
    if (!rst_n) begin s1 <= '{default: 1'b0}; q <= '{default: 1'b0}; end
    else begin s1 <= d; q <= s1; end
endmodule

module t(input wire clk_a, input wire clk_b, input wire rst_n,
         input wire [3:0] req, output logic busy, output logic [1:0] row_b);
  function automatic logic any_set(input logic v [2][2]);
    logic r;
    r = 1'b0;
    for (int i = 0; i < 2; i++)
      for (int j = 0; j < 2; j++) r |= v[i][j];
    return r;
  endfunction
  task automatic unpack(output logic o [2][2], input logic [3:0] x);
    for (int i = 0; i < 2; i++)
      for (int j = 0; j < 2; j++) o[i][j] = x[2 * i + j];
  endtask
  logic flag_a [2][2];
  logic flag_n [2][2];
  logic flag_b [0:1][0:1];
  always_comb unpack(flag_n, req);
  always_ff @(posedge clk_a or negedge rst_n)
    if (!rst_n) flag_a <= '{default: 1'b0};
    else flag_a <= flag_n;
  sync_arr u_sync(.clk(clk_b), .rst_n(rst_n), .d(flag_a), .q(flag_b));
  always_ff @(posedge clk_b or negedge rst_n)
    if (!rst_n) begin busy <= 1'b0; row_b <= '0; end
    else begin busy <= any_set(flag_b); row_b <= {flag_b[1][0], flag_b[0][1]}; end
endmodule
