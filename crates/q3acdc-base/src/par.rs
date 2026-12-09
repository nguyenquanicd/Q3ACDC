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

/// Like [`par_map_with`], but each result goes to `sink` (on the calling
/// thread) in input order as soon as it and all before it are done, and
/// workers stay at most a bounded window ahead of the sink: the results are
/// never all held at once.
pub fn par_map_sink<T, S, R, I, F, K>(items: &[T], threads: usize, init: I, f: F, mut sink: K)
where
    T: Sync,
    R: Send,
    I: Fn() -> S + Sync,
    F: Fn(&mut S, &T) -> R + Sync,
    K: FnMut(R),
{
    let n = items.len();
    let threads = threads.max(1).min(n.max(1));
    if threads <= 1 || n < 64 {
        let mut st = init();
        for it in items {
            sink(f(&mut st, it));
        }
        return;
    }
    const CHUNK: usize = 256;
    let window = CHUNK * threads * 8;
    struct Shared<R> {
        done: std::collections::BTreeMap<usize, Vec<R>>,
        /// Items handed to the sink so far.
        consumed: usize,
        /// A worker panicked: the sink must not wait for its chunk.
        panicked: bool,
    }
    let next = AtomicUsize::new(0);
    let shared = Mutex::new(Shared {
        done: std::collections::BTreeMap::new(),
        consumed: 0,
        panicked: false,
    });
    let cv = std::sync::Condvar::new();
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut st = init();
                loop {
                    let start = next.fetch_add(CHUNK, Ordering::Relaxed);
                    if start >= n {
                        break;
                    }
                    {
                        // stay within the window ahead of the sink
                        let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
                        while start >= g.consumed + window {
                            g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
                        }
                    }
                    let end = (start + CHUNK).min(n);
                    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        items[start..end]
                            .iter()
                            .map(|it| f(&mut st, it))
                            .collect::<Vec<R>>()
                    }));
                    let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
                    match run {
                        Ok(out) => {
                            g.done.insert(start, out);
                        }
                        Err(e) => {
                            g.panicked = true;
                            drop(g);
                            cv.notify_all();
                            std::panic::resume_unwind(e);
                        }
                    }
                    drop(g);
                    cv.notify_all();
                }
            });
        }
        let mut at = 0;
        while at < n {
            let part = {
                let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if let Some(v) = g.done.remove(&at) {
                        break Some(v);
                    }
                    if g.panicked {
                        break None;
                    }
                    g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
                }
            };
            // a worker panicked: the scope re-raises its panic on join
            let Some(part) = part else { break };
            at += part.len();
            for r in part {
                sink(r);
            }
            shared.lock().unwrap_or_else(|e| e.into_inner()).consumed = at;
            cv.notify_all();
        }
    });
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
    fn sink_gets_results_in_order() {
        for threads in [1, 3, 8] {
            let v: Vec<u32> = (0..100_000).collect();
            let mut got = Vec::new();
            super::par_map_sink(
                &v,
                threads,
                || 0u64,
                |st, &x| {
                    *st += 1;
                    x * 2
                },
                |r| got.push(r),
            );
            assert_eq!(got, v.iter().map(|x| x * 2).collect::<Vec<_>>());
        }
    }

    #[test]
    fn sink_propagates_worker_panic() {
        let v: Vec<u32> = (0..10_000).collect();
        let r = std::panic::catch_unwind(|| {
            super::par_map_sink(
                &v,
                4,
                || (),
                |_, &x| {
                    assert!(x != 7777, "boom");
                    x
                },
                |_| {},
            );
        });
        assert!(r.is_err());
    }

    #[test]
    fn order_preserved() {
        let v: Vec<u32> = (0..10_000).collect();
        let a = super::par_map(&v, 8, |x| x * 2);
        let b = super::par_map(&v, 1, |x| x * 2);
        assert_eq!(a, b);
    }
}
