#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::string_slice,
        clippy::clone_on_ref_ptr
    )
)]

mod memory;
mod modules;

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant};

use memory::{MemoryStats, get_flaresolverr_memory};
use modules::fetch_flaresolverr_modules;

const LISTEN_ADDR: &str = "0.0.0.0:8192";
const WORKER_COUNT: usize = 4;
const QUEUE_CAPACITY: usize = 64;
const IO_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug)]
struct HttpResponse {
    status: &'static str,
    content_type: Option<&'static str>,
    body: String,
}

fn main() {
    let start_time = Instant::now();
    let cached_modules: Arc<RwLock<Vec<String>>> = Arc::new(RwLock::new(Vec::new()));

    let modules_bg = Arc::clone(&cached_modules);
    std::thread::spawn(move || {
        let fetched = fetch_flaresolverr_modules();
        if let Ok(mut guard) = modules_bg.write() {
            *guard = fetched;
        }
    });

    let listener = match TcpListener::bind(LISTEN_ADDR) {
        Ok(l) => l,
        Err(err) => {
            eprintln!("Server failed: {err}");
            std::process::exit(1);
        }
    };

    let (tx, rx) = mpsc::sync_channel::<TcpStream>(QUEUE_CAPACITY);
    let rx = Arc::new(Mutex::new(rx));

    for _ in 0..WORKER_COUNT {
        let rx = Arc::clone(&rx);
        let modules = Arc::clone(&cached_modules);
        std::thread::spawn(move || {
            loop {
                let stream = {
                    let Ok(guard) = rx.lock() else {
                        break;
                    };
                    guard.recv()
                };
                match stream {
                    Ok(stream) => handle_connection(stream, start_time, &modules),
                    Err(_) => break,
                }
            }
        });
    }

    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                if tx.try_send(stream).is_err() {
                    eprintln!("memapi worker queue saturated; dropping connection");
                }
            }
            Err(err) => eprintln!("accept error: {err}"),
        }
    }
}

