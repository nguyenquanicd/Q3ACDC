// Block analyzed on its own, then used through its block model.
module blk (input logic clk_b, input logic clk_c, input logic rst_n,
            input logic din, input logic raw, input logic ft_in,
            output logic dout, output logic ft_out, output logic [3:0] cnt_o);
  // 2FF synchronizer on din (arrives from another domain)
  logic s1, s2;
  always_ff @(posedge clk_b or negedge rst_n)
    if (!rst_n) begin s1 <= 1'b0; s2 <= 1'b0; end
    else begin s1 <= din; s2 <= s1; end
  // raw is sampled directly (unsynchronized when it comes from another domain)
  logic r1;
  always_ff @(posedge clk_b) r1 <= raw;
  // deep internal logic in clk_c, with an internal unsynchronized crossing to clk_b
  logic [3:0] cnt;
  always_ff @(posedge clk_c or negedge rst_n)
    if (!rst_n) cnt <= 4'd0; else cnt <= cnt + 4'd1;
  logic [3:0] cnt_b;
  always_ff @(posedge clk_b) cnt_b <= cnt;
  assign cnt_o = cnt_b;
  // output register in clk_b
  always_ff @(posedge clk_b) dout <= s2 ^ r1;
  // combinational feedthrough
  assign ft_out = ~ft_in;
endmodule
