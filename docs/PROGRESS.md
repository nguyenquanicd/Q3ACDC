# Q3ACDC — Báo cáo % hoàn thành theo mốc

Cập nhật: 2026-12-09. Mốc lấy từ lộ trình `Q3ACDC_BRAINSTORM.md` §7.

**Phạm vi (từ 2026-12-09):** chỉ Windows và Linux; bỏ macOS và bỏ chạy 100M cell. Hạng mục scale của P4 tính theo 10M cell.

**Cách tính:** mỗi hạng mục trong cột "Nội dung" của một mốc được tính 1 điểm. Xong = 1, xong một phần = 0,5, chưa làm = 0. % của mốc = tổng điểm / số hạng mục. % tổng = trung bình 5 mốc. Tiêu chí xong của mốc được ghi riêng ở cột cuối.

## Tổng quan

| Mốc | % | Đạt tiêu chí xong? | Còn lại |
|---|---|---|---|
| **P0** | **100%** | Có (corpus 100%; benchmark 1M cell; P0-VER-01…05) | — |
| **P1** | **100%** | Có (mutant 100%, metamorphic ổn định; GUI GPUI chạy được: crossing browser, source view, clock map) | — |
| **P2** | **100%** | Có (mọi `SAFE_COMB` kiểm lại được bằng DRAT) | — |
| **P3** | **100%** | Có (phân tích tăng dần có; witness xem được trong GUI GPUI) | — (IP-XACT dùng namespace tạm đến khi Accellera công bố XSD) |
| **P4** | **100%** | Có (CI qua trên Windows và Linux; ký số bằng chứng thư tự ký, chủ dự án chấp nhận) | — |
| **Tổng** | **100%** | | |

## Chi tiết từng mốc

### P0 — 100%
Workspace, reader netlist + Liberty, SDC subset, lattice domain, liệt kê crossing, nhận diện 2FF, report JSON, benchmark 1M cell: tất cả xong. Oracle chậm P0-VER-01 xong ngày 2026-12-08 (tìm và sửa 1 lỗi engine).

### P1 — 100% (8 / 8)
| Hạng mục | Điểm | Ghi chú |
|---|---|---|
| Front-end RTL Verilog-2005 + elaboration đa module | 1 | |
| DSL/tree automaton nhận diện synchronizer | 1 | File quy tắc `schemes.q3rules` biên dịch thành tree automaton bottom-up tất định; phân loại tầng đầu (hold, latch, lib_sync, nff). Giống hệt bộ nhận diện cũ trên 372 + 2.623 cell; report 1M/2M/10M giống từng byte. Độ dài chuỗi NFF vẫn đếm bằng bộ duyệt chuỗi |
| Taint metastability hợp nhất | 1 | τ có đủ 3 nguồn `meta` của §3.4: flop bắt crossing (CDC), flop nhận reset domain crossing (RDC), tầng đầu sau cone có thể glitch. Một engine σ duy nhất: R01 và RDC-C01 đều là truy vấn trên σ, khớp oracle duyệt đường (1.183 cặp RDC trên 40 netlist ngẫu nhiên). Quyết định glitch vẫn dùng ternary/SAT chính xác (§3.1). Report 1M/2M/10M giống từng byte |
| Ternary glitch | 1 | |
| Gom nhóm | 1 | |
| Waiver | 1 | |
| Report HTML | 1 | Cả SARIF |
| GUI GPUI tối thiểu (crossing browser, source view, clock map) | 1 | `q3acdc-gui` (GPUI 0.2.2, workspace riêng nên lõi vẫn chỉ dùng std). Mở manifest (chạy phân tích) hoặc report JSON. Đã chạy và kiểm tra bằng ảnh chụp trên Windows |

### P2 — 100% (4 / 4)
SAT CDCL + DRAT + `q3acdc-check`; RDC; MTBF; mở rộng SystemVerilog.

