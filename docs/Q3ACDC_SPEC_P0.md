# Q3ACDC — Đặc tả kỹ thuật Giai đoạn P0

| Mục | Giá trị |
|---|---|
| Tài liệu | `Q3ACDC_SPEC_P0.md` |
| Phiên bản | 0.2 |
| Ngày | 2026-12-07 |
| Trạng thái | **Đã chốt 5 quyết định mở (mục 18)**; sẵn sàng triển khai |
| Thay đổi phạm vi | 2026-12-09: chỉ Windows và Linux; các yêu cầu về macOS (P0-PRD-04, P0-PLT-01, P0-PLT-04) không còn áp dụng |
| Tài liệu liên quan | `docs/Q3ACDC_BRAINSTORM.md` (kiến trúc tổng thể), `reports/Biên dịch tăng dần RTL nhanh.md` (compile tăng dần) |

Quy ước từ khóa: **PHẢI** (bắt buộc), **NÊN** (khuyến nghị mạnh), **CÓ THỂ** (tùy chọn). Mỗi yêu cầu có mã `P0-xxx-nn` để truy vết tới test.

---

## 1. Mục tiêu và phạm vi

### 1.1 Mục tiêu của P0
P0 dựng **lõi phân tích CDC cấu trúc** và kiểm chứng nó trên đầu vào đơn giản nhất: **netlist cấu trúc**. Kết thúc P0, Q3ACDC phải:
1. Đọc netlist Verilog cấu trúc (cell nguyên thủy `q3_*` hoặc cell thư viện mô tả bằng Liberty), file SDC và file ràng buộc CDC.
2. Dựng S-IR (đồ thị cấu trúc) giữ nguyên tên và hierarchy, không tối ưu.
3. Suy luận miền clock, quan hệ clock, hằng số và miền reset async (chỉ để thông tin).
4. Liệt kê mọi crossing giữa các miền bất đồng bộ.
5. Nhận diện synchronizer NFF (≥ 2 tầng) và cell sync của thư viện.
6. Báo cáo vi phạm theo danh mục rule P0 (mục 9), có nhóm theo bus, dạng text và JSON, **giống hệt nhau** trên Windows, Linux, macOS.

P0 **không** nhằm sign-off thiết kế thật. Nó là nền móng có kiểm chứng cho P1 (RTL front-end, taint, glitch, GUI).

### 1.2 Trong phạm vi
- CLI `q3acdc` (mục 11).
- Netlist cấu trúc subset (mục 4), Liberty subset (mục 5), SDC subset (mục 6), ràng buộc CDC (mục 7), manifest (mục 3).
- Phân tích CDC cấu trúc lớp 1 (tuyến tính) theo `Q3ACDC_BRAINSTORM.md` §3.1, §3.2.
- Report text + JSON (mục 12).
- Corpus tự viết và benchmark netlist tổng hợp (mục 14).
- CI đa nền tảng (mục 15).

### 1.3 Ngoài phạm vi P0 (để giai đoạn sau)
| Hạng mục | Giai đoạn |
|---|---|
| Front-end RTL SystemVerilog, lowering RTL → S-IR | P1 |
| Reconvergence, taint metastability, glitch ternary, gom nhóm hash cone | P1 |
| Waiver | P1 |
| GUI GPUI | P1 (tối thiểu), P3 (đầy đủ) |
| Nhận diện handshake, MCP/enable, gray FIFO, toggle-pulse | P1 |
| RDC (crossing do async reset, thứ tự reset, isolation) | P2 |
| SAT, DRAT, `q3acdc-check` | P2 |
| Formal (BMC/PDR), chứng minh template | P3 |
| Engine truy vấn tăng dần đầy đủ, cache đĩa | P1–P3 (P0 chỉ đặt nền, mục 13) |

---

## 2. Ràng buộc sản phẩm (bắt buộc cho mọi giai đoạn)

| Mã | Yêu cầu |
|---|---|
| P0-PRD-01 | Toàn bộ mã sản phẩm **PHẢI** viết bằng Rust (edition 2024), build bằng `cargo`. Không FFI sang C/C++, không script runtime |
| P0-PRD-02 | Các crate của P0 **PHẢI** chỉ dùng Rust `std` (không dependency trong `Cargo.toml` ngoài các crate nội bộ của workspace) |
| P0-PRD-03 | **KHÔNG** copy, vendor hay chuyển ngữ mã nguồn của bên khác. Thuật toán chỉ được cài đặt từ mô tả công khai (paper, chuẩn, tài liệu) |
| P0-PRD-04 | **PHẢI** build và chạy trên Windows x86-64, Linux x86-64/arm64, macOS arm64/x86-64 |
| P0-PRD-05 | Với cùng đầu vào và cùng phiên bản tool, report JSON **PHẢI** giống nhau từng byte trên mọi nền tảng và mọi số luồng |
| P0-PRD-06 | Lowering/đọc netlist **PHẢI** tuân thủ chính sách giữ tên, không tối ưu L1–L8 (`Q3ACDC_BRAINSTORM.md` §2.1) |

---

## 3. Manifest dự án (`.q3acdc`)

### 3.1 Cú pháp
File văn bản UTF-8, mỗi dòng một chỉ thị. `#` bắt đầu comment tới hết dòng. Chuỗi đặt trong `"..."`, hỗ trợ escape `\"` và `\\`. Đường dẫn tương đối tính từ thư mục chứa manifest; dùng `/` trên mọi OS.

```
q3acdc 1                         # bắt buộc, dòng chỉ thị đầu tiên
top "chip_top"                   # bắt buộc, đúng 1 lần
netlist "netlist/chip_top.v"     # ≥ 1 lần, đọc theo thứ tự khai báo
liberty "lib/stdcells.lib"       # 0..n lần
sdc "constr/chip_top.sdc"        # 0..n lần, thực thi theo thứ tự
cdc "constr/chip_top.q3cdc"      # 0..n lần
blackbox "analog_pll"            # 0..n lần: module/cell được phép không có định nghĩa
option min_sync_stages 2
option default_clock_relation asynchronous
option sdc_mode strict
```

