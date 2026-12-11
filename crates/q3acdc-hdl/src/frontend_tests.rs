//! Tests of the front-end extensions after 0.2.0: keyed and replicated
//! assignment patterns (phase 1), `while`/`do`/`repeat`/`forever` with
//! `break`/`continue` (phase 2), `output`/`inout`/`ref` arguments and
//! tasks (phase 3), and multi-dimensional unpacked arrays with sub-arrays,
//! array ports and array arguments (phase 4). Functional checks evaluate
//! the lowered gates.

use super::*;
use q3acdc_netlist as nl;
use q3acdc_text::Severity;
use std::collections::HashMap;

fn lower(src: &str) -> (Vec<nl::Module>, Vec<Diag>) {
    let none = |_: &str, _: &str| None;
    let (f, mut d) = parse_rtl("t.sv", src, &[], &none);
    let (m, d2, _) = lower_design(&[f], "t", &primitive_ports);
    d.extend(d2);
    (m, d)
}

fn errors(d: &[Diag]) -> Vec<&Diag> {
    d.iter().filter(|x| x.severity == Severity::Error).collect()
}

/// Lower `src` and expect no error.
fn clean(src: &str) -> nl::Module {
    let (m, d) = lower(src);
    assert!(errors(&d).is_empty(), "{d:?}");
    m.into_iter().find(|x| x.name == "t").unwrap()
}

/// Lower `src` and return the rules and objects of its errors.
fn error_list(src: &str) -> Vec<(&'static str, String)> {
    let (_, d) = lower(src);
    errors(&d)
        .iter()
        .map(|x| (x.rule, x.message.clone()))
        .collect()
}

/// Evaluates the combinational gates of a lowered module.
struct Sim<'m> {
    m: &'m nl::Module,
    vals: HashMap<(String, Option<i64>), bool>,
}

fn key(e: &nl::Expr) -> Option<(String, Option<i64>)> {
    match e {
        nl::Expr::Ref { name, sel, .. } => match sel {
            nl::Sel::None => Some((name.to_string(), None)),
            nl::Sel::Bit(b) => Some((name.to_string(), Some(*b))),
            nl::Sel::Part(_) => None,
        },
        _ => None,
    }
}

impl<'m> Sim<'m> {
    fn new(m: &'m nl::Module) -> Self {
        Sim {
            m,
            vals: HashMap::new(),
        }
    }
    /// Set `name[w-1:0]` (a 1-bit signal also as plain `name`).
    fn set(&mut self, name: &str, w: usize, v: u64) {
        for i in 0..w {
            let b = (v >> i) & 1 == 1;
            self.vals.insert((name.to_string(), Some(i as i64)), b);
            if w == 1 {
                self.vals.insert((name.to_string(), None), b);
            }
        }
    }
    fn bit(&self, e: &nl::Expr) -> bool {
        match e {
            nl::Expr::Const { bits, .. } => bits.last().copied().unwrap_or(false),
            _ => key(e)
                .and_then(|k| self.vals.get(&k).copied())
                .unwrap_or(false),
        }
    }
    fn pin(&self, i: &nl::Instance, p: &str) -> bool {
        i.conns
            .iter()
            .find(|c| &*c.pin == p)
            .and_then(|c| c.expr.as_ref())
            .is_some_and(|e| self.bit(e))
    }
    /// Propagate through assigns and gates until stable.
    fn run(&mut self) {
        for _ in 0..10_000 {
            let mut changed = false;
            let mut put = |s: &mut Self, k: Option<(String, Option<i64>)>, v: bool| {
                if let Some(k) = k
                    && s.vals.get(&k) != Some(&v)
                {
                    s.vals.insert(k, v);
                    changed = true;
                }
            };
            for a in &self.m.assigns {
                let v = self.bit(&a.rhs);
                put(self, key(&a.lhs), v);
            }
            for i in &self.m.instances {
                let v = match &*i.type_name {
                    "q3_inv" => !self.pin(i, "A"),
                    "q3_and2" => self.pin(i, "A") & self.pin(i, "B"),
                    "q3_or2" => self.pin(i, "A") | self.pin(i, "B"),
                    "q3_xor2" => self.pin(i, "A") ^ self.pin(i, "B"),
                    "q3_mux2" => {
                        if self.pin(i, "S") {
                            self.pin(i, "B")
                        } else {
                            self.pin(i, "A")
                        }
                    }
                    _ => continue,
                };
                let y = i.conns.iter().find(|c| &*c.pin == "Y");
                put(self, y.and_then(|c| c.expr.as_ref()).and_then(key), v);
            }
            if !changed {
                return;
            }
        }
        panic!("combinational loop");
    }
    /// Value of `name[w-1:0]` (1 bit: plain `name`).
    fn get(&self, name: &str, w: usize) -> u64 {
        let mut v = 0;
        for i in 0..w {
            let k = (name.to_string(), if w == 1 { None } else { Some(i as i64) });
            let b = self
                .vals
                .get(&k)
                .or_else(|| self.vals.get(&(name.to_string(), Some(i as i64))))
                .copied()
                .unwrap_or(false);
            if b {
                v |= 1 << i;
            }
        }
        v
    }
    /// D input of flop `name`.
    fn d(&self, name: &str) -> bool {
        let i = self
            .m
            .instances
            .iter()
            .find(|i| &*i.name == name)
            .unwrap_or_else(|| panic!("no flop {name}"));
        self.pin(i, "D")
    }
}

/// Evaluate `out[w]` of module `m` for the given inputs.
fn eval(m: &nl::Module, ins: &[(&str, usize, u64)], out: &str, w: usize) -> u64 {
    let mut s = Sim::new(m);
    for (n, iw, v) in ins {
        s.set(n, *iw, *v);
    }
    s.run();
    s.get(out, w)
}

// ---------------------------------------------------------------- phase 1

