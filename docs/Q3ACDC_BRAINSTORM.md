# Q3ACDC — Brainstorm phương pháp mới, kiến trúc hỗn hợp và tối ưu bằng Rust

> Trạng thái: **đề xuất để thảo luận** (2026-12-07, bản 2). Không phải spec đã duyệt.
> **Yêu cầu tối cao: 100% Rust, từ core đến GUI. GUI dùng GPUI.** Không có thành phần C/C++/Python/Tcl/JS nào trong sản phẩm. Report HTML chỉ là định dạng xuất phụ, không phải giao diện chính.
> **Nền tảng bắt buộc: Windows, Linux và macOS** (CLI + GUI GPUI trên cả ba). Chi tiết ở mục 0.1.
> **Thay đổi phạm vi (2026-12-09, chủ dự án quyết định):** chỉ còn Windows và Linux; bỏ macOS (build, đóng gói, ký, notarize, CI). Mốc P4 bỏ chạy 100M cell, scale tính theo 10M cell. Các chỗ nhắc macOS và 100M bên dưới giữ nguyên làm lịch sử thiết kế.
> **Q3ACDC là tool độc lập.** Toàn bộ mã nguồn do Q3ACDC tự viết bằng Rust. Không chia sẻ crate, không phụ thuộc build và không gọi Q3AFORMAL lúc chạy.
> `C:\HQuan\102_MyGithub\Q3AFORMAL` chỉ là **tài liệu tham khảo về cách xây một tool độc lập**: chính sách phụ thuộc, tổ chức crate, chứng thư kiểm lại được, kiểm thử đối chiếu.
> Bản này thay thế khuyến nghị dùng slang/Yosys/rIC3/CaDiCaL trong `reports/Xây dựng tool CDC RDC Rust.md`. Các khuyến nghị đó vi phạm nguyên tắc không dùng mã của bên thứ ba và đã bị loại.

---

## 0. Nguyên tắc nền

| # | Nguyên tắc | Học từ Q3AFORMAL (chỉ ý tưởng) | Hệ quả cho Q3ACDC |
|---|---|---|---|
| P1 | Không chạy, link, nhúng hay vendor parser/elaborator/SAT/formal/viewer của bên khác | Spec §8 | Q3ACDC tự viết front-end, IR, SAT, BMC/PDR, checker chứng thư và report viewer |
| P0 | **Mọi mã sản phẩm viết bằng Rust**, kể cả GUI (GPUI) | Yêu cầu của chủ dự án | Không FFI sang C/C++, không script runtime. Build bằng `cargo` |
| P2 | **Core** (từ `base` đến `report`, cùng `check`) chỉ dùng Rust `std`. **GUI** được dùng GPUI và các phụ thuộc Rust của nó | ADR-003 (core), ngoại lệ GPUI do chủ dự án chọn | Core không `rayon`, `petgraph`, `clap`, `serde`; tự viết CSR, bitset, thread pool, CLI, JSON. Phụ thuộc GPUI bị cô lập trong `q3acdc-gui`; core không biết gì về GPUI |
| P3 | Paper và chuẩn (Accellera CDC/RDC 1.0) chỉ là yêu cầu; không copy code | Spec §8 | Mọi thuật toán tự cài đặt từ mô tả toán học |
| P4 | Mọi kết luận "an toàn" phải có bằng chứng kiểm lại được | ADR-002, spec §10.3 | Verdict có cấp bằng chứng: cấu trúc → chứng thư UNSAT/invariant → witness phát lại |
| P5 | Đúng trước, nhanh sau | ADR-006 | Mỗi tối ưu có oracle chậm nhưng hiển nhiên đúng để đối chiếu |
| P6 | Kiểm tra chính checker tách biệt khỏi engine tìm kiếm | Proofcheck độc lập với solver | Binary `q3acdc-check` riêng, mã riêng, kiểm lại chứng thư mà không dùng solver |

**Những gì Q3ACDC tham khảo từ Q3AFORMAL (không lấy code):**
- Cách chia crate theo lớp: base types → IR → engine → evidence → app.
- Mô hình đa clock bằng edge-enable theo lịch (ý tưởng "event mask"), tự đặc tả lại cho CDC.
- Chứng thư UNSAT dạng DRAT kèm checker độc lập; bundle kết quả có hash.
- Manifest dự án dạng văn bản, ngữ nghĩa reset/initial khai báo tường minh.
- Kiểm thử bằng corpus tự viết, metamorphic test, oracle không phải tool bên ngoài.
- Build tĩnh (static CRT), ít DLL, đóng gói Windows/Linux/macOS.

### 0.1 Nền tảng hỗ trợ