### 3.2 Option P0
| Option | Giá trị | Mặc định | Ý nghĩa |
|---|---|---|---|
| `min_sync_stages` | 2..8 | 2 | Số tầng tối thiểu để một chuỗi NFF được công nhận |
| `default_clock_relation` | `asynchronous` \| `synchronous` | `asynchronous` | Quan hệ mặc định giữa hai clock **khác gốc** khi SDC không nói gì |
| `sdc_mode` | `strict` \| `lenient` | `strict` | `strict`: lệnh SDC không hỗ trợ là lỗi; `lenient`: cảnh báo và bỏ qua |
| `input_default_domain` | `asynchronous` \| `none` | `asynchronous` | Miền của input port không được khai báo miền (mục 8.4) |
| `max_findings_per_rule` | 1..10⁹ | 10⁹ | Giới hạn số finding in ra text (JSON luôn đầy đủ) |

| Mã | Yêu cầu |
|---|---|
| P0-MAN-01 | Chỉ thị không biết, option không biết, giá trị sai hoặc thiếu `q3acdc 1`/`top` **PHẢI** gây lỗi `INP-E01` kèm file:dòng:cột |
| P0-MAN-02 | File tham chiếu không tồn tại **PHẢI** gây lỗi `INP-E02` |
| P0-MAN-03 | Cảnh báo `INP-W02` khi hai đường dẫn chỉ khác chữ hoa/thường |

---

## 4. Netlist cấu trúc (subset Verilog)

### 4.1 Từ vựng
- Comment `//` và `/* */`; khoảng trắng tùy ý.
- Identifier thường `[A-Za-z_][A-Za-z0-9_$]*` và **escaped identifier** `\name ` (kết thúc bằng khoảng trắng). Escaped identifier giữ nguyên văn bản trong tên.
- Số: `1'b0`, `1'b1`, `N'bxxx`, `N'hxx`, `N'dxx`, số thập phân không kích thước (chỉ trong range và parameter). Giá trị `x`/`z` trong hằng → lỗi `NET-E05` ở P0.
- Directive `` `timescale `` và `` `celldefine``/`` `endcelldefine`` được bỏ qua. Mọi directive khác → `NET-E01`.

### 4.2 Văn phạm (EBNF rút gọn)
```
file        ::= { module }
module      ::= "module" ident [ "(" [ port_list ] ")" ] ";" { item } "endmodule"
port_list   ::= ident { "," ident }                         (kiểu Verilog-1995)
              | ansi_port { "," ansi_port }                 (kiểu ANSI)
ansi_port   ::= dir [ "wire" ] [ range ] ident
item        ::= dir [ "wire" ] [ range ] ident_list ";"
              | "wire" [ range ] ident_list ";"
              | "assign" lvalue "=" expr { "," lvalue "=" expr } ";"
              | instance
dir         ::= "input" | "output" | "inout"
range       ::= "[" int ":" int "]"
instance    ::= ident [ "#" "(" named_param { "," named_param } ")" ]
                ident [ range ] "(" [ named_conn { "," named_conn } ] ")" ";"
named_param ::= "." ident "(" int ")"
named_conn  ::= "." ident "(" [ expr ] ")"
lvalue      ::= net_ref | "{" net_ref { "," net_ref } "}"
expr        ::= net_ref | const | "{" expr { "," expr } "}" | "{" int "{" expr "}" "}"
net_ref     ::= ident [ "[" int "]" | range ]
```
- `assign` chỉ cho phép **nối dây** (alias, concatenation, replication, hằng). Biểu thức có toán tử (`&`, `|`, `?:`…) → `NET-E01` ở P0.
- Instance **PHẢI** dùng kết nối theo tên. Kết nối theo vị trí → `NET-E01`.
- Mảng instance (`ident [range]`) được chấp nhận; bit của kết nối được phân phối theo chuẩn IEEE 1364 §12.1.3.5 nếu độ rộng khớp, nếu không → `NET-E04`.
- Module trong netlist có thể instance module khác (hierarchy). Định nghĩa đệ quy → `NET-E06`.

### 4.3 Thư viện cell nguyên thủy `q3_*` (tích hợp sẵn)
Các cell sau luôn tồn tại, không cần Liberty. Tên port cố định. Tất cả port là 1 bit trừ khi ghi khác.

**Tổ hợp**
| Cell | Port | Chức năng |
|---|---|---|
| `q3_tie0`, `q3_tie1` | `Y` | Hằng 0 / 1 |
| `q3_buf`, `q3_inv` | `A`, `Y` | `Y = A`, `Y = !A` |
| `q3_and2`, `q3_or2`, `q3_xor2`, `q3_nand2`, `q3_nor2`, `q3_xnor2` | `A`, `B`, `Y` | Cổng 2 input |
| `q3_and3`, `q3_or3`, `q3_and4`, `q3_or4` | `A`,`B`,`C`[,`D`], `Y` | Cổng 3/4 input |
| `q3_mux2` | `A`, `B`, `S`, `Y` | `Y = S ? B : A` |

**Tuần tự**
| Cell | Port | Chức năng |
|---|---|---|
| `q3_dff` | `CK`, `D`, `Q` | Flop cạnh lên |
| `q3_dffn` | `CKN`, `D`, `Q` | Flop cạnh xuống |
| `q3_dffr` | `CK`, `D`, `RN`, `Q` | Reset async mức thấp về 0 |
| `q3_dffs` | `CK`, `D`, `SN`, `Q` | Set async mức thấp về 1 |
| `q3_dffrs` | `CK`, `D`, `RN`, `SN`, `Q` | Reset + set async (RN ưu tiên) |
| `q3_dffe` | `CK`, `D`, `E`, `Q` | Flop có enable: `Q⁺ = E ? D : Q` |
| `q3_dffre` | `CK`, `D`, `E`, `RN`, `Q` | Enable + reset async |
| `q3_latch` | `G`, `D`, `Q` | Latch trong suốt khi `G=1` |
| `q3_latchn` | `GN`, `D`, `Q` | Latch trong suốt khi `GN=0` |

**Clock và CDC**
| Cell | Port | Chức năng |
|---|---|---|
| `q3_icg` | `CK`, `E`, `TE`, `GCK` | Integrated clock gate: `GCK = CK & latch(E|TE)` |
| `q3_clkmux2` | `A`, `B`, `S`, `Y` | Mux clock (ngữ nghĩa như `q3_mux2`, đánh dấu là cell clock) |
| `q3_syncn #(.N(n))` | `CK`, `D`, `Q`, [`RN`] | Synchronizer thư viện `n` tầng (2 ≤ n ≤ 8), `RN` tùy chọn |