#[test]
fn p1_keyed_replicated_and_type_keyed_parameter_tables() {
    let m = clean(
        "module t(output logic [31:0] k, output logic [15:0] r, output logic [7:0] i, output logic [3:0] p);\n\
           localparam logic [7:0] T [4] = '{0: 8'd1, 2: 8'd4, default: 8'hFF};\n\
           localparam logic [3:0] R [4] = '{2{4'd3, 4'd5}};\n\
           localparam int I [3] = '{int: 7};\n\
           localparam int J [0:2] = '{2: 9, 0: 1, 1: 5};\n\
           localparam logic [3:0] P = '{default: 1'b1};\n\
           assign k = {T[0], T[1], T[2], T[3]};\n\
           assign r = {R[0], R[1], R[2], R[3]};\n\
           assign i = {4'(I[1]), 4'(J[0] + J[1] + J[2])};\n\
           assign p = P;\n\
         endmodule\n",
    );
    assert_eq!(eval(&m, &[], "k", 32), 0x01FF_04FF);
    assert_eq!(eval(&m, &[], "r", 16), 0x3535);
    assert_eq!(eval(&m, &[], "i", 8), 0x7F); // 1 + 5 + 9 = 15
    assert_eq!(eval(&m, &[], "p", 4), 0xF);
}

#[test]
fn p1_packed_vector_array_and_struct_targets() {
    let m = clean(
        "module t(input logic [3:0] a, output logic [7:0] v, output logic [7:0] d,\n\
                  output logic [15:0] pa, output logic [15:0] pb, output logic [7:0] s1,\n\
                  output logic [7:0] s2, output logic [7:0] s3, output logic [15:0] n);\n\
           typedef struct packed { logic [3:0] a; logic b; logic [2:0] c; } s_t;\n\
           typedef struct packed { s_t x; logic [7:0] y; } n_t;\n\
           logic [3:0][3:0] arr, arr2;\n\
           s_t q1, q2, q3; n_t nn;\n\
           assign v = '{0: 1'b1, 7: 1'b1, default: 1'b0};\n\
           assign d = '{default: 4'h5};\n\
           assign arr = '{default: 4'h5};\n\
           assign arr2 = '{3: a, default: '0};\n\
           assign pa = arr; assign pb = arr2;\n\
           assign q1 = '{a: 4'h9, c: 3'd5, default: 1'b1};\n\
           assign q2 = '{4'h1, 1'b0, 3'd2};\n\
           assign q3 = '{logic [3:0]: 4'h3, default: '0};\n\
           assign s1 = q1; assign s2 = q2; assign s3 = q3;\n\
           always_comb nn = '{x: '{a: a, default: '0}, y: 8'hAA};\n\
           assign n = nn;\n\
         endmodule\n",
    );
    let e = |o: &str, w: usize| eval(&m, &[("a", 4, 0xC)], o, w);
    assert_eq!(e("v", 8), 0x81);
    // every bit of an 8-bit vector takes 4'h5 truncated to one bit
    assert_eq!(e("d", 8), 0xFF);
    // every 4-bit element takes 4'h5
    assert_eq!(e("pa", 16), 0x5555);
    assert_eq!(e("pb", 16), 0xC000);
    assert_eq!(e("s1", 8), 0b1001_1101);
    assert_eq!(e("s2", 8), 0b0001_0010);
    assert_eq!(e("s3", 8), 0b0011_0000);
    assert_eq!(e("n", 16), 0xC0AA);
}

#[test]
fn p1_whole_memory_assignment() {
    let m = clean(
        "module t(input logic clk, input logic rst_n, input logic we, input logic [1:0] wa,\n\
                  input logic [7:0] wd, output logic [7:0] m0, output logic [7:0] c1);\n\
           logic [7:0] mem [4];\n\
           logic [7:0] tab [0:3];\n\
           logic [7:0] cp [4];\n\
           always_ff @(posedge clk or negedge rst_n)\n\
             if (!rst_n) mem <= '{default: '0};\n\
             else if (we) mem[wa] <= wd;\n\
           always_comb begin\n\
             tab = '{8'd10, 8'd11, 8'd12, 8'd13};\n\
             tab[2] = 8'd99;\n\
             cp = tab;\n\
           end\n\
           assign m0 = mem[0];\n\
           assign c1 = cp[1] + cp[2];\n\
         endmodule\n",
    );
    // one reset flop per memory bit
    for w in 0..4 {
        for b in 0..8 {
            let n = format!("mem[{w}][{b}]");
            let i = m.instances.iter().find(|i| *i.name == *n).unwrap();
            assert_eq!(&*i.type_name, "q3_dffre", "{n}");
        }
    }
    assert_eq!(eval(&m, &[], "c1", 8), 11 + 99);
}

#[test]
fn p1_pattern_errors() {
    let wrap = |decl: &str| {
        format!(
            "module t(output logic [7:0] y);\n\
               typedef struct packed {{ logic [3:0] a; logic [3:0] b; }} s_t;\n\
               s_t s; logic [7:0] mem [4];\n\
               {decl}\n\
               assign y = s;\n\
             endmodule\n"
        )
    };
    for (decl, want) in [
        ("assign s = '{a: 1, a: 2};", "duplicate key 'a'"),
        ("assign s = '{a: 1};", "no value to member 'b'"),
        ("assign s = '{c: 1, default: 0};", "not a member"),
        ("assign s = '{1, b: 2};", "mixes positional and keyed"),
        ("assign s = '{1, 2, 3};", "3 item(s) but its target has 2"),
        ("assign s = '{0: 1, default: 0};", "member names as keys"),
        (
            "localparam logic [3:0] T [4] = '{4: 1, default: 0};",
            "index 4 is out of range",
        ),
        (
            "localparam logic [3:0] T [4] = '{3{4'd1}};",
            "replicated assignment pattern has 3",
        ),
        (
            "localparam logic [3:0] T [4] = '{0: 1, 0: 2, default: 0};",
            "duplicate key '0'",
        ),
        (
            "always_comb mem = '{0: 8'd1, 1: 8'd2};",
            "no value to element 2",
        ),
        (
            "localparam logic [3:0] T [2] = '{default: 1, default: 2};",
            "duplicate 'default'",
        ),
    ] {
        let e = error_list(&wrap(decl));
        assert_eq!(e.len(), 1, "{decl}: {e:?}");
        assert_eq!(e[0].0, "HDL-E05", "{decl}");
        assert!(e[0].1.contains(want), "{decl}: {e:?}");
    }
}

