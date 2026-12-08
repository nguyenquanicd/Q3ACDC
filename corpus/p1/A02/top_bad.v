// rdc_control generated in the wrong reset domain, and one derived from a reset
module top_bad (
    input  wire clk,
    input  wire rst0_n,
    input  wire rst1_n,
    input  wire x,
    input  wire en
);
    reg a1, c0, c1;
    always @(posedge clk or negedge rst0_n)
        if (!rst0_n) begin
            a1 <= 1'b0;
            c0 <= 1'b0;
        end else begin
            a1 <= x;
            c0 <= en;
        end
    always @(posedge clk or negedge rst1_n)
        if (!rst1_n) c1 <= 1'b0;
        else c1 <= en;
    ipr u_ip0 (.clk(clk), .rst1_n(rst1_n), .d0(1'b0), .d1(a1), .d2(1'b0), .rq(c0));
    ipr u_ip1 (.clk(clk), .rst1_n(rst1_n), .d0(1'b0), .d1(1'b0), .d2(1'b0), .rq(c1 & rst0_n));
endmodule