| Mã | Yêu cầu |
|---|---|
| P0-NET-01 | Parser **PHẢI** báo lỗi đầu tiên và tối đa 100 lỗi tiếp theo cho mỗi file, mỗi lỗi có file:dòng:cột, rồi dừng trước phân tích |
| P0-NET-02 | Tên module/cell không có định nghĩa, không phải `q3_*`, không có trong Liberty và không khai báo `blackbox` → `NET-E02` |
| P0-NET-03 | Port kết nối không tồn tại trên cell/module → `NET-E04` |
| P0-NET-04 | Mọi tên (module, instance, net, port) **PHẢI** được giữ nguyên văn bản gốc trong S-IR và report |

---

## 5. Liberty subset

Mục đích duy nhất: biết cell thư viện nào là flop/latch/ICG/tổ hợp và vai trò từng chân, để ánh xạ về ngữ nghĩa `q3_*`.

### 5.1 Cú pháp được đọc
Cấu trúc nhóm `name (args) { ... }`, thuộc tính đơn `attr : value ;`, thuộc tính phức `attr (args) ;`, comment `/* */`, nối dòng `\`. Nhóm và thuộc tính không liệt kê dưới đây được **bỏ qua có kiểm tra cú pháp**.

| Nhóm / thuộc tính | Dùng để |
|---|---|
| `library(name)` | Gốc |
| `cell(name)` | Định nghĩa cell |
| `pin(name)`, `bus(name)` + `bus_type` | Chân; `direction : input/output/inout` |
| `pin.clock : true` | Chân clock |
| `pin.function : "expr"` | Hàm tổ hợp của output |
| `ff(IQ, IQN) { clocked_on; next_state; clear; preset; clear_preset_var1 }` | Flop |
| `latch(IQ, IQN) { enable; data_in; clear; preset }` | Latch |
| `clock_gating_integrated_cell : "latch_posedge..."` + `clock_gate_enable_pin`, `clock_gate_test_pin`, `clock_gate_clock_pin`, `clock_gate_out_pin` | ICG |
| `statetable` | Không hỗ trợ ở P0 → cell coi là blackbox, cảnh báo `LIB-W02` |

### 5.2 Biểu thức `function`
Toán tử Liberty: `!` và `'` (hậu tố) là NOT; `&`, `*` và đặt cạnh nhau là AND; `|`, `+` là OR; `^` là XOR; ngoặc `()`; hằng `0`/`1`. Biểu thức được parse thành cây tổ hợp nội bộ (nút trung gian là nút logic không tên, định danh theo quy tắc L6).

| Mã | Yêu cầu |
|---|---|
| P0-LIB-01 | Cell có `ff` với `clocked_on` là hàm 1 biến (có thể đảo) **PHẢI** ánh xạ thành flop có cạnh tương ứng; `next_state` là hàm tổ hợp của các chân vào; `clear`/`preset` là reset/set async |
| P0-LIB-02 | `clocked_on` là hàm nhiều biến → cell coi là flop với clock "dẫn xuất", cảnh báo `LIB-W01` |
| P0-LIB-03 | Lỗi cú pháp Liberty → `LIB-E01` (file:dòng:cột) |
| P0-LIB-04 | Cell trùng tên giữa nhiều file Liberty → dùng định nghĩa đầu tiên, cảnh báo `LIB-W03` |

---

## 6. SDC subset

### 6.1 Bộ thông dịch Tcl-subset
Tự viết. Hỗ trợ:
- Lệnh tách bởi xuống dòng hoặc `;`; nối dòng `\`; comment `#` ở đầu lệnh.
- Từ trong `{ }` (không thay thế), `" "` (có thay thế), thay thế biến `$name`, `${name}`, thay thế lệnh `[ ... ]`.
- Lệnh Tcl: `set`, `unset`, `expr` (số nguyên/thực, `+ - * / % ( ) == != < <= > >= && || !`), `if/elseif/else`, `foreach`, `list`, `llength`, `lindex`, `concat`, `puts` (ghi vào log).
- `proc` **không** hỗ trợ ở P0 → lỗi hoặc cảnh báo tùy `sdc_mode`.

### 6.2 Truy vấn đối tượng
`get_ports`, `get_pins`, `get_nets`, `get_cells`, `get_clocks` với đối số là mẫu glob (`*`, `?`, `[abc]`) áp lên **tên hierarchy đầy đủ**, phân cách hierarchy `/` (SDC) tương đương `.` nội bộ. Tùy chọn `-hierarchical` được chấp nhận. Kết quả là collection có thứ tự xác định (sắp theo stable id).

### 6.3 Lệnh ràng buộc
| Lệnh | Tùy chọn được hỗ trợ | Ngữ nghĩa P0 |
|---|---|---|
| `create_clock` | `-name`, `-period`, `-waveform {r f}`, `-add`, đối tượng port/pin/net | Tạo clock gốc |
| `create_generated_clock` | `-name`, `-source`, `-master_clock`, `-divide_by`, `-multiply_by`, `-invert`, `-combinational`, `-add`, đối tượng | Clock dẫn xuất cùng gốc với master; tỷ lệ = multiply/divide |
| `set_clock_groups` | `-asynchronous`, `-logically_exclusive`, `-physically_exclusive`, `-group` (≥ 2), `-name` | Đặt quan hệ giữa các nhóm |
| `set_case_analysis` | `0`/`1`, đối tượng port/pin | Hằng số cho SCCP |
| `set_false_path`, `set_max_delay`, `set_min_delay`, `set_multicycle_path`, `set_input_delay`, `set_output_delay`, `set_clock_uncertainty`, `set_clock_latency`, `set_load`, `set_driving_cell` | mọi tùy chọn | **Bỏ qua** có ghi info `SDC-I01` (không ảnh hưởng CDC ở P0) |

| Mã | Yêu cầu |
|---|---|
| P0-SDC-01 | Lỗi cú pháp → `SDC-E01`; lệnh không hỗ trợ → `SDC-E02` (strict) hoặc `SDC-W03` (lenient) |
| P0-SDC-02 | Mẫu glob không khớp đối tượng nào → `SDC-W01` |
| P0-SDC-03 | Hai lệnh đặt quan hệ mâu thuẫn cho cùng cặp clock → `SDC-W02`; lệnh sau thắng |
| P0-SDC-04 | `-period` ≤ 0, `-divide_by` < 1 → `SDC-E03` |

---