fn handle_connection(
    mut stream: TcpStream,
    start_time: Instant,
    modules: &Arc<RwLock<Vec<String>>>,
) {
    // Best-effort socket timeouts for short ephemeral HTTP/metrics probes.
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let mut buf = [0_u8; 4096];
    let mut total = 0_usize;
    while let Some(dst) = buf.get_mut(total..) {
        if dst.is_empty() {
            break;
        }
        match stream.read(dst) {
            Ok(0) => break,
            Ok(n) => {
                total = total.saturating_add(n);
                let seen = buf.get(..total).unwrap_or_default();
                if total >= buf.len()
                    || seen.windows(4).any(|w| w == b"\r\n\r\n")
                    || seen.windows(2).any(|w| w == b"\n\n")
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let request = String::from_utf8_lossy(buf.get(..total).unwrap_or_default());
    let (method, path) = parse_request_line(&request);

    let response = route_request(method, path, start_time, modules);
    let raw = format_http_response(&response);
    // Best-effort response write; client may disconnect mid-flush.
    let _ = stream.write_all(raw.as_bytes());
    let _ = stream.flush();
}

fn parse_request_line(request: &str) -> (&str, &str) {
    let first_line = request.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let raw_target = parts.next().unwrap_or("/");
    let path = raw_target.split('?').next().unwrap_or("/");
    (method, path)
}

fn route_request(
    method: &str,
    path: &str,
    start_time: Instant,
    modules: &Arc<RwLock<Vec<String>>>,
) -> HttpResponse {
    if method == "OPTIONS" {
        return HttpResponse {
            status: "200 OK",
            content_type: None,
            body: String::new(),
        };
    }

    match path {
        "/memory" | "/" => {
            let stats = get_flaresolverr_memory();
            let rounded_secs = ((start_time.elapsed().as_millis() + 500) / 1000) as u64;
            let uptime = format_uptime(rounded_secs);
            let modules_snapshot = modules
                .read()
                .map_or_else(|_| Vec::new(), |guard| guard.clone());
            HttpResponse {
                status: "200 OK",
                content_type: Some("application/json"),
                body: build_memory_json(&stats, &uptime, &modules_snapshot),
            }
        }
        "/metrics" => {
            let stats = get_flaresolverr_memory();
            let uptime = start_time.elapsed().as_secs_f64();
            HttpResponse {
                status: "200 OK",
                content_type: Some("text/plain; version=0.0.4"),
                body: build_metrics_text(&stats, uptime),
            }
        }
        _ => HttpResponse {
            status: "404 Not Found",
            content_type: Some("text/plain; charset=utf-8"),
            body: "404 page not found\n".to_owned(),
        },
    }
}

fn format_http_response(resp: &HttpResponse) -> String {
    let mut out = String::with_capacity(256 + resp.body.len());
    let _ = write!(
        out,
        "HTTP/1.1 {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         Connection: close\r\n\
         Content-Length: {}\r\n",
        resp.status,
        resp.body.len()
    );
    if let Some(ct) = resp.content_type {
        let _ = write!(out, "Content-Type: {ct}\r\n");
    }
    out.push_str("\r\n");
    out.push_str(&resp.body);
    out
}

fn build_memory_json(stats: &MemoryStats, uptime: &str, modules: &[String]) -> String {
    let mem_mb = stats.memory_bytes as f64 / (1024.0 * 1024.0);
    let rss = format!("{mem_mb:.2} MB");
    let heap = if stats.memory_limit_bytes > 0 {
        let limit_mb = stats.memory_limit_bytes as f64 / (1024.0 * 1024.0);
        format!("{mem_mb:.2}/{limit_mb:.2} MB")
    } else {
        format!("{mem_mb:.2}/Unknown MB")
    };

    let mut out = String::with_capacity(256);
    let _ = write!(
        out,
        "{{\"success\":true,\"memory_mb\":{mem_mb},\"memory_bytes\":{},\"cgroup_source\":\"",
        stats.memory_bytes
    );
    push_json_escaped(&mut out, stats.source);
    out.push_str("\",\"rss\":\"");
    push_json_escaped(&mut out, &rss);
    out.push_str("\",\"heap\":\"");
    push_json_escaped(&mut out, &heap);
    out.push_str("\",\"uptime\":\"");
    push_json_escaped(&mut out, uptime);
    out.push_str("\",\"modules\":[");
    for (idx, m) in modules.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push('"');
        push_json_escaped(&mut out, m);
        out.push('"');
    }
    out.push_str("]}\n");
    out
}

fn build_metrics_text(stats: &MemoryStats, uptime_secs: f64) -> String {
    format!(
        "# HELP flaresolverr_memory_bytes Total memory usage in bytes (RSS of flaresolverr and its descendants)\n\
         # TYPE flaresolverr_memory_bytes gauge\n\
         flaresolverr_memory_bytes {}\n\
         # HELP flaresolverr_memory_limit_bytes Memory limit in bytes\n\
         # TYPE flaresolverr_memory_limit_bytes gauge\n\
         flaresolverr_memory_limit_bytes {}\n\
         # HELP flaresolverr_uptime_seconds Uptime of the sidecar in seconds\n\
         # TYPE flaresolverr_uptime_seconds counter\n\
         flaresolverr_uptime_seconds {:.6}\n",
        stats.memory_bytes, stats.memory_limit_bytes, uptime_secs
    )
}

fn format_uptime(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let minutes = (total_secs % 3600) / 60;
    let seconds = total_secs % 60;

    if hours > 0 {
        format!("{hours}h{minutes}m{seconds}s")
    } else if minutes > 0 {
        format!("{minutes}m{seconds}s")
    } else {
        format!("{seconds}s")
    }
}

fn push_json_escaped(out: &mut String, input: &str) {
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_uptime_like_go_duration() {
        assert_eq!(format_uptime(0), "0s");
        assert_eq!(format_uptime(45), "45s");
        assert_eq!(format_uptime(125), "2m5s");
        assert_eq!(format_uptime(3661), "1h1m1s");
    }

    #[test]
    fn parses_request_line_and_strips_query() {
        assert_eq!(
            parse_request_line("GET /memory?verbose=1 HTTP/1.1\r\nHost: localhost\r\n"),
            ("GET", "/memory")
        );
        assert_eq!(
            parse_request_line("OPTIONS /metrics HTTP/1.1\r\n"),
            ("OPTIONS", "/metrics")
        );
    }

    #[test]
    fn builds_memory_json_and_metrics_with_expected_schema() {
        let stats = MemoryStats {
            memory_bytes: 104_857_600,
            memory_limit_bytes: 536_870_912,
            source: "procfs: strict process tree (flaresolverr + children)",
        };
        let modules = vec!["selenium==4.20.0".to_owned(), "quote\"pkg".to_owned()];

        let json = build_memory_json(&stats, "3m12s", &modules);
        assert!(json.contains("\"success\":true"));
        assert!(json.contains("\"memory_bytes\":104857600"));
        assert!(json.contains(
            "\"cgroup_source\":\"procfs: strict process tree (flaresolverr + children)\""
        ));
        assert!(json.contains("\"rss\":\"100.00 MB\""));
        assert!(json.contains("\"heap\":\"100.00/512.00 MB\""));
        assert!(json.contains("\"uptime\":\"3m12s\""));
        assert!(json.contains("[\"selenium==4.20.0\",\"quote\\\"pkg\"]"));

        let metrics = build_metrics_text(&stats, 12.5);
        assert!(metrics.contains(
            "# HELP flaresolverr_memory_bytes Total memory usage in bytes (RSS of flaresolverr and its descendants)\n"
        ));
        assert!(metrics.contains("flaresolverr_memory_bytes 104857600\n"));
        assert!(metrics.contains("flaresolverr_memory_limit_bytes 536870912\n"));
        assert!(metrics.contains("flaresolverr_uptime_seconds 12.500000\n"));
    }

    #[test]
    fn handles_unknown_heap_and_options_cors() {
        let stats = MemoryStats {
            memory_bytes: 0,
            memory_limit_bytes: 0,
            source: "flaresolverr not found",
        };
        let json = build_memory_json(&stats, "0s", &[]);
        assert!(json.contains("\"cgroup_source\":\"flaresolverr not found\""));
        assert!(json.contains("\"heap\":\"0.00/Unknown MB\""));
        assert!(json.contains("\"modules\":[]"));

        let modules = Arc::new(RwLock::new(Vec::new()));
        let opt = route_request("OPTIONS", "/memory", Instant::now(), &modules);
        let raw = format_http_response(&opt);
        assert!(raw.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(raw.contains("Access-Control-Allow-Origin: *\r\n"));
        assert!(!raw.contains("Content-Type:"));

        let not_found = route_request("GET", "/unknown", Instant::now(), &modules);
        assert_eq!(not_found.status, "404 Not Found");
    }
}
