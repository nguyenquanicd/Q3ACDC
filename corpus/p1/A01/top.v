// integration of ipb: its clocks come from ca and cb
module top (
    input  wire ca,
    input  wire cb,
    input  wire rst_n,
    input  wire x,
    output wire o1,
    output wire o2
);
    reg fa, ra, rb1, rb2, rs1, rs2;
    wire qa;
    wire [1:0] qb;
    always @(posedge ca) fa <= x;
    // reset synchronizer for the IP's clk_b side
    always @(posedge cb or negedge rst_n)
        if (!rst_n) begin
            rs1 <= 1'b0;
            rs2 <= 1'b0;
        end else begin
            rs1 <= 1'b1;
            rs2 <= rs1;
        end
    ipb u_ip (
        .clk_a(ca), .clk_b(cb), .rst_n(rs2),
        .d_sync(fa), .d_raw(fa), .bus({fa, fa}),
        .q_a(qa), .q_b(qb)
    );
    always @(posedge ca) ra <= qb[0];
    always @(posedge cb) begin
        rb1 <= qa;
        rb2 <= rb1;
    end
    assign o1 = ra;
    assign o2 = rb2;
endmodule