## 7. Ràng buộc CDC riêng (`.q3cdc`)

Dùng cùng bộ thông dịch Tcl-subset và cùng truy vấn đối tượng. Lệnh P0:

| Lệnh | Ví dụ | Ngữ nghĩa |
|---|---|---|
| `q3_cdc_static` | `q3_cdc_static [get_nets cfg_mode*]` | Net/port quasi-static: crossing xuất phát từ đây được báo `CDC-Q01` (info), không phải vi phạm |
| `q3_cdc_input_domain` | `q3_cdc_input_domain -clock clk_a [get_ports din*]` | Gán miền clock cho input port |
| `q3_cdc_sync_cell` | `q3_cdc_sync_cell -stages 3 -clock CK -data D -output Q SYNC3X1` | Khai báo cell thư viện là synchronizer hoàn chỉnh |
| `q3_cdc_min_sync_stages` | `q3_cdc_min_sync_stages -to clk_fast 3` | Ghi đè `min_sync_stages` cho miền đích |

| Mã | Yêu cầu |
|---|---|
| P0-CDC-01 | Lệnh `q3_cdc_*` sai tùy chọn hoặc tham chiếu clock không tồn tại → `CON-E01` |
| P0-CDC-02 | Đối tượng khai báo `static` được ghi vào report trong mục `assumptions` (để người duyệt thấy mọi giả thiết) |

---

## 8. Ngữ nghĩa phân tích

### 8.1 S-IR
- Đồ thị hai phía **cell–net**. Mỗi instance cell (sau khi phân giải hierarchy) là một nút cell; mỗi bit net là một nút net. Cạnh nối chân cell với net.
- Lưu dạng CSR: mảng `offsets: Vec<u32>`, `targets: Vec<u32>` cho cả hai chiều (net → các chân tải, chân → net). Thuộc tính lưu dạng SoA.
- **P0 dựng S-IR đã phân giải instance** (mỗi instance một bản sao cell), kèm cây instance để giữ hierarchy và tên. Phân đoạn theo (module, parameter) để tăng dần là việc của P1 (mục 13).
- Bus được tách bit: net `data[7:0]` thành 8 nút tên `data[0]`…`data[7]`.
- Alias do `assign a = b;` hoặc nối port: các bit được hợp nhất thành một nút net vật lý; **mọi tên alias được giữ** trong danh sách tên của nút, tên chính là tên ở mức hierarchy cao nhất (nếu bằng nhau thì theo thứ tự từ điển).

| Mã | Yêu cầu |
|---|---|
| P0-SIR-01 | Không xóa cell, net, pin, port nào (L2). Cell không tải, net treo được giữ và đánh dấu |
| P0-SIR-02 | Net có > 1 driver → `NET-E03`; net không driver nhưng có tải → `NET-W01` (giá trị coi là không xác định) |
| P0-SIR-03 | Vòng tổ hợp (cycle không đi qua phần tử tuần tự) → `NET-W02`, liệt kê một chu trình đại diện |
| P0-SIR-04 | Mỗi nút có source location (file, dòng, cột) của khai báo hoặc instance tạo ra nó |
| P0-SIR-05 | Định danh ổn định của nút **PHẢI** được suy từ đường dẫn tên hierarchy (không từ dòng/cột, không từ thứ tự đọc file) |

### 8.2 Hằng số (SCCP)
- Nguồn hằng: `q3_tie0/1`, hằng trong `assign`/kết nối, `set_case_analysis`.
- Lan truyền qua cell tổ hợp theo bảng chân trị 3 trị {0, 1, ⊤} (⊤ = không hằng). Mux với select hằng chỉ lan truyền nhánh được chọn.
- Không lan truyền qua phần tử tuần tự ở P0 (flop luôn coi là ⊤ ở output).
- Giá trị hằng chỉ là **chú thích** trên nút (L4); đồ thị không đổi.

### 8.3 Suy luận clock
**Nguồn clock:** đối tượng của `create_clock`/`create_generated_clock`. Nếu chân clock của một phần tử tuần tự truy ngược về một input port hoặc output của flop mà không có clock khai báo, tool tạo **clock suy luận** tên `inferred:<tên-đối-tượng>` và cảnh báo `CLK-W05`.

**Lan truyền clock** (forward, worklist tới điểm bất động) qua:
| Cell | Hành vi |
|---|---|
| `q3_buf`, cell Liberty có `function` là 1 biến | Giữ clock, giữ cực |
| `q3_inv`, hàm NOT 1 biến | Giữ clock, đảo cực |
| `q3_icg`, ICG Liberty | Clock ra = clock vào, đánh dấu `gated` |
| `q3_mux2`, `q3_clkmux2` | Hợp các clock của những nhánh không bị SCCP loại; select hằng thì chỉ lấy một nhánh |
| Cổng tổ hợp khác (AND/OR/XOR…) có ≥ 1 input mang clock | Hợp các clock, đánh dấu `derived`, cảnh báo `CLK-W02` |
| Phần tử tuần tự | Dừng (output flop không mang clock trừ khi có `create_generated_clock` đặt tại đó) |

**Gán miền cho phần tử tuần tự:** miền của flop = tập clock đến chân clock của nó, kèm cạnh hiệu dụng (cạnh của cell xor cực lan truyền). Tập rỗng → `CLK-E01`. Tập ≥ 2 → `CLK-W03` (flop đa clock; mọi cặp vẫn được kiểm tra).

**Clock dùng làm data:** net mang clock đi tới chân data (`D`, `E`, `S` của mux trong cone data…) của phần tử tuần tự → `CLK-W01`.

### 8.4 Quan hệ clock
Hai clock `a`, `b` có một trong các quan hệ: `same`, `synchronous`, `asynchronous`, `exclusive`.
1. Mỗi clock có gốc: clock gốc là chính nó; generated clock có gốc của master. Dùng union-find có trọng số để lưu tỷ lệ hữu tỷ `p/q` so với gốc (Brainstorm §3.2).
2. `set_clock_groups` ghi đè: `-asynchronous` → `asynchronous`; `-logically/physically_exclusive` → `exclusive`.
3. Không có ghi đè: cùng gốc → `synchronous` (hoặc `same` nếu cùng clock); khác gốc → theo `default_clock_relation`.
4. Clock suy luận khác gốc với mọi clock khai báo → `asynchronous`.
5. Input port: miền theo `q3_cdc_input_domain`; nếu không khai báo và `input_default_domain = asynchronous` thì là miền ảo `async_input:<port>` bất đồng bộ với mọi clock; nếu `none` thì input không tạo crossing nhưng bị cảnh báo `INP-W01`.