| Nền tảng | Kiến trúc | CLI (`q3acdc`, `q3acdc-check`) | GUI (`q3acdc-gui`, GPUI) | Backend đồ họa GPUI |
|---|---|---|---|---|
| Windows 10/11 | x86-64 (arm64 sau) | Có | Có | DirectX |
| Linux (Ubuntu 22.04/24.04, RHEL 8/9) | x86-64, arm64 | Có | Có (X11 và Wayland) | Vulkan |
| macOS 13+ | Apple silicon (arm64), Intel x86-64 | Có | Có | Metal |

Nguyên tắc để đa nền tảng mà không cần crate ngoài trong core:
- **Core thuần `std`, không `cfg` theo OS trong logic phân tích.** Mã phụ thuộc OS dồn vào một module `q3acdc-base::os` nhỏ (đường dẫn, số core, đo bộ nhớ, đổi tên file nguyên tử).
- **Kết quả phải giống hệt nhau trên mọi nền tảng:** cùng thứ tự report, cùng hash, cùng chứng thư. Không phụ thuộc thứ tự duyệt thư mục, thứ tự `HashMap`, hay kiểu ký tự xuống dòng. Cache và chứng thư dùng định dạng little-endian cố định, nên dùng chéo được giữa các máy.
- **Đường dẫn:** chuẩn hóa nội bộ dạng `/`, so sánh phân biệt hoa thường theo một quy tắc cố định. Cảnh báo khi hai file chỉ khác hoa thường (Windows/macOS mặc định không phân biệt, Linux có phân biệt).
- **I/O:** mặc định đọc file theo khối bằng `std::fs`. Gom cache đĩa thành pack file vì đóng file trên Windows rất chậm (1–10 ms, theo `reports/Biên dịch tăng dần RTL nhanh.md`). Linux/macOS dùng cùng đường đi.
- **Theo dõi thay đổi file (cho compile lại tăng dần):** mặc định quét mtime + kích thước + fingerprint, chạy được ở mọi nơi bằng `std`. Thông báo thay đổi theo sự kiện của OS (ReadDirectoryChangesW / inotify / FSEvents) chỉ là tối ưu tùy chọn đặt trong lớp app hoặc GUI, không nằm trong core.
- **Song song:** `std::thread::available_parallelism()`; không giả định số core hay mô hình bộ nhớ của từng OS.
- **GPUI:** cả ba backend đều cần kiểm thực tế (Wayland/X11 trên Linux, GPU ảo hoặc máy không GPU, HiDPI). Ghim phiên bản GPUI và chạy smoke test GUI trên cả ba OS trong CI.
- **Đóng gói:**
  - Windows: `.zip` và installer; static CRT.
  - Linux: `.tar.gz` (glibc tối thiểu cố định, thêm bản musl tĩnh cho CLI), tùy chọn `.deb`/`.rpm`.
  - macOS: `.tar.gz`/`.dmg`, universal binary (arm64 + x86-64), ký và notarize.
- **CI:** ma trận Windows x86-64, Ubuntu x86-64/arm64, macOS arm64/x86-64. Chạy build core-only, build GUI, corpus, và kiểm tra kết quả giống nhau giữa các OS (so sánh hash report).

---

## 1. Tổ chức workspace Q3ACDC (độc lập hoàn toàn)

```
Q3ACDC/
  Cargo.toml              (workspace, không dependency ngoài std)
  crates/
    q3acdc-base       bitset, CSR, interner, arena, hash (SHA-256 tự viết), thread pool
    q3acdc-text       JSON reader/writer có giới hạn, CLI arg parser, diagnostics
    q3acdc-hdl        lexer, preprocessor, parser SV/Verilog (subset synthesizable)
    q3acdc-elab       elaboration: parameter, generate, hierarchy, interface (dần dần)
    q3acdc-netlist    reader netlist cổng + Liberty tối giản
    q3acdc-sir        S-IR: đồ thị cấu trúc CSR, structural hashing
    q3acdc-sdc        thông dịch Tcl-subset cho SDC và lệnh ràng buộc CDC
    q3acdc-domain     product lattice: clock/reset/hằng số/quasi-static
    q3acdc-match      DSL rule + tree automaton nhận diện synchronizer
    q3acdc-taint      taint metastability, ternary 4 trạng thái
    q3acdc-rdc        reset tree, thứ tự reset, isolation
    q3acdc-sat        CDCL solver + xuất chứng thư DRAT
    q3acdc-mc         T-model đa clock, BMC, k-induction, PDR
    q3acdc-summary    tóm tắt module có địa chỉ nội dung, phân cấp
    q3acdc-report     rule, nhóm root-cause, waiver, JSON/HTML/SARIF
    q3acdc-app        binary `q3acdc` (CLI, batch, CI)
    q3acdc-check      binary `q3acdc-check`: checker chứng thư độc lập (không dùng q3acdc-sat)
    q3acdc-gui        binary `q3acdc-gui` (GPUI): duyệt crossing theo nhóm, schematic cone,
                      waveform witness, source view, chỉnh waiver. Chỉ đọc kết quả qua API của
                      q3acdc-report (hoặc file kết quả), không chứa logic phân tích
  corpus/             case tự viết + kết quả mong đợi viết tay
  docs/
```