// ---------------------------------------------------------------- phase 2

#[test]
fn p2_priority_encoder_for_with_break() {
    let m = clean(
        "module t(input logic [7:0] req, output logic [2:0] idx, output logic found);\n\
           always_comb begin\n\
             idx = '0; found = 1'b0;\n\
             for (int i = 0; i < 8; i++) begin\n\
               if (req[i]) begin idx = 3'(i); found = 1'b1; break; end\n\
             end\n\
           end\n\
         endmodule\n",
    );
    for req in 0..256u64 {
        let want = if req == 0 {
            0
        } else {
            req.trailing_zeros() as u64
        };
        assert_eq!(eval(&m, &[("req", 8, req)], "idx", 3), want, "req={req:#x}");
        assert_eq!(eval(&m, &[("req", 8, req)], "found", 1), (req != 0) as u64);
    }
}

#[test]
fn p2_while_and_do_while_with_a_variable_counter() {
    // the counter is a variable; `break` depends on a signal
    let m = clean(
        "module t(input logic [7:0] req, output logic [3:0] w, output logic [3:0] dw);\n\
           int i, j;\n\
           always_comb begin\n\
             i = 0;\n\
             while (i < 8) begin\n\
               if (req[i]) break;\n\
               i++;\n\
             end\n\
             w = 4'(i);\n\
           end\n\
           always_comb begin\n\
             j = 0; dw = '0;\n\
             do begin\n\
               if (req[j]) dw = dw + 4'd1;\n\
               j = j + 1;\n\
             end while (j < 4);\n\
           end\n\
         endmodule\n",
    );
    for req in 0..256u64 {
        let want = if req == 0 {
            8
        } else {
            req.trailing_zeros() as u64
        };
        assert_eq!(eval(&m, &[("req", 8, req)], "w", 4), want, "req={req:#x}");
        let ones = (req & 0xF).count_ones() as u64;
        assert_eq!(eval(&m, &[("req", 8, req)], "dw", 4), ones, "req={req:#x}");
    }
}

#[test]
fn p2_repeat_shift_and_forever_with_counted_break() {
    let m = clean(
        "module t(input logic clk, input logic [7:0] x, input logic din,\n\
                  output logic [7:0] y, output logic [7:0] acc, output logic [7:0] sr);\n\
           localparam int N = 3;\n\
           always_comb begin\n\
             y = x;\n\
             repeat (2) y = y << 1;\n\
           end\n\
           int k;\n\
           always_comb begin\n\
             acc = '0; k = 0;\n\
             forever begin\n\
               if (k == 3) break;\n\
               acc = acc + x;\n\
               k++;\n\
             end\n\
           end\n\
           always_ff @(posedge clk) begin\n\
             logic [7:0] t;\n\
             t = sr;\n\
             repeat (N) t = {t[6:0], din};\n\
             sr <= t;\n\
           end\n\
         endmodule\n",
    );
    for x in [0u64, 1, 5, 0x41, 0xFF] {
        assert_eq!(eval(&m, &[("x", 8, x)], "y", 8), (x << 2) & 0xFF);
        assert_eq!(eval(&m, &[("x", 8, x)], "acc", 8), (3 * x) & 0xFF);
    }
    // sr <= {sr[4:0], din, din, din}
    for (sr, din) in [(0x00u64, 1u64), (0xA5, 0), (0x5A, 1)] {
        let mut s = Sim::new(&m);
        s.set("sr", 8, sr);
        s.set("din", 1, din);
        s.run();
        let want = ((sr << 3) | (din * 7)) & 0xFF;
        for b in 0..8 {
            assert_eq!(s.d(&format!("sr[{b}]")), (want >> b) & 1 == 1, "sr={sr:#x}");
        }
    }
}

#[test]
fn p2_nested_loops_with_continue() {
    let m = clean(
        "module t(input logic [3:0] a, input logic [3:0] skip, output logic [3:0] cnt);\n\
           always_comb begin\n\
             cnt = '0;\n\
             for (int i = 0; i < 4; i++) begin\n\
               if (skip[i]) continue;\n\
               for (int j = 0; j < 4; j++) begin\n\
                 if (j == i) continue;\n\
                 if (a[j] == 1'b0) continue;\n\
                 cnt = cnt + 4'(a[i]);\n\
               end\n\
             end\n\
           end\n\
         endmodule\n",
    );
    for a in 0..16u64 {
        for skip in 0..16u64 {
            let mut want = 0;
            for i in 0..4 {
                if (skip >> i) & 1 == 1 {
                    continue;
                }
                for j in 0..4 {
                    if j != i && (a >> j) & 1 == 1 {
                        want += (a >> i) & 1;
                    }
                }
            }
            let got = eval(&m, &[("a", 4, a), ("skip", 4, skip)], "cnt", 4);
            assert_eq!(got, want, "a={a} skip={skip}");
        }
    }
}

#[test]
fn p2_return_inside_while_in_a_function() {
    let m = clean(
        "module t(input logic [7:0] x, output logic [3:0] y);\n\
           function automatic logic [3:0] first_one(input logic [7:0] v);\n\
             int i;\n\
             i = 7;\n\
             while (i >= 0) begin\n\
               if (v[i]) return 4'(i);\n\
               i--;\n\
             end\n\
             return 4'hF;\n\
           endfunction\n\
           assign y = first_one(x);\n\
         endmodule\n",
    );
    for x in 0..256u64 {
        let want = if x == 0 {
            15
        } else {
            63 - x.leading_zeros() as u64
        };
        assert_eq!(eval(&m, &[("x", 8, x)], "y", 4), want, "x={x:#x}");
    }
}