Crossing chỉ được xét giữa cặp có quan hệ `asynchronous`. Cặp `exclusive` không bao giờ tạo crossing. Cặp `synchronous` khác tần số **không** là crossing ở P0 (được ghi info `CLK-I02` để P1 kiểm tra multicycle).

### 8.5 Miền reset (thông tin)
Chân reset/set async (`RN`, `SN`, `clear`, `preset` Liberty) được truy ngược qua buf/inv/cổng tổ hợp tới nguồn (input port hoặc output flop). Mỗi nguồn + cực là một miền reset. P0 chỉ báo `RST-I01` (danh sách miền reset và số flop mỗi miền). Cone của chân reset async **không** tham gia trích crossing CDC ở P0 (để P2/RDC).

### 8.6 Trích crossing
**Chân data** của phần tử tuần tự: `D`, `E` (flop enable), `next_state` inputs (Liberty), `D`/`G`... với latch thì `D`. Chân clock và chân reset async không phải chân data.

**Cone fanin** của chân data `p` của phần tử đích `d`: tập nút đi ngược từ `p` qua cell tổ hợp, dừng tại output của phần tử tuần tự, input port, blackbox output, hoặc hằng. Nhánh mux bị SCCP loại không thuộc cone.

**Định nghĩa:** crossing là cặp `(s, d)` với `s` là phần tử tuần tự hoặc input port trong cone của một chân data của `d`, và quan hệ(miền(s), miền(d)) = `asynchronous` cho ít nhất một cặp clock.

**Thuật toán (2 pha, Brainstorm §3.1):**
1. *Lọc nhanh:* lan truyền forward một bitset "tập clock nguồn" trên mạng tổ hợp (join = OR). Chỉ những `d` có bitset ở chân data chứa clock bất đồng bộ với miền của `d` mới đi tiếp.
2. *Duyệt ngược:* với mỗi `d` qua lọc, DFS ngược cone với mảng `visited` đánh dấu theo epoch (`u32`), thu các nguồn `s`. Kết quả sắp theo stable id.

| Mã | Yêu cầu |
|---|---|
| P0-XNG-01 | Mọi crossing đúng định nghĩa **PHẢI** được liệt kê (không bỏ sót). Kiểm bằng oracle chậm liệt kê đường đi trên corpus |
| P0-XNG-02 | Crossing từ nguồn khai báo `static` được ghi `CDC-Q01` thay vì xét sync |
| P0-XNG-03 | Output blackbox trong cone → nguồn miền `unknown`, cảnh báo `NET-W04`, coi như bất đồng bộ |

### 8.7 Nhận diện synchronizer (P0)
Phần tử `d` nhận crossing được gọi là **tầng 1** nếu là flop (không phải latch). Chuỗi đồng bộ `d = f₁ → f₂ → … → fₖ` được công nhận là **NFF** khi:
1. **S1 – cùng miền:** mọi `fᵢ` có cùng tập clock và cùng cạnh hiệu dụng.
2. **S2 – nối thẳng:** chân `D` của `fᵢ₊₁` nối tới `Q` của `fᵢ` chỉ qua `q3_buf`/buffer Liberty (không inverter, không logic).
3. **S3 – không rẽ nhánh:** `Q` của `fᵢ` (với `i < k`) chỉ có đúng một tải là `fᵢ₊₁` (tính qua buffer).
4. **S4 – không enable:** `f₁…fₖ₋₁` không dùng chân `E` (hoặc `E` là hằng 1 theo SCCP).
5. **S5 – đủ tầng:** `k ≥ min_sync_stages` của miền đích.
6. Reset async trên các tầng được phép.

Ngoài ra `d` là instance `q3_syncn` hoặc cell khai báo bằng `q3_cdc_sync_cell` thì là synchronizer hoàn chỉnh với `k = N` (vẫn áp S5).

**Phân loại crossing đích `d`:**
| Tình huống | Rule |
|---|---|
| Chuỗi NFF đủ S1–S5 và cone tầng 1 chỉ gồm buffer/inverter từ đúng 1 nguồn | `CDC-S01` info, verdict `SAFE_STRUCT` |
| Chuỗi đủ S1–S4 nhưng `k < min` | `CDC-S02` |
| Đủ S1, S2, S4, S5 nhưng vi phạm S3 (Q tầng giữa có tải khác) | `CDC-S03` |
| Giữa các tầng có logic (vi phạm S2) | `CDC-S04` |
| Tầng 1 là latch, hoặc vi phạm S4 | `CDC-U02` (scheme không được P0 nhận diện; P1 sẽ nhận diện MCP/enable) |
| Không có chuỗi nào (Q của `d` đi thẳng vào logic) | `CDC-U01` |
| Cone tầng 1 có logic tổ hợp khác buffer/inverter | `CDC-G01` (thêm vào phân loại chuỗi ở trên) |
| Cone tầng 1 có nguồn từ ≥ 2 miền clock khác nhau | `CDC-M01` |
| Một nguồn `s` đi vào ≥ 2 tầng-1 khác nhau cùng miền đích | `CDC-D01` (divergence) |

### 8.8 Nhóm theo bus (P0)
Crossing được gom nhóm theo khóa `(tên cơ sở nguồn, tên cơ sở đích, miền nguồn, miền đích, rule)`, trong đó tên cơ sở bỏ chỉ số bit cuối `[i]`. Mỗi nhóm có id ổn định (hash 128 bit của khóa) và danh sách bit. Gom nhóm theo hash cone là P1.

---

## 9. Danh mục rule P0

Mức độ: `error` (vi phạm phải xử lý), `warning` (cần xem xét), `info` (thông tin). Lỗi đầu vào (`*-E*` của INP/NET/LIB/SDC/CON) dừng phân tích.