Quy tắc phụ thuộc: chỉ đi một chiều, từ dưới lên. `q3acdc-check` chỉ được phụ thuộc `base` và `text`, để giữ phần trusted nhỏ. `q3acdc-gui` là crate duy nhất được kéo GPUI vào. Build CLI/core không cần biên dịch GPUI (workspace tách binary; CI có job core-only).

**GUI bằng GPUI (đề xuất màn hình):**
- **Crossing browser:** cây nhóm root-cause → crossing → bit. Lọc theo rule, verdict, cặp clock, waiver.
- **Schematic cone:** vẽ cone từ nguồn tới đích bằng primitive GPUI (layout tự viết, kiểu layered/Sugiyama). Tô màu theo domain và taint.
- **Waveform witness:** phát lại witness metastability/RDC, mỗi clock một lane cạnh, cursor tại frame lỗi.
- **Source view:** nhảy tới dòng RTL/netlist của từng nút.
- **Waiver editor:** tạo waiver từ nhóm, bắt buộc lý do, người duyệt, hạn dùng; ghi ra file waiver văn bản.
- **Clock/reset map:** bảng domain, quan hệ clock (đồng bộ, tỷ lệ, bất đồng bộ), cây reset và thứ tự reset.

Rủi ro cần kiểm: mức hỗ trợ Windows của GPUI, độ ổn định API giữa các phiên bản (nên ghim phiên bản/commit), kích thước binary và thời gian build.

---

## 2. Kiến trúc hỗn hợp: hai IR, một phễu bằng chứng

```
   RTL (.sv/.v) ─► q3acdc-hdl ─► q3acdc-elab ─┐
   Netlist cổng + Liberty ─► q3acdc-netlist ──┤
   SDC / .q3acdc / Accellera 1.0 ─► q3acdc-sdc ┤
                                              ▼
                   ┌────────── S-IR (cấu trúc) ───────────┐
                   │ CSR u32, SoA, bitset domain, strash  │
                   └──────┬───────────────────────────────┘
       Lớp 1 (tuyến tính) │ lattice domain · SCCP · crossing · automaton match
       Lớp 2 (ternary)    │ glitch/hazard · taint metastability · RDC X-inject
       Lớp 3 (SAT tổ hợp) │ isolation · mutex · gray/onehot · enable-hold
       Lớp 4 (tuần tự)    │ cone cục bộ → T-model đa clock → BMC/PDR
                          ▼
         Verdict có cấp bằng chứng ─► q3acdc-check kiểm lại ─► report/bundle
```

"Hỗn hợp" ở đây có ba nghĩa, tất cả đều bên trong Q3ACDC:
1. **Hai IR:** S-IR (đồ thị cấu trúc, cho phân tích tuyến tính) và T-model (quan hệ chuyển trạng thái, cho formal). T-model chỉ được sinh cho **cone cục bộ** của crossing cần chứng minh.
2. **Hai đầu vào:** RTL và netlist cổng cùng hạ xuống một S-IR. Nhờ vậy chạy được CDC trước và sau synthesis, và so sánh được hai kết quả.
3. **Bốn lớp phân tích** với chi phí tăng dần, gọi là phễu bằng chứng:

| Verdict | Bằng chứng | Kiểm lại bằng `q3acdc-check` |
|---|---|---|
| `SAFE_STRUCT` | Khớp template đã có chứng thư (mục 3.3) | Hash template + chứng thư template |
| `SAFE_COMB` | UNSAT tổ hợp + DRAT | Kiểm DRAT trên CNF tái tạo |
| `SAFE_PROVEN` | Invariant PDR | Kiểm initiation/consecution/safety, mỗi phần bằng DRAT |
| `BOUNDED` | BMC UNSAT tới độ sâu k | Kiểm DRAT trên CNF unroll |
| `VIOLATION` | Witness | Phát lại witness trên T-model |
| `UNRESOLVED` | Hết tài nguyên hoặc ngoài subset | Báo rõ lý do |

