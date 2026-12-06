use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Instant;

const HISTOGRAM_BUCKETS: [f64; 11] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
];

const MAX_SERIES: usize = 2_048;

#[derive(Hash, Eq, PartialEq, Clone)]
struct MetricKey {
    method: String,
    route: String,
    status: u16,
}

struct HistogramSeries {
    buckets: [u64; 11],
    sum_nanos: u64,
    count: u64,
}

impl HistogramSeries {
    fn new() -> Self {
        Self {
            buckets: [0; 11],
            sum_nanos: 0,
            count: 0,
        }
    }

    fn observe(&mut self, seconds: f64) {
        for (i, &bound) in HISTOGRAM_BUCKETS.iter().enumerate() {
            if seconds <= bound {
                self.buckets[i] += 1;
            }
        }
        self.sum_nanos = self
            .sum_nanos
            .saturating_add((seconds * 1_000_000_000.0) as u64);
        self.count += 1;
    }
}

pub struct Metrics {
    start_time: Instant,
    eventloop_lag_nanos: AtomicU64,
    in_flight: Mutex<HashMap<String, AtomicI64>>,
    totals: Mutex<HashMap<MetricKey, AtomicU64>>,
    histograms: Mutex<HashMap<MetricKey, HistogramSeries>>,
}

impl Metrics {
    pub fn new() -> Self {
        Self {
            start_time: Instant::now(),
            eventloop_lag_nanos: AtomicU64::new(0),
            in_flight: Mutex::new(HashMap::new()),
            totals: Mutex::new(HashMap::new()),
            histograms: Mutex::new(HashMap::new()),
        }
    }

    pub fn set_eventloop_lag_nanos(&self, nanos: u64) {
        self.eventloop_lag_nanos.store(nanos, Ordering::Relaxed);
    }

    pub fn inc_in_flight(&self, method: &str) {
        if let Ok(mut map) = self.in_flight.lock() {
            if let Some(counter) = map.get(method) {
                counter.fetch_add(1, Ordering::Relaxed);
            } else if map.len() < 32 {
                map.insert(method.to_owned(), AtomicI64::new(1));
            }
        }
    }

    pub fn dec_in_flight(&self, method: &str) {
        if let Ok(map) = self.in_flight.lock()
            && let Some(counter) = map.get(method)
        {
            counter.fetch_sub(1, Ordering::Relaxed);
        }
    }

    pub fn record(&self, method: &str, route: &str, status: u16, duration_secs: f64) {
        let key = MetricKey {
            method: method.to_owned(),
            route: route.to_owned(),
            status,
        };

        if let Ok(mut totals) = self.totals.lock() {
            if let Some(counter) = totals.get(&key) {
                counter.fetch_add(1, Ordering::Relaxed);
            } else if totals.len() < MAX_SERIES {
                totals.insert(key.clone(), AtomicU64::new(1));
            }
        }

        if let Ok(mut hist) = self.histograms.lock() {
            if let Some(series) = hist.get_mut(&key) {
                series.observe(duration_secs);
            } else if hist.len() < MAX_SERIES {
                let mut series = HistogramSeries::new();
                series.observe(duration_secs);
                hist.insert(key, series);
            }
        }
    }

    pub fn render_prometheus(&self) -> String {
        let mut out = String::with_capacity(4096);

        out.push_str(
            "# HELP http_requests_in_flight Number of HTTP requests currently being processed.\n",
        );
        out.push_str("# TYPE http_requests_in_flight gauge\n");
        if let Ok(map) = self.in_flight.lock() {
            for (method, val) in map.iter() {
                let _ = writeln!(
                    out,
                    "http_requests_in_flight{{method=\"{}\"}} {}",
                    escape_label(method),
                    val.load(Ordering::Relaxed)
                );
            }
        }

        out.push_str("# HELP http_requests_total Total number of HTTP requests.\n");
        out.push_str("# TYPE http_requests_total counter\n");
        if let Ok(map) = self.totals.lock() {
            for (k, val) in map.iter() {
                let _ = writeln!(
                    out,
                    "http_requests_total{{method=\"{}\",route=\"{}\",status=\"{}\"}} {}",
                    escape_label(&k.method),
                    escape_label(&k.route),
                    k.status,
                    val.load(Ordering::Relaxed)
                );
            }
        }

        out.push_str("# HELP http_request_duration_seconds Latency of HTTP requests.\n");
        out.push_str("# TYPE http_request_duration_seconds histogram\n");
        if let Ok(map) = self.histograms.lock() {
            for (k, s) in map.iter() {
                let m = escape_label(&k.method);
                let r = escape_label(&k.route);
                for (i, bound) in HISTOGRAM_BUCKETS.iter().enumerate() {
                    let _ = writeln!(
                        out,
                        "http_request_duration_seconds_bucket{{method=\"{m}\",route=\"{r}\",status=\"{}\",le=\"{bound}\"}} {}",
                        k.status, s.buckets[i]
                    );
                }
                let _ = writeln!(
                    out,
                    "http_request_duration_seconds_bucket{{method=\"{m}\",route=\"{r}\",status=\"{}\",le=\"+Inf\"}} {}",
                    k.status, s.count
                );
                let sum_secs = (s.sum_nanos as f64) / 1_000_000_000.0;
                let _ = writeln!(
                    out,
                    "http_request_duration_seconds_sum{{method=\"{m}\",route=\"{r}\",status=\"{}\"}} {sum_secs:.9}",
                    k.status
                );
                let _ = writeln!(
                    out,
                    "http_request_duration_seconds_count{{method=\"{m}\",route=\"{r}\",status=\"{}\"}} {}",
                    k.status, s.count
                );
            }
        }

        out.push_str("# HELP process_uptime_seconds Process uptime in seconds.\n");
        out.push_str("# TYPE process_uptime_seconds gauge\n");
        let _ = writeln!(
            out,
            "process_uptime_seconds {:.3}",
            self.start_time.elapsed().as_secs_f64()
        );

        out.push_str(
            "# HELP eventloop_lag_seconds Measured Tokio scheduler timer lag in seconds.\n",
        );
        out.push_str("# TYPE eventloop_lag_seconds gauge\n");
        let lag_secs = (self.eventloop_lag_nanos.load(Ordering::Relaxed) as f64) / 1_000_000_000.0;
        let _ = writeln!(out, "eventloop_lag_seconds {lag_secs:.9}");

        if let Some(rss_bytes) = read_process_rss_bytes() {
            out.push_str("# HELP process_resident_set_size_bytes Resident memory size in bytes.\n");
            out.push_str("# TYPE process_resident_set_size_bytes gauge\n");
            let _ = writeln!(out, "process_resident_set_size_bytes {rss_bytes}");
        }

        out
    }
}

pub fn read_process_rss_bytes() -> Option<u64> {
    read_statm_column_bytes(1)
}

pub fn read_process_data_bytes() -> Option<u64> {
    read_statm_column_bytes(5)
}

fn read_statm_column_bytes(col: usize) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(statm) = std::fs::read_to_string("/proc/self/statm")
            && let Some(val) = statm.split_whitespace().nth(col)
            && let Ok(pages) = val.parse::<u64>()
        {
            return Some(pages * 4096);
        }
    }
    let _ = col;
    None
}

fn escape_label(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}
