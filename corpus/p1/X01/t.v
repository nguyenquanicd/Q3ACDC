// X01: reset domain checks
//  - por_n is synchronized into clk_a (RDC-S01) and used there: clean
//  - soft_rst comes from a clk_b flop and resets clk_a flops (RDC-A02)
//  - rx has no reset but samples tx, which por-reset clears (RDC-C01)
//  - comb_rst_n = rs_n & sw_n combines two resets (RDC-G01)
module t (input clk_a, input clk_b, input por_n, input d, input e, output y, output z);
  reg r1, r2;
  always @(posedge clk_a or negedge por_n)
    if (!por_n) begin r1 <= 1'b0; r2 <= 1'b0; end else begin r1 <= 1'b1; r2 <= r1; end
  wire rs_n = r2;
  reg tx, rx;
  always @(posedge clk_a or negedge rs_n) if (!rs_n) tx <= 1'b0; else tx <= d;
  always @(posedge clk_a) rx <= tx;
  reg soft_rst;
  always @(posedge clk_b) soft_rst <= e;
  reg u;
  always @(posedge clk_a or posedge soft_rst) if (soft_rst) u <= 1'b0; else u <= d;
  reg sw_n, v;
  always @(posedge clk_a or negedge rs_n) if (!rs_n) sw_n <= 1'b0; else sw_n <= d;
  wire comb_rst_n = rs_n & sw_n;
  always @(posedge clk_a or negedge comb_rst_n) if (!comb_rst_n) v <= 1'b0; else v <= d;
  assign y = rx ^ u;
  assign z = v;
endmodule
