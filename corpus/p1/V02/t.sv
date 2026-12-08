// SystemVerilog interface with modports: the producer drives the bus in
// clock domain A, the consumer synchronizes the valid flag in domain B.
interface bus_if #(parameter int W = 4);
  logic         v;
  logic [W-1:0] d;
  modport m (output v, output d);
  modport s (input v, input d);
endinterface

module prod (input logic clk, input logic [3:0] din, bus_if.m p);
  always_ff @(posedge clk) begin
    p.v <= din[0];
    p.d <= din;
  end
endmodule

module cons (input logic clk, bus_if.s c, output logic vq, output logic [3:0] dq);
  logic v1;
  always_ff @(posedge clk) begin
    v1 <= c.v;
    vq <= v1;
    dq <= c.d;
  end
endmodule

module t (input logic clk_a, input logic clk_b, input logic [3:0] din,
          output logic vq, output logic [3:0] dq);
  bus_if #(.W(4)) b ();
  prod u_p (.clk(clk_a), .din(din), .p(b.m));
  cons u_c (.clk(clk_b), .c(b), .vq(vq), .dq(dq));
endmodule
