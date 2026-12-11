// F12: keyed and replicated assignment patterns: a memory reset with
// '{default: '0}, a packed-struct pattern with member keys and a keyed
// parameter table. Expected: st_a.vld (st_a[7]) -> sy[0] is a 2FF synchronizer
// (S01); rst_n is deasserted asynchronously (RDC-A01).
module t(input wire clk_a, input wire clk_b, input wire rst_n, input wire [3:0] a,
         input wire [1:0] s, output logic y);
  typedef struct packed { logic vld; logic [2:0] tag; logic [3:0] dat; } st_t;
  localparam logic [3:0] T [4] = '{0: 4'd1, 3: 4'd8, default: 4'hF};
  localparam logic [3:0] R [4] = '{2{4'd3, 4'd5}};
  logic [3:0] mem [4];
  st_t st_a;
  always_ff @(posedge clk_a or negedge rst_n)
    if (!rst_n) begin
      mem  <= '{default: '0};
      st_a <= '{default: '0};
    end else begin
      mem[s] <= a ^ T[s];
      st_a   <= '{vld: |mem[s], tag: 3'(s), dat: mem[s] & R[s]};
    end
  logic [1:0] sy;
  always_ff @(posedge clk_b) sy <= {sy[0], st_a.vld};
  assign y = sy[1];
endmodule