| Rule | Mức | Mô tả |
|---|---|---|
| **Đầu vào** | | |
| INP-E01 | error | Manifest sai cú pháp/ngữ nghĩa |
| INP-E02 | error | File tham chiếu không tồn tại / không đọc được |
| INP-W01 | warning | Input port không có miền (với `input_default_domain none`) tham gia cone data |
| INP-W02 | warning | Đường dẫn chỉ khác chữ hoa/thường |
| NET-E01 | error | Lỗi cú pháp netlist hoặc cấu trúc ngoài subset |
| NET-E02 | error | Module/cell không có định nghĩa |
| NET-E03 | error | Net nhiều driver |
| NET-E04 | error | Port không tồn tại hoặc độ rộng không khớp |
| NET-E05 | error | Hằng chứa `x`/`z` |
| NET-E06 | error | Hierarchy đệ quy |
| NET-W01 | warning | Net không driver nhưng có tải |
| NET-W02 | warning | Vòng tổ hợp |
| NET-W03 | warning | Port `inout` (coi như input + output, không phân tích tri-state) |
| NET-W04 | warning | Output blackbox đi vào cone data của phần tử tuần tự |
| NET-I01 | info | Phần tử tuần tự không có tải (giữ lại theo L2) |
| LIB-E01 | error | Lỗi cú pháp Liberty |
| LIB-W01 | warning | `clocked_on` nhiều biến |
| LIB-W02 | warning | `statetable` không hỗ trợ → cell là blackbox |
| LIB-W03 | warning | Cell trùng tên giữa các file |
| SDC-E01 | error | Lỗi cú pháp SDC/Tcl |
| SDC-E02 | error | Lệnh không hỗ trợ (strict) |
| SDC-E03 | error | Giá trị tham số không hợp lệ |
| SDC-W01 | warning | Mẫu không khớp đối tượng |
| SDC-W02 | warning | Quan hệ clock mâu thuẫn |
| SDC-W03 | warning | Lệnh không hỗ trợ (lenient) |
| SDC-I01 | info | Lệnh bị bỏ qua vì không ảnh hưởng CDC ở P0 |
| CON-E01 | error | Lệnh `q3_cdc_*` sai |
| **Clock** | | |
| CLK-E01 | error | Phần tử tuần tự không có clock |
| CLK-W01 | warning | Clock dùng làm data |
| CLK-W02 | warning | Clock qua logic tổ hợp (clock dẫn xuất) |
| CLK-W03 | warning | Phần tử tuần tự có ≥ 2 clock |
| CLK-W05 | warning | Clock suy luận (không khai báo trong SDC) |
| CLK-I01 | info | Danh sách clock, gốc, tỷ lệ, số phần tử mỗi miền |
| CLK-I02 | info | Đường dữ liệu giữa hai clock đồng bộ khác tần số |
| **Reset** | | |
| RST-I01 | info | Danh sách miền reset async và số phần tử mỗi miền |
| **CDC** | | |
| CDC-U01 | error | Crossing không có synchronizer |
| CDC-U02 | error | Crossing đi vào cấu trúc chưa được nhận diện ở P0 (latch, enable) |
| CDC-S01 | info | Synchronizer NFF / cell sync được công nhận (`SAFE_STRUCT`) |
| CDC-S02 | error | Synchronizer thiếu tầng |
| CDC-S03 | error | Tầng giữa của synchronizer có tải khác |
| CDC-S04 | error | Logic giữa các tầng synchronizer |
| CDC-G01 | error | Logic tổ hợp trước tầng 1 (nguy cơ glitch) |
| CDC-M01 | error | Nguồn từ nhiều miền hội tụ vào một tầng 1 |
| CDC-D01 | warning | Một nguồn được đồng bộ ở nhiều synchronizer cùng miền đích (divergence) |
| CDC-Q01 | info | Crossing từ nguồn quasi-static (giả thiết của người dùng) |

---

## 10. Verdict và bằng chứng P0
| Verdict | Khi nào | Bằng chứng ghi trong report |
|---|---|---|
| `VIOLATION` | Có finding mức `error` thuộc nhóm CDC | Rule id, đối tượng, cone tóm tắt (danh sách nút trên đường nguồn → đích) |
| `SAFE_STRUCT` | `CDC-S01` | Template `nff` hoặc `lib_sync`, số tầng, danh sách flop của chuỗi |
| `ASSUMED` | `CDC-Q01` | Lệnh `q3_cdc_static` và vị trí khai báo |
| `REVIEW` | Chỉ có warning | Rule id |

Chứng minh template bằng formal là P3; ở P0 `SAFE_STRUCT` dựa trên định nghĩa cấu trúc mục 8.7.

---

## 11. CLI

```
q3acdc check   <manifest> [--json <file>] [--text <file>] [--threads <n>] [--quiet]
q3acdc parse   <manifest>                     # chỉ đọc + kiểm tra đầu vào
q3acdc dump    <manifest> --what <clocks|domains|crossings|sir> [--json <file>]
q3acdc rules                                  # in danh mục rule
q3acdc version                                # phiên bản, build id, nền tảng
```
- CLI parser tự viết (không crate ngoài). `--help` cho mỗi lệnh.
- `--threads 0` (mặc định) = `std::thread::available_parallelism()`.

**Mã thoát**
| Mã | Ý nghĩa |
|---|---|
| 0 | Không có finding mức error |
| 1 | Có finding mức error thuộc nhóm CLK/CDC |
| 2 | Lỗi đầu vào (INP/NET/LIB/SDC/CON mức error) |
| 3 | Lỗi nội bộ (panic được bắt, bug) |
| 4 | Hết tài nguyên (bộ nhớ/thời gian theo giới hạn người dùng) |

---

## 12. Report

### 12.1 Text (stdout)
Tóm tắt: số clock, số miền, số phần tử tuần tự mỗi miền, số crossing, số nhóm, số finding theo mức; sau đó finding mức error/warning theo nhóm, mỗi dòng `RULE  severity  group  nguồn -> đích  (file:dòng)`.