### P3 — 100% (7 / 7)
| Hạng mục | Điểm | Ghi chú |
|---|---|---|
| `q3acdc-mc` (BMC, k-induction, PDR) | 1 | |
| Formal đa clock | 1 | |
| Chứng minh template | 1 | Mỗi template (`nff:N`, 3 quy tắc hold) chứng minh một lần bằng k-induction, mọi obligation có DRAT đã kiểm; chứng thư theo hash. Crossing an toàn ghi template trong report và kế thừa bằng chứng. `q3acdc templates --out` xuất CNF + DRAT, `q3acdc-check` kiểm lại độc lập. `lib_sync` là giả định theo khai báo (không thấy bên trong cell) |
| Tóm tắt phân cấp | 1 | Cả block model (ILM) |
| Accellera CDC/RDC 1.0 | 1 | Đã tải đặc tả 1.0 (03/2026). **Xong:** định dạng Tcl (§6: đọc, kiểm tra hợp lệ, ghi). Nhập IP abstraction vào manifest (`accellera "ip.tcl"`) với kiểm tra tích hợp ACC-E20…W27. Xuất abstraction của block (`q3acdc abstract`). Kiểm tra RDC theo §5: `rdc_control`, `set_reset_group`, `internal_sync`. Sinh SVA closed-box (§8 và §5, `q3acdc sva`). Case corpus `p1/A01`: kết quả chạy abstract khớp chạy flat. Case `p1/A02`: các kịch bản RDC. IP-XACT 1685-2022 + vendor extension §7 (`q3acdc ipxact`): cấu trúc phần tử theo sơ đồ schema hình 31–37. **Bản nháp:** đặc tả không công bố namespace URI và XSD nên dùng namespace tạm `urn:q3acdc:draft:accellera-cdc:1.0`, ghi rõ trong file; thuộc tính schema §7 không chứa được giữ trong comment. SVA đã chạy trên Verilator 5.050 (case `p1/A03`): testbench hợp lệ 0 lỗi; testbench vi phạm bắt đủ 9 loại assertion đúng thời điểm. Mô phỏng phát hiện và đã sửa 2 lỗi: `[*N]` Verilator không nhận (đổi sang chuỗi `##1`); hold bỏ sót thay đổi cùng chu kỳ `en` tắt (đổi `|=>` thành `|->`) |
| GUI: schematic cone, waveform witness, waiver editor | 1 | Có trong `q3acdc-gui`: schematic cone tô màu taint, waveform của counterexample F02, waiver editor (gõ lý do, kiểm tra hợp lệ, xem trước số finding bị waive, ghi vào file `--waivers`). Thêm tab Templates hiển thị chứng thư |
| Phân tích tăng dần (tiêu chí) | 1 | `--cache` |

### P4 — 100% (3 / 3)
| Hạng mục | Điểm | Ghi chú |
|---|---|---|
| Song song | 1 | Report giống nhau từng byte với 1/4/8 luồng |
| Scale 10M cell | 1 | 10M: khoảng 30 s, đỉnh 1,13 GB (trước là 2,79 GB, giảm 59%); report 1 và 4 luồng giống nhau từng byte, kết quả bằng oracle |
| Đóng gói Windows/Linux (ký số, installer) | 1 | Gói + installer đã chạy thật trên Windows và Linux x86-64 (WSL2 Ubuntu 24.04): build, toàn bộ test, report 1M/2M/10M giống nhau từng byte giữa hai OS, cài/gỡ bằng installer. Ký số Windows bằng chứng thư tự ký `CN=Q3ACDC Test Code Signing (self-signed)` (khóa không xuất được, nằm trong kho người dùng), kiểm tra được chữ ký và phát hiện file bị sửa; chủ dự án chấp nhận chứng thư tự ký. CI trên GitHub (repo private `nguyenquanicd/Q3ACDC`, lượt chạy 48342025377) qua toàn bộ: lint (fmt, clippy, không thư viện ngoài), test trên Windows x86-64, Linux x86-64 và Linux arm64, build musl tĩnh, benchmark 100k khớp oracle, report giống nhau từng byte giữa các nền tảng. Workflow release (chạy khi có tag `v*`) chưa chạy |

## Việc cần chủ dự án

| Việc | Mở khóa |
|---|---|
| XSD IP-XACT của Accellera CDC 1.0 khi được công bố (namespace `accellera-cdc`) | Thay namespace tạm của `q3acdc ipxact` (không đổi điểm) |
| Chứng thư ký số do CA cấp (tùy chọn) | Chữ ký được Windows tin cậy công khai; chỉ cần đổi thumbprint trong `packaging/sign-windows.sh` |

Mọi hạng mục của lộ trình đã xong; các việc trong bảng trên là tùy chọn.

## Lịch sử