### 2.1 Chính sách lowering RTL → netlist: **giữ tên, không tối ưu** (đã chốt 2026-12-07)

"Netlist" của Q3ACDC là S-IR do chính Q3ACDC hạ từ RTL, không phải file do tool synthesis xuất ra. Vì Q3ACDC tự làm bước hạ này, nó có thể đảm bảo:

| Quy tắc | Nội dung |
|---|---|
| L1 — Giữ tên | Mỗi flop mang đúng tên reg trong RTL (bus thì `name[i]`). Mỗi net mang tên signal RTL kèm đường dẫn hierarchy đầy đủ (`u_top.u_sync.s1`). Port giữ tên và hướng |
| L2 — Không xóa | Không xóa flop, net, pin hay port, kể cả flop không có tải, net treo, hay logic hằng. Những thứ này chỉ được **đánh dấu** (ví dụ `unloaded`, `constant`) và báo ở mức info |
| L3 — Không gộp | Không gộp flop trùng, không gộp logic trùng (strash chỉ là chỉ mục phụ). Không retiming, không đẩy flop qua logic |
| L4 — Hằng số chỉ chú thích | SCCP/`set_case_analysis` chỉ gắn giá trị hằng lên nút trong lattice. Đồ thị không bị cắt; phân tích bỏ qua nhánh hằng qua chú thích |
| L5 — Giữ hierarchy | Ranh giới module/instance được giữ; flatten chỉ là một khung nhìn, không phải biến đổi |
| L6 — Nút trung gian truy vết được | Biểu thức, mux sinh từ `if/case`, toán tử sinh ra nút logic không có tên trong RTL. **Định danh ổn định** của nút là (process/khối chứa nó, số thứ tự trong khối), **không** phụ thuộc dòng/cột, để thêm một dòng hay comment phía trên không làm đổi định danh (giữ early cutoff, cache chứng thư và waiver). **Tên hiển thị** (ví dụ `u_sync.$mux@sync.sv:42:5`) được dựng lười từ bảng span riêng, không đưa vào hash. Đây là nút nội bộ của cone, không thay thế net có tên. (Sửa theo `reports/Biên dịch tăng dần RTL nhanh.md`) |
| L7 — Source map | Mọi nút có (file, dòng, cột) và tên RTL gốc, để report, waiver và GUI nhảy về đúng dòng code |
| L8 — Xuất ra được | `q3acdc lower --emit-netlist` ghi S-IR thành Verilog cấu trúc dùng cell nguyên thủy `q3_*`, giữ nguyên tên. Đây chính là định dạng P0 đọc vào, nên P0 và P1 nối nhau trực tiếp |

Các biến đổi **bắt buộc** về ngữ nghĩa vẫn được làm, nhưng không làm mất tên: tách bus thành bit (`data[7:0]` thành `data[0]…data[7]`), và suy ra flop/latch từ `always_ff`/`always_latch`.

**Netlist bên ngoài** (từ tool synthesis của người dùng) vẫn đọc được, nhưng nó đã bị tối ưu và đổi tên ngoài tầm kiểm soát của Q3ACDC. Report sẽ ghi rõ nguồn đầu vào. Khuyến nghị: chạy CDC/RDC chính trên lowering của Q3ACDC; netlist sau synthesis chỉ dùng để kiểm chéo (ví dụ synchronizer có còn nguyên sau synthesis không).

Chi phí: đồ thị lớn hơn bản đã tối ưu, nhưng các thuật toán lớp 1–2 là tuyến tính, nên vẫn trong ngân sách hiệu năng ở mục 4.

---

## 3. Phương pháp mới (brainstorm)

★ = mới so với các tool đã khảo sát (cả mã nguồn mở lẫn thương mại).

### 3.1 ★ Suy luận domain bằng **product lattice** trong một pass
Mỗi net mang một phần tử:

$$
L = \underbrace{2^{\mathcal{C}}}_{\text{clock}} \times \underbrace{2^{\mathcal{R}}}_{\text{reset}} \times \underbrace{\{\bot, 0, 1, \top\}}_{\text{hằng số (SCCP)}} \times \underbrace{\{\text{static}, \text{dynamic}\}}_{\text{quasi-static}} \times \underbrace{\{\text{reg}, \text{comb}\}}_{\text{nguồn glitch}}
$$

- Hàm chuyển đơn điệu, chạy worklist tới điểm bất động. Độ phức tạp $O((|V|+|E|)\cdot h)$, với $h$ là chiều cao lattice.
- Lan truyền hằng số kiểu SCCP: nhánh mux có select hằng (từ `set_case_analysis`) bị cắt trong cùng pass. Clock mux, clock gating và reset mux được xử lý chính xác, không cần chạy lại.
- Lưu dạng SoA: `Vec<u64>` cho bitset clock/reset, `Vec<u8>` cho các thành phần còn lại. Phép join là OR/AND theo word, để compiler tự vector hóa.