#[test]
fn p2_loop_errors() {
    let wrap = |body: &str| {
        format!(
            "module t(input logic [3:0] a, output logic [3:0] y);\n\
               int i;\n\
               always_comb begin\n\
                 y = '0;\n\
                 {body}\n\
               end\n\
             endmodule\n"
        )
    };
    for (body, want) in [
        (
            "while (a != 0) y = y + 1;",
            "'while' loop condition depends on a signal",
        ),
        (
            "i = 0; do i++; while (i < a);",
            "'do-while' loop condition depends on a signal",
        ),
        (
            "repeat (a) y = y + 1;",
            "'repeat' loop count depends on a signal",
        ),
        (
            "forever begin if (a[0]) break; y = 1; end",
            "'forever' loop must leave",
        ),
        ("forever y = 1;", "does not terminate"),
        ("while (1) y = 1;", "does not terminate"),
        ("break;", "'break' outside a loop"),
        ("if (a[1]) continue;", "'continue' outside a loop"),
        ("i = 0; while (i < 4) y = y + 1;", "does not terminate"),
    ] {
        let e = error_list(&wrap(body));
        assert_eq!(e.len(), 1, "{body}: {e:?}");
        assert_eq!(e[0].0, "HDL-E05", "{body}");
        assert!(e[0].1.contains(want), "{body}: {e:?}");
    }
    // the condition of a loop names the loop in the diagnostic objects
    let (_, d) = lower(&wrap("while (a[0]) y = 1;"));
    assert!(
        d.iter()
            .any(|x| x.objects == vec!["'while' loop".to_string()]),
        "{d:?}"
    );
}

// ---------------------------------------------------------------- phase 3

#[test]
fn p3_function_output_inout_ref_and_default_arguments() {
    let m = clean(
        "module t(input logic [7:0] x, input logic [3:0] a, output logic [3:0] hi, output logic [3:0] lo,\n\
                  output logic [3:0] z, output logic [3:0] c, output logic [3:0] r, output logic [3:0] dflt);\n\
           function automatic logic [3:0] split(input logic [7:0] n, output logic [3:0] h, output logic [3:0] l);\n\
             h = n[7:4];\n\
             l = n[3:0];\n\
             return h ^ l;\n\
           endfunction\n\
           function automatic void incr(inout logic [3:0] v, input logic [3:0] k);\n\
             v = v + k;\n\
           endfunction\n\
           function automatic void dbl(ref logic [3:0] v);\n\
             v = v << 1;\n\
           endfunction\n\
           function automatic logic [3:0] add(input logic [3:0] p, input logic [3:0] q = 4'd1);\n\
             return p + q;\n\
           endfunction\n\
           always_comb z = split(x, hi, lo);\n\
           always_comb begin c = a; incr(c, 4'd2); end\n\
           always_comb begin r = a; dbl(r); void'(add(r)); end\n\
           assign dflt = add(a);\n\
         endmodule\n",
    );
    for x in [0u64, 0x12, 0xA5, 0xFF] {
        let e = |o| eval(&m, &[("x", 8, x)], o, 4);
        assert_eq!(e("hi"), x >> 4);
        assert_eq!(e("lo"), x & 0xF);
        assert_eq!(e("z"), (x >> 4) ^ (x & 0xF));
    }
    for a in 0..16u64 {
        let e = |o| eval(&m, &[("a", 4, a)], o, 4);
        assert_eq!(e("c"), (a + 2) & 0xF);
        assert_eq!(e("r"), (a << 1) & 0xF);
        assert_eq!(e("dflt"), (a + 1) & 0xF);
    }
}

#[test]
fn p3_tasks_from_combinational_and_sequential_blocks() {
    let src = "module t(input logic clk, input logic rst_n, input logic [3:0] step, input logic go,\n\
                        output logic [3:0] cnt, output logic flag, output logic [3:0] sum, output logic ovf);\n\
                 task automatic clear();\n\
                   cnt <= '0;\n\
                   flag <= 1'b0;\n\
                 endtask\n\
                 task automatic add4(input logic [3:0] p, input logic [3:0] q, output logic [3:0] s, output logic o);\n\
                   {o, s} = p + q;\n\
                 endtask\n\
                 task automatic wait_clk();\n\
                   @(posedge clk);\n\
                 endtask\n\
                 always_ff @(posedge clk or negedge rst_n)\n\
                   if (!rst_n) clear();\n\
                   else if (go) begin cnt <= cnt + step; flag <= 1'b1; end\n\
                 always_comb add4(cnt, step, sum, ovf);\n\
                 initial begin wait_clk(); end\n\
               endmodule\n";
    let (ms, d) = lower(src);
    assert!(errors(&d).is_empty(), "{d:?}");
    let w10: Vec<_> = d.iter().filter(|x| x.rule == "HDL-W10").collect();
    assert!(
        w10.iter()
            .any(|x| x.objects == vec!["wait_clk".to_string()]),
        "{d:?}"
    );
    let m = ms.iter().find(|x| x.name == "t").unwrap();
    for b in 0..4 {
        let i = m
            .instances
            .iter()
            .find(|i| *i.name == *format!("cnt[{b}]"))
            .unwrap();
        assert_eq!(&*i.type_name, "q3_dffre");
    }
    let f = m.instances.iter().find(|i| &*i.name == "flag").unwrap();
    assert_eq!(&*f.type_name, "q3_dffre");
    for cnt in [0u64, 3, 9, 15] {
        for step in [0u64, 1, 7, 15] {
            let ins = [("cnt", 4, cnt), ("step", 4, step)];
            assert_eq!(eval(m, &ins, "sum", 4), (cnt + step) & 0xF);
            assert_eq!(eval(m, &ins, "ovf", 1), (cnt + step) >> 4);
        }
    }
    // a task with timing control called from an always block is an error
    let (_, d) = lower(
        "module t(input logic clk, input logic a, output logic y);\n\
           task automatic w(); #1 y = a; endtask\n\
           always_ff @(posedge clk) w();\n\
         endmodule\n",
    );
    let e = errors(&d);
    assert_eq!(e.len(), 1, "{d:?}");
    assert_eq!(
        (e[0].rule, e[0].objects.clone()),
        ("HDL-E02", vec!["w".to_string()])
    );
}

