// RDC into a closed-box IP: data from the rst0_n domain, IP logic in rst1_n
module top (
    input  wire clk,
    input  wire rst0_n,
    input  wire rst1_n,
    input  wire x,
    input  wire en
);
    reg a0, a1, a2, c;
    always @(posedge clk or negedge rst0_n)
        if (!rst0_n) begin
            a0 <= 1'b0;
            a1 <= 1'b0;
            a2 <= 1'b0;
        end else begin
            a0 <= x;
            a1 <= x;
            a2 <= x;
        end
    // the RDC control, generated in the receiver's reset domain
    always @(posedge clk or negedge rst1_n)
        if (!rst1_n) c <= 1'b0;
        else c <= en;
    ipr u_ip (.clk(clk), .rst1_n(rst1_n), .d0(a0), .d1(a1), .d2(a2), .rq(c));
endmodule
