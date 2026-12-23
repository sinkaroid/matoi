use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
        for (bucket, &bound) in self.buckets.iter_mut().zip(HISTOGRAM_BUCKETS.iter()) {
            if seconds <= bound {
                *bucket += 1;
            }
        }
        self.sum_nanos = self
            .sum_nanos
            .saturating_add((seconds * 1_000_000_000.0) as u64);
        self.count += 1;
    }
}

pub struct Metrics {
    start_instant: Instant,
    start_epoch_secs: u64,
    rss_bytes: AtomicU64,
    vsz_bytes: AtomicU64,
    cpu_micros: AtomicU64,
    disk_read_bytes: AtomicU64,
    disk_written_bytes: AtomicU64,
    system_total_mem: AtomicU64,
    system_used_mem: AtomicU64,
    eventloop_lag_nanos: AtomicU64,
    in_flight: Mutex<HashMap<String, AtomicI64>>,
    totals: Mutex<HashMap<MetricKey, AtomicU64>>,
    histograms: Mutex<HashMap<MetricKey, HistogramSeries>>,
}

impl Metrics {
    pub fn new() -> Self {
        let start_epoch_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let metrics = Self {
            start_instant: Instant::now(),
            start_epoch_secs,
            rss_bytes: AtomicU64::new(0),
            vsz_bytes: AtomicU64::new(0),
            cpu_micros: AtomicU64::new(0),
            disk_read_bytes: AtomicU64::new(0),
            disk_written_bytes: AtomicU64::new(0),
            system_total_mem: AtomicU64::new(0),
            system_used_mem: AtomicU64::new(0),
            eventloop_lag_nanos: AtomicU64::new(0),
            in_flight: Mutex::new(HashMap::new()),
            totals: Mutex::new(HashMap::new()),
            histograms: Mutex::new(HashMap::new()),
        };

        // Populate initial RSS/VSZ/system memory immediately on boot
        let mut sys = sysinfo::System::new();
        let pid = sysinfo::Pid::from_u32(std::process::id());
        sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), false);
        sys.refresh_memory();
        metrics.store_sysinfo_snapshot(&sys, pid);
        metrics
    }

    fn store_sysinfo_snapshot(&self, sys: &sysinfo::System, pid: sysinfo::Pid) {
        self.system_total_mem
            .store(sys.total_memory(), Ordering::Relaxed);
        self.system_used_mem
            .store(sys.used_memory(), Ordering::Relaxed);
        if let Some(proc_info) = sys.process(pid) {
            self.rss_bytes.store(proc_info.memory(), Ordering::Relaxed);
            self.vsz_bytes
                .store(proc_info.virtual_memory(), Ordering::Relaxed);
            let disk = proc_info.disk_usage();
            self.disk_read_bytes
                .fetch_add(disk.read_bytes, Ordering::Relaxed);
            self.disk_written_bytes
                .fetch_add(disk.written_bytes, Ordering::Relaxed);
        }
    }

    #[cfg_attr(
        not(all(target_os = "linux", target_env = "gnu")),
        allow(unused_variables)
    )]
    pub fn spawn_collector(self: &std::sync::Arc<Self>, malloc_trim: bool) {
        let metrics = std::sync::Arc::clone(self);
        tokio::spawn(async move {
            let mut sys = sysinfo::System::new();
            let pid = sysinfo::Pid::from_u32(std::process::id());
            let mut accumulated_cpu_secs = 0.0_f64;
            let mut interval = tokio::time::interval(Duration::from_secs(15));
            interval.tick().await; // skip immediate first tick

            loop {
                interval.tick().await;

                // 1. Measure Tokio scheduler lag
                let lag_start = Instant::now();
                let lag_metrics = std::sync::Arc::clone(&metrics);
                tokio::spawn(async move {
                    let nanos = u64::try_from(lag_start.elapsed().as_nanos()).unwrap_or(u64::MAX);
                    lag_metrics
                        .eventloop_lag_nanos
                        .store(nanos, Ordering::Relaxed);
                });

                // 2. Opt-in Linux glibc heap trimming offloaded to blocking pool
                #[cfg(all(target_os = "linux", target_env = "gnu"))]
                if malloc_trim && let Err(err) = tokio::task::spawn_blocking(trim_glibc_heap).await
                {
                    tracing::warn!("malloc_trim task failed: {err}");
                }

                // 3. Refresh only current PID + physical memory stats
                sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), false);
                sys.refresh_memory();
                metrics.store_sysinfo_snapshot(&sys, pid);

                if let Some(proc_info) = sys.process(pid) {
                    let cpu_pct = f64::from(proc_info.cpu_usage());
                    accumulated_cpu_secs += (cpu_pct / 100.0) * 15.0;
                    let micros = (accumulated_cpu_secs * 1_000_000.0) as u64;
                    metrics.cpu_micros.store(micros, Ordering::Relaxed);
                }
            }
        });
    }

    pub fn rss_and_vsz_bytes(&self) -> (u64, u64) {
        (
            self.rss_bytes.load(Ordering::Relaxed),
            self.vsz_bytes.load(Ordering::Relaxed),
        )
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
        let rss = self.rss_bytes.load(Ordering::Relaxed);
        let vsz = self.vsz_bytes.load(Ordering::Relaxed);
        let cpu_secs = (self.cpu_micros.load(Ordering::Relaxed) as f64) / 1_000_000.0;
        let disk_read = self.disk_read_bytes.load(Ordering::Relaxed);
        let disk_written = self.disk_written_bytes.load(Ordering::Relaxed);
        let lag_secs = (self.eventloop_lag_nanos.load(Ordering::Relaxed) as f64) / 1_000_000_000.0;
        let sys_total = self.system_total_mem.load(Ordering::Relaxed);
        let sys_used = self.system_used_mem.load(Ordering::Relaxed);
        let sys_free = sys_total.saturating_sub(sys_used);

        let rt_metrics = tokio::runtime::Handle::current().metrics();
        let tokio_workers = rt_metrics.num_workers();
        let tokio_queue_depth = rt_metrics.global_queue_depth();

        let mut out = String::with_capacity(6144);

        // 1. Process CPU / RAM / VSZ / Disk / Uptime / Event loop lag
        append_metric_fmt(
            &mut out,
            format_args!(
                "# HELP process_resident_set_size_bytes Resident Set Size - total physical RAM used by the process\n\
                 # TYPE process_resident_set_size_bytes gauge\n\
                 process_resident_set_size_bytes {rss}\n\n\
                 # HELP process_virtual_memory_bytes Virtual Memory Size - total virtual memory size of the process\n\
                 # TYPE process_virtual_memory_bytes gauge\n\
                 process_virtual_memory_bytes {vsz}\n\n\
                 # HELP process_start_time_seconds Start time of the process since unix epoch (seconds)\n\
                 # TYPE process_start_time_seconds gauge\n\
                 process_start_time_seconds {}\n\n\
                 # HELP process_uptime_seconds Process uptime in seconds\n\
                 # TYPE process_uptime_seconds gauge\n\
                 process_uptime_seconds {:.3}\n\n\
                 # HELP process_cpu_seconds_total Total user + system CPU time spent (seconds)\n\
                 # TYPE process_cpu_seconds_total counter\n\
                 process_cpu_seconds_total {cpu_secs:.6}\n\n\
                 # HELP process_disk_read_bytes_total Total disk read bytes\n\
                 # TYPE process_disk_read_bytes_total counter\n\
                 process_disk_read_bytes_total {disk_read}\n\n\
                 # HELP process_disk_written_bytes_total Total disk written bytes\n\
                 # TYPE process_disk_written_bytes_total counter\n\
                 process_disk_written_bytes_total {disk_written}\n\n\
                 # HELP eventloop_lag_seconds Measured Tokio scheduler delay in seconds\n\
                 # TYPE eventloop_lag_seconds gauge\n\
                 eventloop_lag_seconds {lag_secs:.9}",
                self.start_epoch_secs,
                self.start_instant.elapsed().as_secs_f64()
            ),
        );

        // 2. System RAM stats
        append_metric_fmt(
            &mut out,
            format_args!(
                "# HELP system_total_memory_bytes Total physical system memory (bytes)\n\
                 # TYPE system_total_memory_bytes gauge\n\
                 system_total_memory_bytes {sys_total}\n\n\
                 # HELP system_used_memory_bytes Used physical system memory (bytes)\n\
                 # TYPE system_used_memory_bytes gauge\n\
                 system_used_memory_bytes {sys_used}\n\n\
                 # HELP system_free_memory_bytes Free physical system memory (bytes)\n\
                 # TYPE system_free_memory_bytes gauge\n\
                 system_free_memory_bytes {sys_free}"
            ),
        );

        // 3. Tokio runtime stats
        append_metric_fmt(
            &mut out,
            format_args!(
                "# HELP tokio_worker_threads Number of Tokio worker threads\n\
                 # TYPE tokio_worker_threads gauge\n\
                 tokio_worker_threads {tokio_workers}\n\n\
                 # HELP tokio_global_queue_depth Global Tokio scheduler task queue depth\n\
                 # TYPE tokio_global_queue_depth gauge\n\
                 tokio_global_queue_depth {tokio_queue_depth}"
            ),
        );

        // 4. HTTP RED metrics
        out.push_str(
            "# HELP http_requests_in_flight Number of HTTP requests currently being processed.\n",
        );
        out.push_str("# TYPE http_requests_in_flight gauge\n");
        if let Ok(map) = self.in_flight.lock() {
            for (method, val) in map.iter() {
                append_metric_fmt(
                    &mut out,
                    format_args!(
                        "http_requests_in_flight{{method=\"{}\"}} {}",
                        escape_label(method),
                        val.load(Ordering::Relaxed)
                    ),
                );
            }
        }
        out.push('\n');

        out.push_str("# HELP http_requests_total Total number of HTTP requests.\n");
        out.push_str("# TYPE http_requests_total counter\n");
        if let Ok(map) = self.totals.lock() {
            for (k, val) in map.iter() {
                append_metric_fmt(
                    &mut out,
                    format_args!(
                        "http_requests_total{{method=\"{}\",route=\"{}\",status=\"{}\"}} {}",
                        escape_label(&k.method),
                        escape_label(&k.route),
                        k.status,
                        val.load(Ordering::Relaxed)
                    ),
                );
            }
        }
        out.push('\n');

        out.push_str("# HELP http_request_duration_seconds Latency of HTTP requests.\n");
        out.push_str("# TYPE http_request_duration_seconds histogram\n");
        if let Ok(map) = self.histograms.lock() {
            for (k, s) in map.iter() {
                let m = escape_label(&k.method);
                let r = escape_label(&k.route);
                for (bound, &count) in HISTOGRAM_BUCKETS.iter().zip(s.buckets.iter()) {
                    append_metric_fmt(
                        &mut out,
                        format_args!(
                            "http_request_duration_seconds_bucket{{method=\"{m}\",route=\"{r}\",status=\"{}\",le=\"{bound}\"}} {count}",
                            k.status
                        ),
                    );
                }
                append_metric_fmt(
                    &mut out,
                    format_args!(
                        "http_request_duration_seconds_bucket{{method=\"{m}\",route=\"{r}\",status=\"{}\",le=\"+Inf\"}} {}",
                        k.status, s.count
                    ),
                );
                let sum_secs = (s.sum_nanos as f64) / 1_000_000_000.0;
                append_metric_fmt(
                    &mut out,
                    format_args!(
                        "http_request_duration_seconds_sum{{method=\"{m}\",route=\"{r}\",status=\"{}\"}} {sum_secs:.9}",
                        k.status
                    ),
                );
                append_metric_fmt(
                    &mut out,
                    format_args!(
                        "http_request_duration_seconds_count{{method=\"{m}\",route=\"{r}\",status=\"{}\"}} {}",
                        k.status, s.count
                    ),
                );
            }
        }

        out
    }
}

fn append_metric_fmt(out: &mut String, args: std::fmt::Arguments<'_>) {
    if out.write_fmt(args).is_err() {
        tracing::warn!("Failed to format Prometheus metric line");
    }
    out.push('\n');
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn trim_glibc_heap() {
    // SAFETY: `libc::malloc_trim(0)` is thread-safe in glibc and releases free top-chunk pages without invalidating live heap pointers.
    unsafe {
        libc::malloc_trim(0);
    }
}

fn escape_label(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}