#[test]
fn p3_argument_errors() {
    let wrap = |body: &str| {
        format!(
            "module t(input logic [3:0] a, output logic [3:0] y, output logic [3:0] o);\n\
               function automatic logic [3:0] f(input logic [3:0] p, output logic [3:0] q);\n\
                 q = p; return p;\n\
               endfunction\n\
               task automatic tk(input logic [3:0] p); y = p; endtask\n\
               {body}\n\
             endmodule\n"
        )
    };
    for (body, want) in [
        (
            "always_comb y = f(a, 4'd3);",
            "its actual must be a variable",
        ),
        (
            "always_comb y = f(a, a + 1);",
            "its actual must be a variable",
        ),
        (
            "assign y = f(a, o);",
            "cannot be called in a continuous assignment",
        ),
        ("always_comb y = f(a);", "expects 2 argument(s)"),
        ("always_comb o = tk(a);", "called in an expression"),
        ("always_comb tk(a, a);", "expects 1 argument(s)"),
    ] {
        let e = error_list(&wrap(body));
        assert_eq!(e.len(), 1, "{body}: {e:?}");
        assert_eq!(e[0].0, "HDL-E05", "{body}");
        assert!(e[0].1.contains(want), "{body}: {e:?}");
    }
    // an unpacked array argument takes an array of the same shape (phase 4)
    let e = error_list(&wrap(
        "function automatic logic g(input logic m [4]); return m[0]; endfunction\n\
         always_comb o = {3'b0, g(a)};",
    ));
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(e[0].0, "HDL-E05");
    assert!(e[0].1.contains("is an unpacked array [4]"), "{e:?}");
}

#[test]
fn parser_accepts_every_new_form() {
    let none = |_: &str, _: &str| None;
    let (f, d) = parse_rtl(
        "t.sv",
        "module t;\n\
           localparam logic [3:0] T [4] = '{0: 1, int: 2, default: 3};\n\
           localparam logic [3:0] R [4] = '{2{4'd1, 4'd2}};\n\
           task t1; input a; output b; begin b = a; end endtask\n\
           task automatic t2(ref logic [3:0] v, const ref logic [3:0] w); v = w; endtask\n\
           function automatic void f(inout logic x, output logic y); y = x; endfunction\n\
           always_comb begin\n\
             while (0) ; do ; while (0); repeat (2) ; forever break;\n\
             for (int i = 0; i < 2; i++) continue;\n\
             t1(1'b0, q); void'(g(1)); t3;\n\
           end\n\
         endmodule\n",
        &[],
        &none,
    );
    assert!(d.is_empty(), "{d:?}");
    let fs: Vec<(&str, bool, Vec<Option<q3acdc_netlist::Dir>>)> = f.modules[0]
        .items
        .iter()
        .filter_map(|i| match i {
            ast::Item::Function(f) => Some((
                f.name.as_str(),
                f.is_task,
                f.args.iter().map(|a| a.dir).collect(),
            )),
            _ => None,
        })
        .collect();
    use q3acdc_netlist::Dir::*;
    assert_eq!(
        fs,
        vec![
            ("t1", true, vec![Some(Input), Some(Output)]),
            ("t2", true, vec![Some(Inout), Some(Input)]),
            ("f", false, vec![Some(Inout), Some(Output)]),
        ]
    );
}

// ---------------------------------------------------------------- phase 4

#[test]
fn p4_two_dimensional_reads_and_writes() {
    // a constant index picks a word, a variable one builds a decoder over
    // its dimension; the write has one guard per dimension
    let m = clean(
        "module t(input logic [1:0] i, input logic j, input logic [1:0] wi, input logic wj,\n\
                  input logic [7:0] d, output logic [7:0] y, output logic [7:0] z,\n\
                  output logic [7:0] u);\n\
           logic [7:0] m [4][2];\n\
           always_comb begin\n\
             for (int a = 0; a < 4; a++)\n\
               for (int b = 0; b < 2; b++) m[a][b] = 8'(a * 16 + b);\n\
             m[wi][wj] = d;\n\
           end\n\
           assign y = m[i][j];\n\
           assign z = m[2][1];\n\
           assign u = m[i][1];\n\
         endmodule\n",
    );
    for i in 0..4u64 {
        for j in 0..2u64 {
            for wi in 0..4u64 {
                for wj in 0..2u64 {
                    let ins = [
                        ("i", 2, i),
                        ("j", 1, j),
                        ("wi", 2, wi),
                        ("wj", 1, wj),
                        ("d", 8, 0xA5),
                    ];
                    let word = |a: u64, b: u64| {
                        if a == wi && b == wj { 0xA5 } else { a * 16 + b }
                    };
                    assert_eq!(eval(&m, &ins, "y", 8), word(i, j), "{i} {j} {wi} {wj}");
                    assert_eq!(eval(&m, &ins, "z", 8), word(2, 1));
                    assert_eq!(eval(&m, &ins, "u", 8), word(i, 1));
                }
            }
        }
    }
    // every word keeps its RTL name
    let (mods, _) = lower(
        "module t(input logic clk, input logic [1:0] i, input logic [3:0] d);\n\
           logic [3:0] m [0:3][2];\n\
           always_ff @(posedge clk) m[i][1] <= d;\n\
         endmodule\n",
    );
    let t = mods.iter().find(|x| x.name == "t").unwrap();
    for a in 0..4 {
        for b in 0..4 {
            let n = format!("m[{a}][1][{b}]");
            assert!(t.instances.iter().any(|x| *x.name == *n), "{n}");
        }
    }
}

