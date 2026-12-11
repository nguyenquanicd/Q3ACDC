// S02: a two-domain design constrained by an SDC written in the style of a
// production flow (procs, collections, filters, loops, arrays, switch, catch,
// regexp, set_units -time ps). The SDC must create clocks core (2.5 ns) and
// io (8 ns) on clk_core/clk_io, make them asynchronous, put din[*] in core
// and cfg_mode in io, and leave rst_n without a domain.
module sync2 (input clk, input d, output q);
  reg m, s;
  always @(posedge clk) begin
    m <= d;
    s <= m;
  end
  assign q = s;
endmodule

module t (
  input        clk_core,
  input        clk_io,
  input        rst_n,
  input  [1:0] din,
  input        cfg_mode,
  output       dout,
  output [1:0] io_q
);
  reg [1:0] core_r;
  always @(posedge clk_core or negedge rst_n)
    if (!rst_n) core_r <= 2'b00;
    else        core_r <= din;
  assign dout = core_r[1];

  wire s_q;
  sync2 u_sync (.clk(clk_io), .d(core_r[0]), .q(s_q));

  reg [1:0] io_r;
  always @(posedge clk_io) io_r <= {io_r[0], s_q ^ cfg_mode};
  assign io_q = io_r;
endmodule
