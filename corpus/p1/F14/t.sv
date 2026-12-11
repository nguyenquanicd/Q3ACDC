// F14: function output arguments and tasks called from combinational and
// sequential blocks (expanded inline); a task with timing control that only
// an initial block calls is left out (HDL-W10). Expected: q_a -> sy[0] is a
// 2FF synchronizer (S01); rst_n is deasserted asynchronously (RDC-A01).
module t(input wire clk_a, input wire clk_b, input wire rst_n, input wire [3:0] a,
         input wire [1:0] s, output logic y);
  function automatic logic [1:0] split(input logic [3:0] v, output logic [1:0] hi,
                                       output logic [1:0] lo);
    hi = v[3:2];
    lo = v[1:0];
    return hi ^ lo;
  endfunction
  task automatic clear();
    cnt_a <= '0;
    q_a   <= 1'b0;
  endtask
  task automatic add(input logic [3:0] p, input logic [1:0] q, output logic [3:0] sum);
    sum = p + 4'(q);
  endtask
  task automatic wait_a();
    @(posedge clk_a);
  endtask
  logic [1:0] h, l, x;
  logic [3:0] nxt;
  logic [3:0] cnt_a;
  logic q_a;
  always_comb begin
    x = split(a, h, l);
    add(cnt_a, s, nxt);
  end
  always_ff @(posedge clk_a or negedge rst_n)
    if (!rst_n) clear();
    else begin
      cnt_a <= nxt;
      q_a   <= ^{h, l, x};
    end
  initial wait_a();
  logic [1:0] sy;
  always_ff @(posedge clk_b) sy <= {sy[0], q_a};
  assign y = sy[1];
endmodule
