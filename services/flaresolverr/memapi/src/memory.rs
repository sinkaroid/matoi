use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

const DEFAULT_PAGE_SIZE: u64 = 4096;

static PAGE_SIZE: LazyLock<u64> = LazyLock::new(detect_page_size);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub rss_bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MemoryStats {
    pub memory_bytes: i64,
    pub memory_limit_bytes: i64,
    pub source: &'static str,
}

/// Detects the OS page size without FFI by inspecting `/proc/self/auxv` (`AT_PAGESZ = 6`),
/// falling back to `getconf PAGESIZE` and finally 4096 bytes.
fn detect_page_size() -> u64 {
    if let Ok(auxv) = fs::read("/proc/self/auxv")
        && let Some(sz) = parse_auxv_page_size(&auxv)
    {
        return sz;
    }

    if let Ok(out) = std::process::Command::new("getconf")
        .arg("PAGESIZE")
        .output()
        && out.status.success()
        && let Ok(s) = std::str::from_utf8(&out.stdout)
        && let Ok(sz) = s.trim().parse::<u64>()
        && sz > 0
    {
        return sz;
    }

    DEFAULT_PAGE_SIZE
}

/// Parses Linux auxiliary vector `(usize, usize)` entries for `AT_PAGESZ` (type 6).
fn parse_auxv_page_size(raw: &[u8]) -> Option<u64> {
    const AT_NULL: usize = 0;
    const AT_PAGESZ: usize = 6;
    let word_size = std::mem::size_of::<usize>();
    let pair_size = word_size * 2;

    for chunk in raw.chunks_exact(pair_size) {
        let (key_slice, val_slice) = chunk.split_at_checked(word_size)?;
        let key_bytes: [u8; std::mem::size_of::<usize>()] = key_slice.try_into().ok()?;
        let val_bytes: [u8; std::mem::size_of::<usize>()] = val_slice.try_into().ok()?;
        let key = usize::from_ne_bytes(key_bytes);
        let val = usize::from_ne_bytes(val_bytes);
        if key == AT_NULL {
            break;
        }
        if key == AT_PAGESZ && val > 0 {
            return Some(val as u64);
        }
    }
    None
}

/// Extracts `ppid` from `/proc/<pid>/stat`, handling process names containing spaces or `)`.
pub(crate) fn parse_stat_ppid(stat_content: &str) -> Option<u32> {
    let rparen = stat_content.rfind(')')?;
    let after_comm = stat_content.get(rparen + 1..)?;
    let mut fields = after_comm.split_whitespace();
    let _state = fields.next()?;
    fields.next()?.parse::<u32>().ok()
}

/// Extracts resident set size in bytes from `/proc/<pid>/statm`.
pub(crate) fn parse_statm_rss_bytes(statm_content: &str, page_size: u64) -> Option<i64> {
    let rss_pages = statm_content
        .split_whitespace()
        .nth(1)?
        .parse::<u64>()
        .ok()?;
    i64::try_from(rss_pages.saturating_mul(page_size)).ok()
}

/// Sums RSS bytes of `pid` and all recursive descendants while excluding `self_pid` and cycles.
pub(crate) fn sum_descendant_rss(
    pid: u32,
    procs: &HashMap<u32, ProcInfo>,
    self_pid: u32,
    depth: usize,
    visited: &mut HashSet<u32>,
) -> i64 {
    if pid == self_pid || depth > 100 || !visited.insert(pid) {
        return 0;
    }

    let Some(info) = procs.get(&pid) else {
        return 0;
    };

    let mut total = info.rss_bytes;
    for child in procs.values() {
        if child.ppid == pid && child.pid != self_pid {
            total = total.saturating_add(sum_descendant_rss(
                child.pid,
                procs,
                self_pid,
                depth + 1,
                visited,
            ));
        }
    }
    total
}

/// Reads container cgroup memory limit matching the Go sidecar:
/// `/sys/fs/cgroup/memory.max` (v2, unless `"max"`), else `/sys/fs/cgroup/memory/memory.limit_in_bytes` (v1), else `0`.
pub(crate) fn read_cgroup_limit_from(v2_path: &Path, v1_path: &Path) -> i64 {
    if let Ok(content) = fs::read_to_string(v2_path) {
        let trimmed = content.trim();
        if trimmed != "max"
            && let Ok(limit) = trimmed.parse::<i64>()
        {
            return limit;
        }
    }

    if let Ok(content) = fs::read_to_string(v1_path)
        && let Ok(limit) = content.trim().parse::<i64>()
    {
        return limit;
    }

    0
}