### 3.2 ★ Đại số quan hệ clock: **số hữu tỷ + union-find có trọng số**
- Mỗi clock là $c = (\text{gốc}, p/q, \varphi)$. Union-find có trọng số gom các clock cùng gốc và lưu tỷ lệ tương đối trên cạnh. Truy vấn quan hệ tốn $O(\alpha(n))$.
- **Clock đồng bộ khác tần số:** $H = \operatorname{lcm}(T_a, T_b)$. Liệt kê tập pha căn chỉnh để biết chính xác số cạnh đích tối thiểu trong một xung nguồn (kiểm fast→slow) và crossing có cần multicycle hay không.
- **Clock bất đồng bộ:** suy ra cửa sổ tỷ lệ $[\lfloor T_d/T_s\rfloor, \lceil T_d/T_s\rceil+1]$, dùng làm ràng buộc môi trường cho formal (3.7) để giảm phản ví dụ giả.

### 3.3 ★ Nhận diện synchronizer bằng **tree automaton bottom-up** + **chứng minh template một lần**
- Mỗi scheme (2FF/NFF, toggle-pulse, handshake req/ack, MCP enable/mux-recirculation, gray FIFO, reset sync) được viết bằng một **DSL quy tắc**. DSL được biên dịch thành bảng tree automaton đơn định, chạy ngược từ chân D của flop đích, theo kiểu BURS trong compiler.
  - Thời gian tuyến tính, không backtracking.
  - Thêm scheme chỉ cần thêm quy tắc. Cell sync của thư viện là một quy tắc lá.
- **Chứng minh template:** mỗi template được chứng minh một lần bằng `q3acdc-mc` dưới tham số hóa (độ rộng, số tầng). Chứng thư lưu theo hash template. Instance khớp template thì kế thừa bằng chứng, nên formal chỉ chạy cho các trường hợp "lạ".

### 3.4 ★ **Taint metastability**: hợp nhất CDC, RDC và glitch
Lattice taint trên mỗi net:

$$
\tau \in \{\textsf{clean} \sqsubset \textsf{settled}(k) \sqsubset \textsf{meta}\}, \quad \sigma \subseteq \text{Crossings (tập nguồn)}
$$

- **Nguồn `meta`:**
  - flop bắt dữ liệu crossing mà không có sync (CDC);
  - flop bị async reset assert khi miền đích còn chạy (RDC);
  - cone tổ hợp gộp nhiều bit đổi bất đồng bộ (glitch).
- **Hấp thụ:** mỗi tầng flop cùng miền, không có logic ở giữa, chuyển `meta` → `settled(1)` → `settled(2)` …. Đủ số tầng theo MTBF thì thành `clean`, nhưng vẫn giữ $\sigma$.
- **Reconvergence:** một nút nhận các tín hiệu `settled` có $\sigma$ khác nhau nhưng cùng gốc async. Phép kiểm tra là giao bitset, không liệt kê đường đi.
- **Lợi ích:** một engine và một ngữ nghĩa cho ba loại lỗi. Rule chỉ là truy vấn trên kết quả taint.

### 3.5 ★ Phát hiện glitch bằng **mô phỏng ternary (Eichelberger)**
- Q3ACDC tự viết kiểu giá trị 4 trạng thái packed (0/1/X/Z), tối ưu bằng hai mặt nạ bit `(val, unk)` trên `u64`.
- Các bit có thể đổi đồng thời được đặt `X`, các bit ổn định giữ nguyên, rồi đánh giá cone trước sync:
  - output `X` trong khi giá trị đầu = giá trị cuối → có **static hazard**, tức có thể glitch;
  - output xác định → không glitch theo mô hình delay tùy ý.
- Mỗi cone chỉ cần một lần đánh giá. Chỉ khi nguồn được khẳng định là gray/one-hot thì mới xuống lớp SAT (3.6).

