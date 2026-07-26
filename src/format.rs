use crate::metrics::DisplayMetrics;

const HUMAN_WIDTH: usize = 7;
const RAW_WIDTH: usize = 20;
const LOAD_WIDTH: usize = 5;
const PROC_WIDTH: usize = 3;
const LATENCY_WIDTH: usize = 6;

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }

    if unit == 0 {
        format!("{bytes}B")
    } else if value < 10.0 {
        format!("{value:.1}{}", UNITS[unit])
    } else {
        format!("{value:.0}{}", UNITS[unit])
    }
}

pub fn format_raw(bytes: u64) -> String {
    bytes.to_string()
}

pub fn format_latency(milliseconds: f64) -> String {
    if !milliseconds.is_finite() || milliseconds <= 0.0 {
        "0ms".to_owned()
    } else if milliseconds < 10.0 {
        format!("{milliseconds:.1}ms")
    } else if milliseconds < 1000.0 {
        format!("{milliseconds:.0}ms")
    } else {
        format!("{:.1}s", milliseconds / 1000.0)
    }
}

fn value(bytes: u64, raw: bool) -> String {
    if raw {
        format_raw(bytes)
    } else {
        format_bytes(bytes)
    }
}

fn width(raw: bool) -> usize {
    if raw {
        RAW_WIDTH
    } else {
        HUMAN_WIDTH
    }
}

pub fn header(raw: bool) -> String {
    let w = width(raw);
    let load_width = LOAD_WIDTH * 3 + 2;
    let memory_width = w * 4 + 3;
    let vm_width = w * 3 + 2;
    let disk_width = w * 2 + LATENCY_WIDTH * 2 + 3;
    let network_width = w * 2 + 1;
    format!(
        "{:-^load_width$}  {:-^7}  {:-^memory_width$}  {:-^vm_width$}  {:-^disk_width$}  {:-^network_width$}\n{:>LOAD_WIDTH$} {:>LOAD_WIDTH$} {:>LOAD_WIDTH$} | {:>PROC_WIDTH$} {:>PROC_WIDTH$} | {:>w$} {:>w$} {:>w$} {:>w$} | {:>w$} {:>w$} {:>w$} | {:>w$} {:>w$} {:>LATENCY_WIDTH$} {:>LATENCY_WIDTH$} | {:>w$} {:>w$}",
        " load average ",
        " procs ",
        " memory ",
        if raw { " virtual memory (bytes) " } else { " virtual memory (rates B/s) " },
        " disk (B/s, service time) ",
        " network (B/s) ",
        "1m",
        "5m",
        "15m",
        "run",
        "blk",
        "used",
        "free",
        "wired",
        "compr",
        "pg-in",
        "pg-out",
        "swap-used",
        "read",
        "writ",
        "r-ms",
        "w-ms",
        "recv",
        "send",
    )
}

pub fn row(metrics: &DisplayMetrics, raw: bool) -> String {
    let w = width(raw);
    format!(
        "{:>LOAD_WIDTH$.2} {:>LOAD_WIDTH$.2} {:>LOAD_WIDTH$.2} | {:>PROC_WIDTH$} {:>PROC_WIDTH$} | {:>w$} {:>w$} {:>w$} {:>w$} | {:>w$} {:>w$} {:>w$} | {:>w$} {:>w$} {:>LATENCY_WIDTH$} {:>LATENCY_WIDTH$} | {:>w$} {:>w$}",
        metrics.load_average[0],
        metrics.load_average[1],
        metrics.load_average[2],
        metrics.runnable_processes,
        metrics.blocked_threads,
        value(metrics.used_bytes, raw),
        value(metrics.free_bytes, raw),
        value(metrics.wired_bytes, raw),
        value(metrics.compressed_bytes, raw),
        value(metrics.pagein_bytes_per_second, raw),
        value(metrics.pageout_bytes_per_second, raw),
        value(metrics.swap_used_bytes, raw),
        value(metrics.disk_read_bytes_per_second, raw),
        value(metrics.disk_write_bytes_per_second, raw),
        format_latency(metrics.disk_read_latency_ms),
        format_latency(metrics.disk_write_latency_ms),
        value(metrics.network_receive_bytes_per_second, raw),
        value(metrics.network_send_bytes_per_second, raw),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_boundaries() {
        assert_eq!(format_bytes(0), "0B");
        assert_eq!(format_bytes(1023), "1023B");
        assert_eq!(format_bytes(1024), "1.0K");
        assert_eq!(format_bytes(1536), "1.5K");
        assert_eq!(format_bytes(1024 * 1024), "1.0M");
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1.0G");
    }

    #[test]
    fn very_large_values_do_not_panic() {
        assert_eq!(format_bytes(u64::MAX), "16777216T");
    }

    #[test]
    fn raw_values_are_exact() {
        assert_eq!(format_raw(u64::MAX), u64::MAX.to_string());
    }

    #[test]
    fn latency_is_compact() {
        assert_eq!(format_latency(0.0), "0ms");
        assert_eq!(format_latency(1.25), "1.2ms");
        assert_eq!(format_latency(15.0), "15ms");
        assert_eq!(format_latency(1250.0), "1.2s");
    }

    #[test]
    fn rows_have_stable_separators_and_minimum_width() {
        let metrics = DisplayMetrics::default();
        let short = row(&metrics, false);
        let raw = row(&metrics, true);
        assert_eq!(short.matches(" | ").count(), 5);
        assert_eq!(raw.matches(" | ").count(), 5);
        assert!(raw.len() > short.len());
    }
}