| Ngày | Tổng | P0 | P1 | P2 | P3 | P4 | Thay đổi chính |
|---|---|---|---|---|---|---|---|
| 2026-12-12 | 100% | 100% | 100% | 100% | 100% | 100% | Bản 0.4.0: timing exception SDC (`set_false_path`, `set_max_delay -datapath_only`, `set_multicycle_path`) và kiểm tra ràng buộc SDC-V01–V07; SDC thực tế (collection, `-filter`, `for`/`while`/`string`/`regexp`/`catch`/mảng/`switch`, `set_units`); miền của output port (`set_output_delay`, `q3_cdc_output_domain`, INP-W03); sửa báo cáo 0.3.0: tên bit bus `d[0]`/`d[*]`/`d[3:0]` khớp đúng, ràng buộc không trúng đối tượng nào báo SDC-E04/W05. 121 rule, 182 test, 100 case corpus |
| 2026-12-11 (2) | 100% | 100% | 100% | 100% | 100% | 100% | Front end RTL, 4 giai đoạn của `FRONTEND_IMPROVEMENT_PLAN.md`: assignment pattern đầy đủ (`'{0: a}`, `'{N{a}}`, member, `default`, reset cả memory), vòng lặp `while`/`repeat`/`forever`/`break`/`continue`, đối số `output`/`inout`/`ref` và `task`, mảng unpacked nhiều chiều (port, đối số). 155 test, 87 case corpus; kết quả corpus cũ và report 1M/2M không đổi |
| 2026-12-11 | 100% | 100% | 100% | 100% | 100% | 100% | Sửa 16 lỗi của báo cáo review 2026-12-10: front end RTL F1–F11 (size cast, mảng unpacked `[N]` và `'{...}`, khai báo trong block, `return`, part-select biến ở vế trái, generate `case`, `int unsigned`, attribute có giá trị, `$error`/`$warning`, bỏ qua code mô phỏng có cảnh báo, phục hồi lỗi); SDC `proc`/`upvar`/`info exists`/`error` (S1); CDC/RDC A1–A4 (data-hold với input cùng miền và thanh ghi nguồn được giữ, FIFO bất đồng bộ `CDC-S07` và `q3_cdc_fifo`, RDC-C01 gộp theo cặp thanh ghi). 130 test, 82 case corpus, report 1M/2M giống từng byte |
| 2026-12-09 (6) | 100% | 100% | 100% | 100% | 100% | 100% | Git remote GitHub (private), CI qua trên Windows và Linux x86-64/arm64; ký số Windows bằng chứng thư tự ký (chủ dự án chấp nhận). Sửa lỗi đọc `oracle.json` trong `ci.yml` |
| 2026-12-09 (5) | 97% | 100% | 100% | 100% | 100% | 83% | Thu hẹp phạm vi: bỏ macOS (đóng gói, ký, notarize, CI) và bỏ chạy 100M. Scale tính theo 10M (đạt) |
| 2026-12-09 (4) | 93% | 100% | 100% | 100% | 100% | 67% | Chạy thật trên Linux (WSL2 Ubuntu 24.04): build, test, report giống bản Windows từng byte, gói và installer. Điểm không đổi vì còn macOS và ký số |
| 2026-12-09 (3) | 93% | 100% | 100% | 100% | 100% | 67% | Elaborator ghi pin dạng net id ngay khi dựng: đỉnh pha elaborate 10M 0,99 → 0,87 GB. Đỉnh toàn chương trình vẫn 1,13 GB (pha CDC) |
| 2026-12-09 (2) | 93% | 100% | 100% | 100% | 100% | 67% | Giảm bộ nhớ vòng 2: đỉnh 10M 1,48 → 1,13 GB (tổng −59% so với 2,79 GB). Bỏ chỉ mục tên ngầm trong CDC, bỏ bảng tên toàn cục của parser, không sao chép finding. Ghi report 10M: 9–19 s → 4,6 s |
| 2026-12-09 | 93% | 100% | 100% | 100% | 100% | 67% | Giảm bộ nhớ cho 100M cell (6 bước): đỉnh 10M 2,79 → 1,48 GB, S-IR 103 → 76,8 B/cell, report giống từng byte. Fingerprint đầu vào đổi giá trị một lần (cache cũ miss) |
| 2026-12-08 (8) | 93% | 100% | 100% | 100% | 100% | 67% | IP-XACT §7 (bản nháp, namespace tạm); SVA chạy trên Verilator (case A03), sửa 2 lỗi SVA |
| 2026-12-08 (7) | 92% | 100% | 100% | 100% | 93% | 67% | Accellera CDC 1.0: định dạng Tcl, nhập/xuất IP abstraction, kiểm tra tích hợp CDC và RDC (§5), sinh SVA; case corpus A01, A02 |
| 2026-12-08 (6) | 90% | 100% | 100% | 100% | 86% | 67% | GUI GPUI `q3acdc-gui` (6 tab + waiver editor), chạy thật trên Windows |
| 2026-12-08 (5) | 88% | 100% | 94% | 100% | 79% | 67% | Chứng minh template (P3): k-induction + DRAT, chứng thư theo hash, report ghi template cho mọi crossing an toàn |
| 2026-12-08 (4) | 85% | 100% | 94% | 100% | 64% | 67% | RDC-C01 chuyển sang σ; τ nhận thêm nguồn `meta` từ RDC; oracle RDC. Taint hợp nhất xong |
| 2026-12-08 (3) | 84% | 100% | 88% | 100% | 64% | 67% | Engine taint (τ, σ); R01 chuyển sang σ. Điểm P1 chưa đổi vì RDC và glitch chưa chuyển |
| 2026-12-08 (2) | 84% | 100% | 88% | 100% | 64% | 67% | DSL quy tắc synchronizer + tree automaton (P1) |
| 2026-12-08 | 82% | 100% | 81% | 100% | 64% | 67% | Báo cáo đầu tiên. Lần này thêm: oracle chậm P0-VER-01, đóng gói + installer, lớp dữ liệu GUI, witness, schematic cone |
