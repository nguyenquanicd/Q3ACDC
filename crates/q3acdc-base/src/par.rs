//! Deterministic parallel map using `std::thread::scope` and an atomic work index.
//! Output order always equals input order, independent of thread count (P0-PRD-05).

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Map `f` over `items` with up to `threads` workers. Each worker gets its own
/// state created by `init` (e.g. scratch buffers). Results keep input order.
pub fn par_map_with<T, S, R, I, F>(items: &[T], threads: usize, init: I, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    I: Fn() -> S + Sync,
    F: Fn(&mut S, &T) -> R + Sync,
{
    let n = items.len();
    let threads = threads.max(1).min(n.max(1));
    if threads <= 1 || n < 64 {
        let mut st = init();
        return items.iter().map(|it| f(&mut st, it)).collect();
    }
    const CHUNK: usize = 256;
    let next = AtomicUsize::new(0);
    let parts: Mutex<Vec<(usize, Vec<R>)>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut st = init();
                loop {
                    let start = next.fetch_add(CHUNK, Ordering::Relaxed);
                    if start >= n {
                        break;
                    }
                    let end = (start + CHUNK).min(n);
                    let out: Vec<R> = items[start..end].iter().map(|it| f(&mut st, it)).collect();
                    parts.lock().unwrap().push((start, out));
                }
            });
        }
    });
    let mut parts = parts.into_inner().unwrap();
    parts.sort_by_key(|p| p.0);
    // one allocation of the final size; each chunk is freed once moved
    let mut out = Vec::with_capacity(n);
    for (_, v) in parts {
        out.extend(v);
    }
    out
}

pub fn par_map<T, R, F>(items: &[T], threads: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    par_map_with(items, threads, || (), |_, t| f(t))
}

#[cfg(test)]
mod tests {
    #[test]
    fn order_preserved() {
        let v: Vec<u32> = (0..10_000).collect();
        let a = super::par_map(&v, 8, |x| x * 2);
        let b = super::par_map(&v, 1, |x| x * 2);
        assert_eq!(a, b);
    }
}
