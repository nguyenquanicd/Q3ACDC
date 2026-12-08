// V01: package import, enum FSM, packed struct members, packed 2-D array,
// `inside`, size cast, `pkg::` scope. Expected:
//  - m_a.valid (m_a[4]) -> v1 -> v2: 2FF synchronizer (S01)
//  - m_a.data captured under the synchronized valid: data-hold (S05)
//  - pp[1][0] (pp[2]) captured directly: no synchronizer (U01)
module t
  import msg_pkg::*;
(
  input  logic clk_a,
  input  logic clk_b,
  output logic [msg_pkg::W-1:0] dout,
  output logic busy
);
  st_t  st;
  msg_t m_a;
  logic [1:0][1:0] pp;
  logic [3:0] cnt;

  always_ff @(posedge clk_a) begin
    cnt <= 4'(cnt + 1);
    unique case (st)
      IDLE: st <= SEND;
      SEND: st <= WAIT;
      default: if (cnt inside {4'd0, [4'd8:4'd15]}) st <= IDLE;
    endcase
    m_a.valid <= (st == SEND);
    if (st == IDLE) m_a.data <= cnt;
    pp[1] <= {pp[0][0], cnt[3]};
    pp[0] <= cnt[1:0];
  end

  logic v1, v2, x_b;
  always_ff @(posedge clk_b) begin
    v1 <= m_a.valid;
    v2 <= v1;
    if (v2) dout <= m_a.data;
    x_b <= pp[1][0];
  end
  assign busy = x_b;
endmodule