### 12.2 JSON (định dạng `q3acdc-report` phiên bản 1)
JSON writer tự viết. Đối tượng gốc:
```json
{
  "format": "q3acdc-report", "format_version": 1,
  "tool": { "name": "q3acdc", "version": "0.1.0", "build_id": "<hex128>" },
  "inputs": [ { "kind": "netlist", "path": "netlist/chip_top.v", "fingerprint": "<hex128>" } ],
  "options": { "min_sync_stages": 2, "default_clock_relation": "asynchronous" },
  "assumptions": [ { "kind": "static", "object": "u_cfg.mode_q[0]", "source": "constr/a.q3cdc:3:1" } ],
  "clocks": [ { "name": "clk_a", "root": "clk_a", "ratio": "1/1", "period_ps": 10000,
                "source": "constr/a.sdc:1:1", "sequential_count": 1200 } ],
  "clock_relations": [ { "a": "clk_a", "b": "clk_b", "relation": "asynchronous", "reason": "default" } ],
  "reset_domains": [ { "source": "rst_n", "polarity": "low", "sequential_count": 1400 } ],
  "crossings": [ { "id": "<hex128>", "source": "u_a.data_q[3]", "dest": "u_b.s1_q[3]",
                   "source_clock": "clk_a", "dest_clock": "clk_b",
                   "verdict": "SAFE_STRUCT", "scheme": "nff", "stages": 2, "group": "<hex128>" } ],
  "groups": [ { "id": "<hex128>", "key": "u_a.data_q -> u_b.s1_q", "bits": 8, "rule": "CDC-S01" } ],
  "findings": [ { "rule": "CDC-U01", "severity": "error", "group": "<hex128>",
                  "objects": ["u_a.flag_q", "u_b.flag_q"],
                  "locations": ["netlist/chip_top.v:120:3"], "message": "..." } ],
  "stats": { "cells": 0, "nets": 0, "sequential": 0, "crossings": 0, "groups": 0 }
}
```

| Mã | Yêu cầu |
|---|---|
| P0-REP-01 | Thứ tự mọi mảng **PHẢI** xác định: sắp theo khóa chuỗi so sánh byte (clocks theo tên; crossings theo (dest, source); findings theo (rule, group, objects)) |
| P0-REP-02 | Report **KHÔNG** chứa thời gian chạy, đường dẫn tuyệt đối, tên máy, số luồng (để giống nhau từng byte). Thông tin hiệu năng ghi riêng vào `--stats <file>` |
| P0-REP-03 | Đường dẫn trong report là tương đối so với manifest, dùng `/` |
| P0-REP-04 | Số thực in theo định dạng cố định; chuỗi escape theo RFC 8259; xuống dòng `\n` |

---

## 13. Nền tảng cho compile tăng dần (đặt từ P0)

P0 không có engine truy vấn tăng dần, nhưng **PHẢI** đặt các quyết định sau để P1 không phải làm lại (theo `reports/Biên dịch tăng dần RTL nhanh.md`):

| Mã | Yêu cầu |
|---|---|
| P0-INC-01 | Định danh ổn định của nút = hàm của đường dẫn tên hierarchy (+ chỉ số trong khối cho nút trung gian), **không** phụ thuộc dòng/cột hay thứ tự file (L6) |
| P0-INC-02 | Vị trí nguồn lưu ở bảng span riêng, **không** đưa vào bất kỳ fingerprint nào |
| P0-INC-03 | Fingerprint 128 bit tự cài đặt (thuật toán hash không mật mã từ mô tả công khai), dùng cho `inputs[].fingerprint`, id crossing, id nhóm. Fingerprint đầu vào tính trên token (bỏ comment/khoảng trắng) |
| P0-INC-04 | Các pha (parse từng file, dựng S-IR, hằng số, clock, crossing, sync, report) là hàm thuần: đầu vào → đầu ra, không trạng thái toàn cục ẩn. Đây là điều kiện để biến chúng thành query ở P1 |
| P0-INC-05 | Parse các file netlist/Liberty song song theo file; kết quả hợp nhất theo thứ tự khai báo trong manifest (xác định) |

---

## 14. Kiểm chứng

### 14.1 Corpus P0 (tự viết, kết quả mong đợi viết tay)
Mỗi case gồm `case.q3acdc`, netlist, SDC/q3cdc nếu cần, và `expected.json` (danh sách `(rule, objects)` mong đợi, không cần các trường khác). Test so khớp tập finding chính xác (không thiếu, không thừa).

| Case | Nội dung | Kỳ vọng |
|---|---|---|
| C01 | 1 clock, không crossing | 0 finding CDC |
| C02 | 2 clock async, 2FF đúng | CDC-S01 |
| C03 | 2 clock async, không sync | CDC-U01 |
| C04 | 3FF với `min_sync_stages 3` | CDC-S01 |
| C05 | 2FF với `min_sync_stages 3` | CDC-S02 |
| C06 | AND trước tầng 1 | CDC-G01 |
| C07 | Q tầng 1 có thêm tải | CDC-S03 |
| C08 | Inverter giữa tầng 1 và 2 | CDC-S04 |
| C09 | Hai miền nguồn hội tụ vào tầng 1 | CDC-M01, CDC-G01 |
| C10 | Một nguồn vào 2 synchronizer | CDC-D01 (+ 2×CDC-S01) |
| C11 | Bus 8 bit qua 2FF | 1 nhóm, 8 crossing, CDC-S01 |
| C12 | `q3_syncn #(.N(2))` | CDC-S01 (`lib_sync`) |
| C13 | Cell Liberty khai báo `q3_cdc_sync_cell` | CDC-S01 |
| C14 | Generated clock /2 cùng gốc | Không crossing, CLK-I02 |
| C15 | `set_clock_groups -asynchronous` giữa 2 generated clock cùng gốc | Crossing được xét |
| C16 | `-physically_exclusive` | Không crossing |
| C17 | Clock mux + `set_case_analysis` chọn 1 nhánh | Flop chỉ có 1 clock |
| C18 | Clock mux không case analysis | CLK-W03 |
| C19 | Clock qua AND | CLK-W02 |
| C20 | Clock vào chân D | CLK-W01 |
| C21 | Flop không clock | CLK-E01 |
| C22 | Clock không khai báo (từ input port) | CLK-W05 |
| C23 | Input port không có miền, mặc định async | CDC-U01 từ port |
| C24 | `q3_cdc_input_domain` cùng miền đích | Không crossing |
| C25 | `q3_cdc_static` | CDC-Q01 |
| C26 | Tầng 1 là `q3_dffe` | CDC-U02 |
| C27 | Tầng 1 là latch | CDC-U02 |
| C28 | Hierarchy 3 cấp, tên escaped | Tên trong report đúng nguyên văn |
| C29 | Net nhiều driver | NET-E03, mã thoát 2 |
| C30 | Vòng tổ hợp | NET-W02 |
| C31 | Flop không tải | NET-I01 (không bị xóa) |
| C32 | Reset async 2 nguồn | RST-I01 với 2 miền |
| C33 | Blackbox output vào cone | NET-W04 + crossing `unknown` |
| C34 | SDC dùng `foreach`, biến, `[get_ports ...]` | Clock đúng |
| C35 | Lệnh SDC không hỗ trợ (strict / lenient) | SDC-E02 / SDC-W03 |
| C36 | Lỗi cú pháp netlist | NET-E01 với dòng:cột đúng |

