// IP block: one 2-FF synchronizer on clk_b, one unsynchronized capture per clock
module ipb (
    input  wire       clk_a,
    input  wire       clk_b,
    input  wire       rst_n,
    input  wire       d_sync,
    input  wire       d_raw,
    input  wire [1:0] bus,
    output reg        q_a,
    output reg  [1:0] q_b
);
    reg s1, s2;
    always @(posedge clk_b or negedge rst_n)
        if (!rst_n) begin
            s1 <= 1'b0;
            s2 <= 1'b0;
        end else begin
            s1 <= d_sync;
            s2 <= s1;
        end
    always @(posedge clk_a) q_a <= d_raw;
    always @(posedge clk_b) q_b <= bus ^ {s2, s2};
endmodule
