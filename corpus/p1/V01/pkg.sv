// V01: SystemVerilog package in its own file
package msg_pkg;
  localparam int W = 4;
  typedef enum logic [1:0] {IDLE, SEND, WAIT} st_t;
  typedef struct packed {
    logic         valid;   // bit W (MSB)
    logic [W-1:0] data;    // bits W-1..0
  } msg_t;
endpackage