### 3.6 ★ **SAT tổ hợp có chứng thư** thay cho formal tuần tự
| Truy vấn | UNSAT ⇒ an toàn |
|---|---|
| Isolation RDC | $\text{rst}_{src}\text{ assert} \wedge \text{en}_{dst} \wedge \neg\text{rst}_{dst}$ |
| Mutex select mux CDC | $\text{sel}_i \wedge \text{sel}_j,\ i\neq j$ |
| Gray một bước | $\text{popcount}(g \oplus g') \ge 2 \wedge g' = f(g)$ |
| One-hot | $\neg\text{onehot0}(v) \wedge \text{inv}(v)$ |

- `q3acdc-sat` là solver tự viết:
  - CDCL với watched literals, phân tích first-UIP, VSIDS, đánh giá clause theo LBD, restart Luby/glucose-style;
  - **incremental assumptions** để một solver phục vụ nhiều truy vấn trên cùng cone;
  - ghi DRAT theo luồng (streaming).
- `q3acdc-check` có bộ kiểm DRAT riêng (RUP/RAT với backward checking), độc lập với solver.

### 3.7 ★ **Formal CDC trên mô hình đa clock edge-enable**
Tự đặc tả T-model của Q3ACDC. Mỗi bước có vector $e \in \{0,1\}^{|\mathcal{C}_{cone}|}$ do môi trường chọn:
- **Ràng buộc tỷ lệ** (từ 3.2): dùng bộ đếm bị chặn làm trạng thái phụ trợ, ví dụ "giữa hai $e_d$ có tối đa $n$ lần $e_s$".
- **Metastability:** dùng mô hình "cũ hoặc mới". Flop sync tầng 1 bắt $m\cdot D_{old} + \bar m\cdot D_{new}$, với $m$ là input tự do, khi D đổi cùng frame có $e_d$.
- **Async reset:** reset là input tự do có thể assert ở bất kỳ frame nào, tác động ngay lập tức, không đợi clock.
- **Obligation sinh tự động** theo scheme:
  - handshake: `req` không hạ trước `ack`;
  - FIFO: con trỏ gray đổi ≤ 1 bit, không overflow/underflow;
  - MCP: data ổn định ≥ N cạnh đích;
  - pulse: khoảng cách ≥ độ trễ vòng.
- **Cone cục bộ + CEGAR cutpoint:** chỉ đưa COI của crossing vào mô hình, phần ngoài là input tự do (over-approximate nên sound). Gặp phản ví dụ giả thì phát lại trên cone rộng hơn và mở cutpoint dần.
- **Engine `q3acdc-mc`:** BMC unroll có tái dùng solver qua các độ sâu; k-induction; PDR/IC3 với generalization bằng UNSAT core và ternary simulation để mở rộng cube. Mọi kết luận đều xuất chứng thư cho `q3acdc-check`.

### 3.8 ★ RDC: **suy luận thứ tự reset** + **tiêm X**
- **Reset tree:** có sẵn trong lattice 3.1. Nếu `rstB` là output reset-sync của `rstA`, hoặc là cổng có `rstA` tham gia, thì tự suy ra $R_A \preceq R_B$. Gộp với thứ tự do người dùng khai báo, phát hiện mâu thuẫn bằng SCC (Tarjan) và báo chu trình.
- **Crossing $A\to B$ an toàn khi:** $R_B \preceq R_A$, hoặc isolation đã được chứng minh (3.6), hoặc clock đích bị gate trong lúc reset (lattice đã biết clock gating).
- **Tiêm X:** với từng reset domain, Q của các flop thuộc domain → `X`, rồi lan truyền ternary một bước. Nơi `X` chạm D của flop domain khác đang không reset và có enable là ứng viên vi phạm. Ứng viên lần lượt được lọc qua SAT rồi formal.

### 3.9 ★ **Gom nhóm root-cause bằng hash hình dạng cone** (không dùng ML)
- Chữ ký Merkle cho mỗi crossing: hash đệ quy của (loại cell, cấu trúc cone chuẩn hóa, cặp domain, scheme). Không phụ thuộc tên tín hiệu hay chỉ số bit.
- Cùng chữ ký và cùng nguồn async thì gộp một nhóm: bus 64 bit qua cùng một MCP chỉ còn **1 nhóm**.
- Waiver gắn vào chữ ký nhóm cộng đường dẫn chuẩn hóa, nên bền qua các thay đổi RTL nhỏ. Bắt buộc có lý do, người duyệt và hạn dùng.

### 3.10 ★ **Phân cấp bằng tóm tắt module có địa chỉ nội dung**
- Tóm tắt là hàm chuyển domain/taint từ port vào sang port ra, kèm crossing nội bộ và verdict của chúng.
- Khóa = **fingerprint cấu trúc 128 bit** của thân module (không chứa vị trí dòng/cột, không chứa comment/khoảng trắng) + các phụ thuộc thực sự đã đọc (macro theo từng tên, giao diện package, chữ ký module con) + ParamKey (giá trị kèm độ rộng và dấu) + phiên bản rule. SHA-256 chỉ dùng cho blob lưu trên đĩa. Chỉ tính lại module có khóa đổi; nếu kết quả tính lại giống cũ thì dừng lan truyền (early cutoff). (Sửa theo `reports/Biên dịch tăng dần RTL nhanh.md`)
- Phân tích theo instance trong ngữ cảnh, không flatten. Nhập/xuất tóm tắt theo ngữ nghĩa chuẩn Accellera CDC/RDC 1.0, tự cài từ văn bản chuẩn.
- Assume–guarantee: giả thiết port của block được kiểm như obligation tại điểm ghép.

### 3.11 ★ **MTBF và xếp hạng rủi ro**
- $\text{MTBF} = e^{t_r/\tau}/(T_0 f_c f_d)$, với $\tau, T_0$ do người dùng cung cấp và $t_r$ suy ra từ số tầng và chu kỳ đích.
- $f_d$ lấy theo thứ tự ưu tiên: khai báo của người dùng, rồi ước lượng tĩnh (quasi-static ≈ 0), rồi số toggle đếm trên witness/cover.
- Sắp violation theo rủi ro thực tế.

### 3.12 Front-end và ràng buộc **tự viết hoàn toàn**
- **HDL (`q3acdc-hdl` + `q3acdc-elab`):** lexer zero-copy trên `&[u8]`, preprocessor (`define`, `ifdef`, `include`), parser đệ quy xuống kèm Pratt parser cho biểu thức, phục hồi lỗi. Phạm vi theo thứ tự: Verilog-2005 synthesizable → SV synthesizable (`always_ff`, `logic`, package, struct/enum packed, generate, interface/modport). Elaboration đa module, đa instance ngay từ đầu, vì CDC luôn cần hierarchy.
- **Netlist cổng (`q3acdc-netlist`):** đọc Verilog cấu trúc (instance + assign) và Liberty tối giản (`pin`, `direction`, `clock`, nhóm `ff`/`latch`). Đơn giản hơn RTL nhiều, nên có kết quả sớm.
- **SDC (`q3acdc-sdc`):** thông dịch Tcl-subset gồm `set`, `expr`, `if`, `foreach`, `proc`, `list`, thay thế `[...]`, và truy vấn `get_ports/get_pins/get_clocks/get_cells` chạy trên S-IR. Có chế độ strict để báo lệnh chưa hỗ trợ.
- **Intent:** hỗ trợ attribute `(* q3acdc_sync = "2ff" *)`, `(* q3acdc_static *)` và tương đương trong manifest `.q3acdc`.

---

## 4. Tối ưu hiệu năng bằng Rust (chỉ `std`)

| Kỹ thuật | Chi tiết |
|---|---|
| **S-IR dạng CSR** | `offsets: Vec<u32>`, `targets: Vec<u32>`, có cả fanin và fanout; ID u32 |
| **SoA + interning** | Tên hierarchical lưu dạng trie segment đã intern; không cấp `String` cho từng net |
| **Bitset tự viết** | Fast path `[u64; 4]` cho ≤ 256 clock; `Vec<u64>` cho trường hợp lớn |
| **Structural hashing** | **Không gộp, không xóa nút.** Chỉ tạo bảng chỉ mục phụ (nút → lớp tương đương) để dùng cho gom nhóm và cache. S-IR gốc giữ nguyên (xem mục 2.1) |
| **Song song** | `std::thread::scope` + work-stealing đơn giản (deque cục bộ + `AtomicUsize`). Lattice chạy theo DAG của SCC; match/SAT/formal song song theo từng crossing |
| **Không cấp phát trong vòng nóng** | Arena theo pass, tái dùng `Vec` bằng `clear()` |
| **I/O** | Đọc file theo khối lớn; lexer trên `&[u8]`, không copy |
| **Cache bền** | Tóm tắt module lưu dạng nhị phân, có version và hash |
| **Build** | `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`; static CRT trên Windows, musl tĩnh cho CLI Linux, universal binary trên macOS |
| **Benchmark tự sinh** | Bộ sinh netlist tổng hợp N triệu cell, nhiều domain, cài crossing có kiểm soát |

**Mục tiêu đề xuất:**
- Lớp 1 + 2 tuyến tính, ≤ 1 phút cho 10M cell trên 8 core.
- ≤ 100 byte/cell cho S-IR.
- Lớp 3/4 chỉ chạy cho dưới 1–5% số crossing.

---

## 5. Kiểm chứng chính tool

1. **Corpus tự viết:** mỗi rule có case dương, case âm và case biên, kết quả mong đợi viết tay. Không dùng tool bên ngoài làm oracle.
2. **Mutation:** tự chèn lỗi CDC/RDC vào thiết kế sạch, gồm bỏ một tầng sync, thêm logic trước sync, đổi gray thành binary, đảo thứ tự reset. Mọi mutant phải bị bắt.
3. **Metamorphic:** đổi tên, đảo bit, flatten so với phân cấp, RTL so với netlist cổng tương đương. Số nhóm violation phải giữ nguyên.
4. **Oracle chậm:** bản tham chiếu ngây thơ (liệt kê đường đi) đối chiếu với engine nhanh trên thiết kế nhỏ.
5. **Kiểm thử solver:** fuzz CNF ngẫu nhiên; mọi SAT có model được kiểm lại; mọi UNSAT có DRAT đi qua `q3acdc-check`.
6. **Template:** mọi `SAFE_STRUCT` có chứng thư template; mọi `VIOLATION` phát lại được.

---

## 6. Bảng đánh giá ý tưởng

| Ý tưởng | Mới | Chi phí | Lợi ích | Ưu tiên |
|---|---|---|---|---|
| 3.1 Product lattice + SCCP | ★ | Trung bình | Rất cao (lõi) | P0 |
| 3.2 Quan hệ clock hữu tỷ | ★ | Thấp | Cao | P0 |
| 3.12 Netlist cổng + SDC tự viết | – | Trung bình | Bắt buộc | P0 |
| 3.3 Tree automaton (+ chứng minh template ở P3) | ★★ | Trung bình | Rất cao | P1 |
| 3.4 Taint hợp nhất | ★★ | Trung bình | Rất cao | P1 |
| 3.5 Glitch ternary | ★ | Thấp | Cao | P1 |
| 3.9 Gom nhóm hash cone | ★ | Thấp | Rất cao (UX) | P1 |
| 3.12 Front-end RTL tự viết | – | Cao | Bắt buộc | P1–P2 |
| 3.6 SAT tổ hợp + DRAT + checker | ★ | Trung bình | Cao | P2 |
| 3.8 RDC thứ tự + tiêm X | ★ | Trung bình | Cao | P2 |
| 3.11 MTBF | ★ | Thấp | Trung bình | P2 |
| 3.7 Formal đa clock + CEGAR cutpoint | ★★ | Cao | Rất cao, khác biệt | P3 |
| 3.10 Tóm tắt phân cấp | ★ | Cao | Rất cao (scale) | P3 |

---

## 7. Lộ trình đề xuất

| Giai đoạn | Nội dung | Tiêu chí xong |
|---|---|---|
| **P0** | Workspace, `base`/`text`, S-IR CSR, reader netlist cổng + Liberty, SDC Tcl-subset (create_clock, generated_clock, clock_groups, case_analysis), lattice 3.1 + 3.2, liệt kê crossing, nhận diện 2FF, report JSON | Corpus P0 qua 100%; benchmark 1M cell tổng hợp |
| **P1** | Front-end RTL subset Verilog-2005 + elaboration đa module, DSL/automaton, taint, ternary glitch, gom nhóm, waiver, report HTML, **GUI GPUI tối thiểu** (crossing browser, source view, clock map) | Bắt 100% mutant cấu trúc; số nhóm ổn định qua metamorphic; GUI mở được kết quả của corpus |
| **P2** | SAT CDCL + DRAT + `q3acdc-check`, RDC, MTBF, mở rộng SV | Mọi `SAFE_COMB` kiểm lại được |
| **P3** | `q3acdc-mc` (BMC, k-induction, PDR), formal đa clock, chứng minh template, tóm tắt phân cấp, Accellera 1.0, **GUI: schematic cone, waveform witness, waiver editor** | Witness xem được trong GUI GPUI; phân tích tăng dần |
| **P4** | Song song, scale 10–100M cell, đóng gói đầy đủ Windows/Linux/macOS (ký, notarize, installer) | Đạt mục tiêu mục 4 trên cả ba OS |

CI đa nền tảng (Windows, Linux, macOS) chạy **từ P0**, không đợi đến P4. Mọi giai đoạn chỉ được coi là xong khi corpus qua trên cả ba OS và hash report giống nhau.

---

## 8. Câu hỏi mở cho chủ dự án

1. P0 làm với **netlist cổng trước** (ít việc front-end, có kết quả sớm) hay **RTL trước**?
2. ~~Chính sách crate~~ → **Đã chốt:** core chỉ `std`; GUI dùng GPUI (100% Rust).
3. ~~GUI~~ → **Đã chốt:** GUI GPUI là giao diện chính. HTML/JSON/SARIF chỉ là định dạng xuất. GUI tối thiểu (crossing browser + source view) nên có từ cuối P1.