#[test]
fn p4_mixed_bounds_bit_selects_and_word_selects() {
    let m = clean(
        "module t(input logic [1:0] i, input logic j, input logic [1:0] b, input logic [1:0] x,\n\
                  output logic [3:0] w0, output logic [3:0] w1, output logic r);\n\
           logic [3:0] n [2:0][0:1];\n\
           always_comb begin\n\
             n = '{default: 4'hF};\n\
             n[i][j][1:0] = x;\n\
             n[0][j][b] = 1'b0;\n\
           end\n\
           assign w0 = n[1][0];\n\
           assign w1 = n[0][1];\n\
           assign r = n[i][j][b];\n\
         endmodule\n",
    );
    for i in 0..3u64 {
        for j in 0..2u64 {
            for b in 0..4u64 {
                let ins = [("i", 2, i), ("j", 1, j), ("b", 2, b), ("x", 2, 1)];
                let word = |a: u64, c: u64| {
                    let mut v = 0xFu64;
                    if a == i && c == j {
                        v = (v & !3) | 1;
                    }
                    if a == 0 && c == j {
                        v &= !(1 << b);
                    }
                    v
                };
                assert_eq!(eval(&m, &ins, "w0", 4), word(1, 0), "{i} {j} {b}");
                assert_eq!(eval(&m, &ins, "w1", 4), word(0, 1), "{i} {j} {b}");
                assert_eq!(eval(&m, &ins, "r", 1), (word(i, j) >> b) & 1, "{i} {j} {b}");
            }
        }
    }
}

#[test]
fn p4_sub_arrays_and_nested_patterns() {
    let m = clean(
        "module t(input logic k, input logic [1:0] s, output logic [7:0] o1, output logic [7:0] o2,\n\
                  output logic [7:0] o3, output logic [7:0] o4);\n\
           logic [7:0] a [2][3];\n\
           logic [7:0] b [0:1][0:2];\n\
           logic [7:0] r [3];\n\
           logic [7:0] c [2][3];\n\
           always_comb begin\n\
             a = '{'{8'd1, 8'd2, 8'd3}, '{8'd4, 8'd5, 8'd6}};\n\
             b = a;\n\
             r = a[k];\n\
             b[0] = r;\n\
             c = '{1: '{default: 8'd9}, default: '{8'd7, 8'd8, 8'd10}};\n\
           end\n\
           assign o1 = b[0][s];\n\
           assign o2 = b[1][2];\n\
           assign o3 = c[0][s];\n\
           assign o4 = c[1][s];\n\
         endmodule\n",
    );
    for k in 0..2u64 {
        for s in 0..3u64 {
            let ins = [("k", 1, k), ("s", 2, s)];
            assert_eq!(eval(&m, &ins, "o1", 8), k * 3 + s + 1, "{k} {s}");
            assert_eq!(eval(&m, &ins, "o2", 8), 6);
            assert_eq!(eval(&m, &ins, "o3", 8), [7, 8, 10][s as usize]);
            assert_eq!(eval(&m, &ins, "o4", 8), 9);
        }
    }
}

#[test]
fn p4_memory_reset_and_loop_writes() {
    let (mods, d) = lower(
        "module t(input logic clk, input logic rst_n, input logic we, input logic [1:0] wa,\n\
                  input logic wb, input logic [3:0] wd, output logic [3:0] q);\n\
           logic [3:0] mem [4][2];\n\
           logic [3:0] tab [2][2];\n\
           always_ff @(posedge clk or negedge rst_n)\n\
             if (!rst_n) mem <= '{default: '0};\n\
             else if (we) mem[wa][wb] <= wd;\n\
           always_ff @(posedge clk or negedge rst_n)\n\
             if (!rst_n) begin\n\
               for (int i = 0; i < 2; i++)\n\
                 for (int j = 0; j < 2; j++) tab[i][j] <= 4'(i + j);\n\
             end else tab[wb] <= mem[wa];\n\
           assign q = mem[3][1] ^ tab[1][0];\n\
         endmodule\n",
    );
    assert!(errors(&d).is_empty(), "{d:?}");
    let m = mods.iter().find(|x| x.name == "t").unwrap();
    // one reset flop per memory bit
    for w in 0..4 {
        for v in 0..2 {
            for b in 0..4 {
                let n = format!("mem[{w}][{v}][{b}]");
                let i = m.instances.iter().find(|i| *i.name == *n).unwrap();
                assert_eq!(&*i.type_name, "q3_dffre", "{n}");
            }
        }
    }
    for w in 0..2 {
        for v in 0..2 {
            for b in 0..4 {
                let n = format!("tab[{w}][{v}][{b}]");
                assert!(m.instances.iter().any(|i| *i.name == *n), "{n}");
            }
        }
    }
    // the D input of mem[2][1] loads wd when we, wa == 2, wb == 1
    let mut s = Sim::new(m);
    for (n, w, v) in [
        ("we", 1, 1),
        ("wa", 2, 2),
        ("wb", 1, 1),
        ("wd", 4, 0b1010),
        ("rst_n", 1, 1),
    ] {
        s.set(n, w, v);
    }
    s.run();
    assert!(s.d("mem[2][1][1]") && !s.d("mem[2][1][0]") && s.d("mem[2][1][3]"));
}

