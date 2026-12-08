# Q3ACDC P0 — kết quả hiện trạng (2026-12-07)

Tài liệu theo `docs/Q3ACDC_SPEC_P0.md` §17. Ghi số đo thật, các điểm lệch so với spec và việc còn lại.

## 1. Trạng thái theo tiêu chí hoàn thành (§17)

| # | Tiêu chí | Trạng thái |
|---|---|---|
| 1 | Corpus C01–C36 khớp `expected.json` | **Đạt trên Windows x86-64**: 37/37 lượt chạy (36 case + biến thể `lenient` của C35). Report JSON giống từng byte giữa 1 và 4 luồng. CI 5 nền tảng đã viết (`.github/workflows/ci.yml`) nhưng **chưa chạy** (repo chưa có remote) |
| 2 | P0-VER-01…05 | Chưa làm: oracle chậm, metamorphic, đột biến, fuzz (§14.2) |
| 3 | Benchmark 1M cell | **Chưa đạt**: 8,4 s so với mục tiêu ≤ 3 s (mục 2) |
| 4 | Không dependency ngoài | **Đạt**: `Cargo.lock` không có dòng `source =`; CI kiểm tự động |
| 5 | Chủ dự án duyệt 5 case mẫu | Chờ duyệt |
| 6 | Hành vi mặc định D1–D5 | **Đạt**: D1 (C02–C03), D2 (C23), D3 (C08), D4 (không có waiver), D5 (lệnh `q3_cdc_*`) |

Chất lượng mã: `cargo fmt --check` sạch, `cargo clippy --workspace --all-targets -D warnings` sạch, 20 target test đều qua.

## 2. Benchmark (§14.3)

Máy: AMD Ryzen 7 7445HS (12 luồng logic), Windows 11, Rust 1.100.1, build `release` (LTO fat, `codegen-units = 1`).
Thiết kế: `q3acdc-bench gen --cells 1000000 --domains 8`, cho ra 1 044 975 cell, 8 miền, netlist 63,7 MB một file.
Oracle của bộ sinh: 20 020 CDC-S01 và 4 934 CDC-U01. Report khớp đúng hai con số này.

| Chỉ tiêu | Mục tiêu | Đo được |
|---|---|---|
| `check` 8 luồng | ≤ 3 s | 8,4 s |
| `check` 1 luồng | ≤ 10 s | 8,8 s ✔ |
| Parse netlist | ≥ 100 MB/s/luồng | ≈ 33 MB/s (1,9 s cho 63,7 MB) |
| Bộ nhớ đỉnh | ≤ 300 byte/cell | Chưa đo (cần công cụ đo trên từng OS) |

Thời gian từng pha (8 luồng, `Q3ACDC_TIMING=1`):

| Pha | Thời gian |
|---|---|
| parse | 1,92 s |
| elaborate (dựng S-IR + kiểm tra cấu trúc) | 4,38 s |
| domain (hằng số, clock, quan hệ, reset) | 0,18 s |
| cdc (trích crossing, nhận diện sync) | 0,75 s |
| sắp xếp finding và report | 0,61 s |

Phần phân tích CDC thật sự chỉ mất khoảng 1 s. Thời gian chủ yếu nằm ở parse và elaborate. Hai pha này hiện chạy **đơn luồng** và cấp phát một `String` cho mỗi tên, nên 8 luồng không nhanh hơn 1 luồng.

Các tối ưu đã làm trong P0 đưa tổng thời gian từ 19 s xuống 8,4 s:
- hasher nhanh tự viết (`q3acdc-base::fastmap`) thay cho SipHash;
- tên dạng SDC chỉ lưu khi khác tên nội bộ;
- chân của cell `q3_*` không tạo chuỗi `inst/PIN` mà tra qua cell;
- giải phóng AST ở luồng nền và không chạy destructor khi thoát.

Để đạt ≤ 3 s cần đổi kiến trúc phần frontend. Phần này đề xuất làm thành một việc riêng:
1. Parse song song **trong một file**: cắt tại ranh giới `module` ở mức trên cùng.
2. Lexer không cấp phát: token là span trên bộ đệm.
3. Intern tên (bảng chuỗi + id `u32`) và lưu tên hierarchy dạng (cha, lá) thay cho chuỗi đầy đủ.
4. Elaborate song song theo instance của module con.

Hướng này cũng phù hợp với nền tảng tăng dần ở P1 (§13).

## 3. Điểm lệch / diễn giải so với spec

| Mục spec | Cách làm trong P0 | Lý do |
|---|---|---|
| P0-PLT-02 "hash SHA-256 của report" | CI so khớp fingerprint 128 bit `Q3H128` tự viết của report | Cùng mục đích (phát hiện khác biệt giữa nền tảng) mà không phải viết SHA-256 lúc này. Thêm SHA-256 vào `q3acdc-base` nếu cần đúng chữ của spec |
| §8.7 "CDC-G01/M01 thêm vào phân loại chuỗi" | G01/M01 chỉ báo khi tầng 1 **có** cấu trúc sync (S01–S04). Khi không có sync thì chỉ báo U01 | Tránh báo trùng: không có synchronizer thì nguy cơ glitch không còn là vấn đề riêng |
| §8.7 S01 với cone không sạch | Khi chuỗi đủ tầng nhưng cone có logic, hoặc có nhiều nguồn/miền, thì không báo S01; G01/M01 thay thế | Theo bảng §8.7: S01 yêu cầu "cone chỉ gồm buf/inv từ đúng 1 nguồn" |
| §8.3 flop đa clock (C18) | Nguồn và đích có **cùng tập clock** (ví dụ cùng sau một clock mux) thì coi là cùng miền, không phải crossing | Tại mỗi thời điểm mux chỉ chọn một clock. Phù hợp kết quả mong đợi của C18 (chỉ CLK-W03) |
| §8.5 truy ngược reset | Đi qua buffer/inverter tới nguồn; không đi qua cổng tổ hợp khác | Đủ cho RST-I01 (info). Truy qua cổng phức tạp để P2 (RDC) |
| §6.1 `expr` | Có hỗ trợ so sánh chuỗi `==`, `!=`, `eq`, `ne` | Script SDC thực tế (C34) dùng `if {$c == "clk_a"}` |
| §12.2 `crossings[]` | Thêm trường `rule` | Để lọc report mà không cần nối với `groups` |
| §14.3 bộ sinh | Hiện có tham số `--cells`, `--domains`, `--crossing-pct`, `--bad-pct`, `--seed`. **Chưa** có `--depth` (độ sâu hierarchy) | Làm cùng việc tối ưu frontend |

## 4. Cách chạy

```
cargo test --workspace                       # unit + corpus (37 lượt)
cargo build --release
target/release/q3acdc check corpus/p0/C02/case.q3acdc --json out.json
target/release/q3acdc-bench gen out/b1m --cells 1000000 --domains 8
Q3ACDC_TIMING=1 target/release/q3acdc check out/b1m/bench.q3acdc --quiet
```

`Q3ACDC_TIMING` chỉ in thời gian từng pha ra stderr và không bao giờ ghi vào report (P0-REP-02).