/// Collects total RSS of the FlareSolverr process tree and the container cgroup limit.
pub(crate) fn get_flaresolverr_memory() -> MemoryStats {
    let memory_limit_bytes = read_cgroup_limit_from(
        Path::new("/sys/fs/cgroup/memory.max"),
        Path::new("/sys/fs/cgroup/memory/memory.limit_in_bytes"),
    );

    let Ok(entries) = fs::read_dir("/proc") else {
        return MemoryStats {
            memory_bytes: 0,
            memory_limit_bytes,
            source: "error",
        };
    };

    let page_size = *PAGE_SIZE;
    let self_pid = std::process::id();
    let mut procs = HashMap::new();
    let mut root_pid: Option<u32> = None;

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Ok(pid) = name_str.parse::<u32>() else {
            continue;
        };

        let proc_dir = entry.path();
        if let Ok(stat) = fs::read_to_string(proc_dir.join("stat"))
            && let Some(ppid) = parse_stat_ppid(&stat)
            && let Ok(statm) = fs::read_to_string(proc_dir.join("statm"))
            && let Some(rss_bytes) = parse_statm_rss_bytes(&statm, page_size)
        {
            procs.insert(
                pid,
                ProcInfo {
                    pid,
                    ppid,
                    rss_bytes,
                },
            );
        }

        if let Ok(cmdline) = fs::read(proc_dir.join("cmdline"))
            && cmdline
                .windows(b"flaresolverr.py".len())
                .any(|w| w == b"flaresolverr.py")
        {
            root_pid = Some(pid);
        }
    }

    let Some(root) = root_pid else {
        return MemoryStats {
            memory_bytes: 0,
            memory_limit_bytes,
            source: "flaresolverr not found",
        };
    };

    let mut visited = HashSet::new();
    let total_rss = sum_descendant_rss(root, &procs, self_pid, 0, &mut visited);
    if total_rss > 0 {
        MemoryStats {
            memory_bytes: total_rss,
            memory_limit_bytes,
            source: "procfs: strict process tree (flaresolverr + children)",
        }
    } else {
        MemoryStats {
            memory_bytes: 0,
            memory_limit_bytes,
            source: "unknown",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_stat_ppid_with_parens_and_spaces_in_comm() {
        let stat = "42 (python (3.11) worker) S 1 42 42 0 -1 4194304 100 0 0 0";
        assert_eq!(parse_stat_ppid(stat), Some(1));
    }

    #[test]
    fn parses_statm_rss_bytes() {
        assert_eq!(
            parse_statm_rss_bytes("12345 1024 500 10 0 800 0", 4096),
            Some(4_194_304)
        );
    }

    #[test]
    fn sums_descendant_tree_excluding_self_and_unrelated() {
        let mut procs = HashMap::new();
        procs.insert(
            10,
            ProcInfo {
                pid: 10,
                ppid: 1,
                rss_bytes: 100,
            },
        );
        procs.insert(
            20,
            ProcInfo {
                pid: 20,
                ppid: 10,
                rss_bytes: 250,
            },
        );
        procs.insert(
            30,
            ProcInfo {
                pid: 30,
                ppid: 20,
                rss_bytes: 50,
            },
        );
        procs.insert(
            99,
            ProcInfo {
                pid: 99,
                ppid: 10,
                rss_bytes: 999,
            },
        );
        procs.insert(
            77,
            ProcInfo {
                pid: 77,
                ppid: 1,
                rss_bytes: 500,
            },
        );

        let mut visited = HashSet::new();
        assert_eq!(sum_descendant_rss(10, &procs, 99, 0, &mut visited), 400);
    }

    #[test]
    fn reads_cgroup_v2_and_v1_and_missing() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("memapi_cgroup_test_{nanos}"));
        assert!(fs::create_dir_all(&dir).is_ok());

        let v2 = dir.join("memory.max");
        let v1 = dir.join("memory.limit_in_bytes");

        assert_eq!(read_cgroup_limit_from(&v2, &v1), 0);

        assert!(fs::write(&v2, "536870912\n").is_ok());
        assert_eq!(read_cgroup_limit_from(&v2, &v1), 536_870_912);

        assert!(fs::write(&v2, "max\n").is_ok());
        assert!(fs::write(&v1, "268435456\n").is_ok());
        assert_eq!(read_cgroup_limit_from(&v2, &v1), 268_435_456);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_auxv_page_size() {
        let word_size = std::mem::size_of::<usize>();
        let mut raw = Vec::new();
        raw.extend_from_slice(&1_usize.to_ne_bytes());
        raw.extend_from_slice(&99_usize.to_ne_bytes());
        raw.extend_from_slice(&6_usize.to_ne_bytes());
        raw.extend_from_slice(&16384_usize.to_ne_bytes());
        raw.extend_from_slice(&0_usize.to_ne_bytes());
        raw.extend_from_slice(&0_usize.to_ne_bytes());
        assert_eq!(raw.len(), word_size * 6);
        assert_eq!(parse_auxv_page_size(&raw), Some(16384));
    }
}