#[test]
fn p4_parameter_arrays() {
    let m = clean(
        "module t(input logic i, input logic [1:0] j, output logic [7:0] y, output logic [7:0] z,\n\
                  output logic [7:0] w, output logic [7:0] v);\n\
           localparam logic [7:0] T [2][3] = '{'{8'd1, 8'd2, 8'd3}, '{8'd4, 8'd5, 8'd6}};\n\
           localparam logic [7:0] D [0:1][0:1] = '{0: '{1: 8'd7, default: 8'd8}, default: 8'd9};\n\
           logic [7:0] cp [3];\n\
           always_comb cp = T[1];\n\
           assign y = T[i][j];\n\
           assign z = T[1][2] + D[0][1];\n\
           assign w = {D[0][0][3:0], D[1][1][3:0]};\n\
           assign v = cp[j];\n\
         endmodule\n",
    );
    for i in 0..2u64 {
        for j in 0..3u64 {
            let ins = [("i", 1, i), ("j", 2, j)];
            assert_eq!(eval(&m, &ins, "y", 8), i * 3 + j + 1);
            assert_eq!(eval(&m, &ins, "z", 8), 6 + 7);
            assert_eq!(eval(&m, &ins, "w", 8), 0x89);
            assert_eq!(eval(&m, &ins, "v", 8), 4 + j);
        }
    }
}

#[test]
fn p4_array_ports_word_by_word() {
    let src = "module c(input logic [3:0] d [2][2], output logic [3:0] q [2][2]);\n\
                 always_comb\n\
                   for (int i = 0; i < 2; i++)\n\
                     for (int j = 0; j < 2; j++) q[i][j] = d[j][i];\n\
               endmodule\n\
               module t(input logic [3:0] a [0:1][0:1], output logic [3:0] b [2][2]);\n\
                 c u(.d(a), .q(b));\n\
               endmodule\n";
    let m = lower(src);
    assert!(errors(&m.1).is_empty(), "{:?}", m.1);
    let c = m.0.iter().find(|x| x.name == "c").unwrap();
    let names: Vec<&str> = c.port_order.iter().map(|p| p.as_str()).collect();
    assert_eq!(
        names,
        [
            "d[0][0]", "d[0][1]", "d[1][0]", "d[1][1]", "q[0][0]", "q[0][1]", "q[1][0]", "q[1][1]"
        ]
    );
    // the child transposes its input array
    let ins = [
        ("d[0][0]", 4, 1),
        ("d[0][1]", 4, 2),
        ("d[1][0]", 4, 3),
        ("d[1][1]", 4, 4),
    ];
    assert_eq!(eval(c, &ins, "q[0][1]", 4), 3);
    assert_eq!(eval(c, &ins, "q[1][0]", 4), 2);
    assert_eq!(eval(c, &ins, "q[1][1]", 4), 4);
    // the parent connects word by word, from the left bound of each dimension
    let t = m.0.iter().find(|x| x.name == "t").unwrap();
    let u = &t.instances[0];
    let pins: Vec<&str> = u.conns.iter().map(|c| &*c.pin).collect();
    assert_eq!(
        pins,
        [
            "d[0][0]", "d[0][1]", "d[1][0]", "d[1][1]", "q[0][0]", "q[0][1]", "q[1][0]", "q[1][1]"
        ]
    );
    let conn = |p: &str| match u.conns.iter().find(|c| &*c.pin == p).unwrap().expr.as_ref() {
        Some(nl::Expr::Concat(parts)) => match &parts[0] {
            nl::Expr::Ref { name, .. } => name.to_string(),
            e => format!("{e:?}"),
        },
        Some(nl::Expr::Ref { name, .. }) => name.to_string(),
        e => format!("{e:?}"),
    };
    assert_eq!(conn("d[1][0]"), "a[1][0]");
    assert_eq!(conn("q[0][1]"), "b[0][1]");
}

#[test]
fn p4_array_arguments() {
    let m = clean(
        "module t(input logic [1:0] k, input logic [3:0] x, output logic [5:0] s,\n\
                  output logic [3:0] o0, output logic [3:0] o1);\n\
           logic [3:0] m [4][4];\n\
           logic [3:0] r [2];\n\
           function automatic logic [5:0] sum(input logic [3:0] v [4]);\n\
             logic [5:0] acc;\n\
             acc = '0;\n\
             for (int i = 0; i < 4; i++) acc += 6'(v[i]);\n\
             return acc;\n\
           endfunction\n\
           task automatic fill(output logic [3:0] o [2], input logic [3:0] y);\n\
             o[0] = y; o[1] = ~y;\n\
           endtask\n\
           always_comb begin\n\
             for (int a = 0; a < 4; a++)\n\
               for (int b = 0; b < 4; b++) m[a][b] = 4'(a + b);\n\
             s = sum(m[k]);\n\
             fill(r, x);\n\
           end\n\
           assign o0 = r[0];\n\
           assign o1 = r[1];\n\
         endmodule\n",
    );
    for k in 0..4u64 {
        let ins = [("k", 2, k), ("x", 4, 0b0110)];
        assert_eq!(eval(&m, &ins, "s", 6), 4 * k + 6, "{k}");
        assert_eq!(eval(&m, &ins, "o0", 4), 0b0110);
        assert_eq!(eval(&m, &ins, "o1", 4), 0b1001);
    }
}