### 14.2 Kiểm thử bổ sung
| Mã | Yêu cầu |
|---|---|
| P0-VER-01 | **Oracle chậm:** bản trích crossing ngây thơ (liệt kê mọi đường đi) chạy trên mọi case corpus và trên netlist ngẫu nhiên ≤ 2.000 cell; tập crossing phải trùng engine nhanh |
| P0-VER-02 | **Metamorphic:** đổi tên toàn bộ (song ánh), xáo trộn thứ tự khai báo/instance/file, flatten một cấp hierarchy → tập finding tương ứng phải bằng nhau (sau khi ánh xạ tên) |
| P0-VER-03 | **Đột biến:** sinh tự động trên thiết kế sạch: bỏ 1 tầng sync, thêm cổng trước tầng 1, thêm tải tầng giữa, đổi clock tầng 2 → mỗi đột biến phải sinh đúng rule tương ứng |
| P0-VER-04 | **Fuzz parser:** netlist/Liberty/SDC ngẫu nhiên và hỏng → không panic, không treo; luôn ra mã thoát 0/1/2 |
| P0-VER-05 | **Tất định:** chạy `--threads 1` và `--threads N` → JSON giống nhau từng byte |

### 14.3 Benchmark
Bộ sinh netlist tổng hợp tự viết (`q3acdc-bench gen`): tham số số cell, số miền clock, tỷ lệ crossing, tỷ lệ sync đúng/sai, độ sâu hierarchy. Kết quả mong đợi do bộ sinh biết trước (dùng như oracle).

| Chỉ tiêu (đề xuất, sẽ hiệu chỉnh sau đo thực tế) | Mục tiêu |
|---|---|
| Netlist 1M cell, 8 miền, 8 luồng — tổng thời gian `check` | ≤ 3 s |
| Cùng thiết kế, 1 luồng | ≤ 10 s |
| Bộ nhớ đỉnh | ≤ 300 byte/cell (S-IR ≤ 100 byte/cell) |
| Tốc độ parse netlist | ≥ 100 MB/s/luồng |

---

## 15. Nền tảng, build, CI

| Mã | Yêu cầu |
|---|---|
| P0-PLT-01 | CI chạy trên Windows x86-64, Ubuntu x86-64, Ubuntu arm64, macOS arm64, macOS x86-64: build, `cargo test`, corpus, benchmark nhỏ |
| P0-PLT-02 | Mỗi job CI xuất hash SHA-256 của report JSON của mọi case; job tổng hợp **PHẢI** kiểm hash giống nhau trên mọi nền tảng |
| P0-PLT-03 | Profile `release`: `lto = "fat"`, `codegen-units = 1`, `panic = "abort"` cho binary phát hành (panic vẫn được bắt ở ranh giới để trả mã thoát 3 trong bản test) |
| P0-PLT-04 | Windows: static CRT. Linux: thêm bản CLI `x86_64-unknown-linux-musl`. macOS: build arm64 và x86-64 (universal ở P4) |
| P0-PLT-05 | Không dùng API riêng OS trong logic phân tích; mã phụ thuộc OS nằm trong `q3acdc-base::os` |
| P0-PLT-06 | `cargo clippy -D warnings` và `cargo fmt --check` bắt buộc trong CI |

---

## 16. Cấu trúc workspace P0

```
Q3ACDC/
  Cargo.toml                 workspace, [profile.release] như P0-PLT-03
  crates/
    q3acdc-base/             bitset, CSR, interner, arena, hash128, sha256, thread pool, os
    q3acdc-text/             lexer helpers, JSON writer/reader, CLI parser, diagnostics
    q3acdc-netlist/          parser netlist cấu trúc + thư viện q3_* + parser Liberty
    q3acdc-sdc/              thông dịch Tcl-subset, SDC, q3cdc
    q3acdc-sir/              dựng S-IR, alias, kiểm tra driver/loop
    q3acdc-domain/           SCCP, clock, quan hệ clock, reset (info)
    q3acdc-cdc/              trích crossing, nhận diện sync, phân loại, nhóm
    q3acdc-report/           rule catalog, text/JSON report
    q3acdc-app/              binary `q3acdc`
    q3acdc-bench/            bộ sinh netlist + oracle (không phát hành)
  corpus/p0/C01..C36/
  tests/                     chạy corpus, oracle, metamorphic, đột biến, fuzz
```
Phụ thuộc giữa crate chỉ đi từ dưới lên theo thứ tự liệt kê. Ghi chú: Brainstorm §1 đặt nhận diện sync trong `q3acdc-match` (tree automaton, P1); P0 dùng nhận diện thủ công trong `q3acdc-cdc`, sẽ thay bằng `q3acdc-match` ở P1 với cùng kết quả trên corpus.

---

## 17. Tiêu chí hoàn thành P0

1. 36/36 case corpus khớp `expected.json` trên cả 5 cấu hình nền tảng, hash report giống nhau.
2. P0-VER-01…05 đều qua.
3. Benchmark 1M cell đạt mục tiêu mục 14.3 trên ít nhất một máy tham chiếu mỗi OS (số đo được ghi vào `docs/P0_RESULTS.md`).
4. Không dependency ngoài trong `Cargo.lock` (kiểm tự động trong CI).
5. Chủ dự án duyệt report của 5 case mẫu.
6. Hành vi mặc định đúng các quyết định D1–D5 ở mục 18.

---

## 18. Quyết định của chủ dự án (đã chốt 2026-12-07)
| # | Câu hỏi | Quyết định |
|---|---|---|
| D1 | Hai clock khác gốc, SDC không khai báo quan hệ | Mặc định `asynchronous` (option `default_clock_relation` vẫn cho đổi) |
| D2 | Input port không khai báo miền | Mặc định `asynchronous` (option `input_default_domain` vẫn cho đổi) |
| D3 | Inverter giữa các tầng sync | Không cho phép; là vi phạm `CDC-S04` |
| D4 | Waiver | Không có ở P0; làm ở P1 |
| D5 | Định dạng ràng buộc CDC | Lệnh `q3_cdc_*` ở P0; cú pháp Accellera CDC/RDC 1.0 ở P3 |
