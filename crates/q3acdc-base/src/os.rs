//! The only place for OS-dependent behaviour (P0-PLT-05).

use std::path::{Component, Path, PathBuf};

pub fn available_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
}

/// Join `rel` (always written with `/`) onto `base`, without touching the file
/// system. An absolute `rel` (`/x`, `C:/x`, `\\server\share\x`) stands on its own.
pub fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let r = Path::new(rel);
    if r.has_root() || r.is_absolute() {
        let mut p = PathBuf::new();
        for c in r.components() {
            match c {
                Component::Prefix(_) | Component::RootDir | Component::Normal(_) => p.push(c),
                Component::ParentDir => {
                    p.pop();
                }
                Component::CurDir => {}
            }
        }
        return p;
    }
    let mut p = base.to_path_buf();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                p.pop();
            }
            s => p.push(s),
        }
    }
    p
}

/// Render a path relative to `base` with `/` separators (P0-REP-03).
pub fn display_rel(base: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(base).unwrap_or(path);
    let mut out = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(s) => out.push(s.to_string_lossy().into_owned()),
            Component::ParentDir => out.push("..".into()),
            _ => {}
        }
    }
    out.join("/")
}

pub fn read_text(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    // Accept UTF-8 with or without BOM; normalise CRLF to LF for platform independence.
    let s = String::from_utf8_lossy(&bytes);
    let s = s.strip_prefix('\u{feff}').unwrap_or(&s);
    Ok(s.replace("\r\n", "\n"))
}

/// Resident memory of this process in bytes: (current, peak). Diagnostics
/// only (`Q3ACDC_TIMING`); `None` where the platform gives no cheap answer.
pub fn memory() -> Option<(u64, u64)> {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Counters {
            cb: u32,
            page_faults: u32,
            peak_working_set: usize,
            working_set: usize,
            quota_peak_paged: usize,
            quota_paged: usize,
            quota_peak_nonpaged: usize,
            quota_nonpaged: usize,
            pagefile: usize,
            peak_pagefile: usize,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32GetProcessMemoryInfo(p: isize, c: *mut Counters, cb: u32) -> i32;
        }
        let mut c = Counters {
            cb: std::mem::size_of::<Counters>() as u32,
            page_faults: 0,
            peak_working_set: 0,
            working_set: 0,
            quota_peak_paged: 0,
            quota_paged: 0,
            quota_peak_nonpaged: 0,
            quota_nonpaged: 0,
            pagefile: 0,
            peak_pagefile: 0,
        };
        // SAFETY: the pseudo-handle needs no closing; `c` is a valid,
        // correctly sized PROCESS_MEMORY_COUNTERS.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
        (ok != 0).then_some((c.working_set as u64, c.peak_working_set as u64))
    }
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string("/proc/self/status").ok()?;
        let kb = |key: &str| -> Option<u64> {
            let l = s.lines().find(|l| l.starts_with(key))?;
            l[key.len()..]
                .trim()
                .trim_end_matches("kB")
                .trim()
                .parse::<u64>()
                .ok()
                .map(|k| k * 1024)
        };
        Some((kb("VmRSS:")?, kb("VmHWM:")?))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

#[cfg(test)]
mod join_tests {
    use super::join_rel;
    use std::path::{Path, PathBuf};

    #[test]
    fn relative_and_absolute() {
        let base = Path::new("work").join("case");
        assert_eq!(join_rel(&base, "a/b.v"), base.join("a").join("b.v"));
        assert_eq!(
            join_rel(&base, "../m/./c.v"),
            Path::new("work").join("m").join("c.v")
        );
        #[cfg(windows)]
        {
            assert_eq!(join_rel(&base, "C:/x/y.v"), PathBuf::from(r"C:\x\y.v"));
            assert_eq!(join_rel(&base, "C:/x/../z.v"), PathBuf::from(r"C:\z.v"));
        }
        #[cfg(not(windows))]
        {
            assert_eq!(join_rel(&base, "/x/y.v"), PathBuf::from("/x/y.v"));
            assert_eq!(join_rel(&base, "/x/../z.v"), PathBuf::from("/z.v"));
        }
    }
}