#[test]
fn p4_errors() {
    let wrap = |body: &str| {
        format!(
            "module t(input logic [1:0] i, output logic [7:0] y);\n\
               logic [7:0] m [4][2];\n\
               logic [7:0] r [3];\n\
               logic [7:0] s [2];\n\
               function automatic logic [7:0] g(input logic [7:0] v [2]); return v[0]; endfunction\n\
               {body}\n\
             endmodule\n"
        )
    };
    for (body, want) in [
        ("assign y = m[1];", "is a sub-array [2]"),
        ("assign y = m[i] + 1;", "is a sub-array [2]"),
        ("always_comb m[1] = 8'd3;", "is a sub-array [2]"),
        ("always_comb m[1] = r;", "have different sizes"),
        ("always_comb y = g(r);", "is an unpacked array [2]"),
        ("always_comb y = g(m);", "is an unpacked array [2]"),
        ("always_comb y = g(y);", "is an unpacked array [2]"),
        ("always_comb {m[1], y} = 16'd0;", "is a sub-array [2]"),
        ("logic big [1024][1025];", "is too large"),
        (
            "localparam logic [3:0] P [2][2] = '{4'd1, '{4'd2, 4'd3}};",
            "needs an assignment pattern",
        ),
        (
            "localparam logic [7:0] P [2][2] = '{default: 0};\n\
             assign y = P[i[0]];",
            "is a sub-array [2]",
        ),
    ] {
        let e = error_list(&wrap(body));
        assert_eq!(e.len(), 1, "{body}: {e:?}");
        assert_eq!(e[0].0, "HDL-E05", "{body}");
        assert!(e[0].1.contains(want), "{body}: {e:?}");
    }
    // an unpacked array argument has no default value
    let e = error_list(&wrap(
        "function automatic logic [7:0] h(input logic [7:0] v [2] = '{default: 0});\n\
           return v[1];\n\
         endfunction\n\
         always_comb y = h();",
    ));
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(e[0].0, "HDL-E02");
    assert!(
        e[0].1
            .contains("default value of unpacked array argument 'v'")
    );
    // valid: a sub-array for a sub-array argument, a whole-row copy
    assert!(error_list(&wrap("always_comb begin y = g(m[i]); s = m[3]; end")).is_empty());
    // array ports: the shapes must match
    let ports = |conn: &str| {
        format!(
            "module c(input logic [3:0] d [2][2], output logic [3:0] q);\n\
               assign q = d[1][0];\n\
             endmodule\n\
             module t(output logic [3:0] y);\n\
               logic [3:0] a [2][2]; logic [3:0] b [4]; logic [3:0] w [2][2];\n\
               assign a = '{{default: '0}};\n\
               assign b = '{{default: '0}};\n\
               {conn}\n\
             endmodule\n"
        )
    };
    assert!(error_list(&ports("c u(.d(a), .q(y));")).is_empty());
    for conn in [
        "c u(.d(b), .q(y));",
        "c u(.d(y), .q(y));",
        "c u(.d(a[0]), .q(y));",
    ] {
        let e = error_list(&ports(conn));
        assert_eq!(e.len(), 1, "{conn}: {e:?}");
        assert_eq!(e[0].0, "HDL-E05", "{conn}");
        assert!(
            e[0].1.contains("is an unpacked array [2][2]"),
            "{conn}: {e:?}"
        );
    }
    let e = error_list(&ports("c u [1:0] (.d(a), .q());"));
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(e[0].0, "HDL-E02");
    // an output array port needs variables
    let e = error_list(
        "module c(output logic [3:0] q [2]);\n\
           assign q = '{4'd1, 4'd2};\n\
         endmodule\n\
         module t;\n\
           localparam logic [3:0] T [2] = '{4'd3, 4'd4};\n\
           c u(.q(T));\n\
         endmodule\n",
    );
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(e[0].0, "HDL-E05");
    assert!(e[0].1.contains("connected to an expression"), "{e:?}");
}

#[test]
fn p4_three_dimensions_and_inout_arrays() {
    let m = clean(
        "module t(input logic i, input logic [1:0] j, input logic k, input logic [1:0] b,\n\
                  output logic r, output logic [3:0] w);\n\
           logic [3:0] m [2][3][0:1];\n\
           task automatic bump(inout logic [3:0] v [0:1]);\n\
             v[0] = v[0] + 4'd1; v[1] = v[1] ^ v[0];\n\
           endtask\n\
           always_comb begin\n\
             for (int x = 0; x < 2; x++)\n\
               for (int y = 0; y < 3; y++)\n\
                 for (int z = 0; z < 2; z++) m[x][y][z] = 4'(x * 6 + y * 2 + z);\n\
             bump(m[1][j]);\n\
           end\n\
           assign r = m[i][j][k][b];\n\
           assign w = m[1][2][1];\n\
         endmodule\n",
    );
    for i in 0..2u64 {
        for j in 0..3u64 {
            for k in 0..2u64 {
                for b in 0..4u64 {
                    let ins = [("i", 1, i), ("j", 2, j), ("k", 1, k), ("b", 2, b)];
                    let word = |x: u64, y: u64, z: u64| {
                        let v = |z: u64| x * 6 + y * 2 + z;
                        if x == 1 && y == j {
                            let v0 = (v(0) + 1) & 0xF;
                            if z == 0 { v0 } else { v(1) ^ v0 }
                        } else {
                            v(z)
                        }
                    };
                    assert_eq!(
                        eval(&m, &ins, "r", 1),
                        (word(i, j, k) >> b) & 1,
                        "{i}{j}{k}{b}"
                    );
                    assert_eq!(eval(&m, &ins, "w", 4), word(1, 2, 1), "{j}");
                }
            }
        }
    }
}

#[test]
fn p4_parser_dimension_lists() {
    let none = |_: &str, _: &str| None;
    let (f, d) = parse_rtl(
        "t.sv",
        "module t(input logic [3:0] p [2][0:1]);\n\
           localparam logic [3:0] T [2][3] = '{default: 0};\n\
           logic [7:0] m [4][2][0:1], n [8];\n\
           function automatic logic f(input logic a [2][2]); return a[0][0]; endfunction\n\
         endmodule\n",
        &[],
        &none,
    );
    assert!(d.is_empty(), "{d:?}");
    let dims: Vec<(String, usize)> = f.modules[0]
        .items
        .iter()
        .filter_map(|i| match i {
            ast::Item::Var(v) => Some((v.name.clone(), v.array.len())),
            ast::Item::Param(p) => Some((p.name.clone(), p.array.len())),
            ast::Item::Function(f) => Some((f.name.clone(), f.args[0].array.len())),
            _ => None,
        })
        .collect();
    let want: Vec<(String, usize)> = [("p", 2), ("T", 2), ("m", 3), ("n", 1), ("f", 2)]
        .iter()
        .map(|(n, k)| (n.to_string(), *k))
        .collect();
    assert_eq!(dims, want);
}
