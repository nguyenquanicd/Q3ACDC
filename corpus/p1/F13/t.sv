// F13: loops unrolled at elaboration: a priority encoder written as `for`
// with `break`, a `repeat (N)` shift, nested loops with `continue` and a
// `while` loop on a variable counter. Expected: hit_a -> sy[0] is a 2FF
// synchronizer (S01).
module t(input wire clk_a, input wire clk_b, input wire [3:0] a, input wire [1:0] s,
         output logic y);
  localparam int N = 2;
  logic [1:0] idx;
  logic       hit;
  logic [3:0] sh;
  logic [2:0] pairs;
  logic [2:0] cnt;
  int k;
  always_comb begin
    idx = '0;
    hit = 1'b0;
    for (int i = 0; i < 4; i++) begin
      if (a[i]) begin
        idx = 2'(i);
        hit = 1'b1;
        break;
      end
    end
  end
  always_comb begin
    sh = a;
    repeat (N) sh = {sh[2:0], s[0]};
  end
  always_comb begin
    pairs = '0;
    for (int i = 0; i < 4; i++) begin
      if (!a[i]) continue;
      for (int j = 0; j < 4; j++) begin
        if (j <= i) continue;
        if (a[j]) pairs = pairs + 3'd1;
      end
    end
  end
  always_comb begin
    k = 0;
    cnt = '0;
    while (k < 4) begin
      if (a[k] && s[1]) break;
      cnt = cnt + 3'd1;
      k++;
    end
  end
  logic hit_a;
  logic [3:0] r_a;
  always_ff @(posedge clk_a) begin
    hit_a <= hit;
    r_a   <= sh ^ {idx, pairs[1:0]} ^ {1'b0, cnt};
  end
  logic [1:0] sy;
  always_ff @(posedge clk_b) sy <= {sy[0], hit_a};
  assign y = sy[1];
endmodule
