use crate::macos::MemorySnapshot;
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayMetrics {
    pub load_average: [f64; 3],
    pub runnable_processes: u64,
    pub blocked_threads: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub wired_bytes: u64,
    pub compressed_bytes: u64,
    pub pagein_bytes_per_second: u64,
    pub pageout_bytes_per_second: u64,
    pub swap_used_bytes: u64,
    pub swap_total_bytes: u64,
    pub disk_read_bytes_per_second: u64,
    pub disk_write_bytes_per_second: u64,
    pub disk_read_latency_ms: f64,
    pub disk_write_latency_ms: f64,
    pub network_receive_bytes_per_second: u64,
    pub network_send_bytes_per_second: u64,
}

impl DisplayMetrics {
    pub fn from_snapshots(current: &MemorySnapshot, previous: Option<&MemorySnapshot>) -> Self {
        let page_size = current.page_size;
        let free_bytes = current.free_pages.saturating_mul(page_size);
        let (
            pagein_rate,
            pageout_rate,
            disk_read_rate,
            disk_write_rate,
            network_receive_rate,
            network_send_rate,
            disk_read_latency,
            disk_write_latency,
        ) = previous.map_or((0, 0, 0, 0, 0, 0, 0.0, 0.0), |old| {
            let elapsed = current
                .captured_at
                .saturating_duration_since(old.captured_at);
            (
                byte_rate(old.pageins, current.pageins, page_size, elapsed),
                byte_rate(old.pageouts, current.pageouts, page_size, elapsed),
                byte_rate(old.disk_bytes_read, current.disk_bytes_read, 1, elapsed),
                byte_rate(
                    old.disk_bytes_written,
                    current.disk_bytes_written,
                    1,
                    elapsed,
                ),
                byte_rate(
                    old.network_bytes_received,
                    current.network_bytes_received,
                    1,
                    elapsed,
                ),
                byte_rate(
                    old.network_bytes_sent,
                    current.network_bytes_sent,
                    1,
                    elapsed,
                ),
                average_latency_ms(
                    old.disk_read_time_ns,
                    current.disk_read_time_ns,
                    old.disk_read_operations,
                    current.disk_read_operations,
                ),
                average_latency_ms(
                    old.disk_write_time_ns,
                    current.disk_write_time_ns,
                    old.disk_write_operations,
                    current.disk_write_operations,
                ),
            )
        });

        Self {
            load_average: current.load_average,
            runnable_processes: current.runnable_processes,
            blocked_threads: current.blocked_threads,
            used_bytes: current.physical_bytes.saturating_sub(free_bytes),
            free_bytes,
            wired_bytes: current.wired_pages.saturating_mul(page_size),
            compressed_bytes: current.compressed_pages.saturating_mul(page_size),
            pagein_bytes_per_second: pagein_rate,
            pageout_bytes_per_second: pageout_rate,
            swap_used_bytes: current.swap_used_bytes,
            swap_total_bytes: current.swap_total_bytes,
            disk_read_bytes_per_second: disk_read_rate,
            disk_write_bytes_per_second: disk_write_rate,
            disk_read_latency_ms: disk_read_latency,
            disk_write_latency_ms: disk_write_latency,
            network_receive_bytes_per_second: network_receive_rate,
            network_send_bytes_per_second: network_send_rate,
        }
    }
}

pub fn average_latency_ms(
    previous_nanoseconds: u64,
    current_nanoseconds: u64,
    previous_operations: u64,
    current_operations: u64,
) -> f64 {
    let Some(nanoseconds) = current_nanoseconds.checked_sub(previous_nanoseconds) else {
        return 0.0;
    };
    let Some(operations) = current_operations.checked_sub(previous_operations) else {
        return 0.0;
    };
    if operations == 0 {
        0.0
    } else {
        nanoseconds as f64 / operations as f64 / 1_000_000.0
    }
}

pub fn byte_rate(previous: u64, current: u64, page_size: u64, elapsed: Duration) -> u64 {
    let Some(delta) = current.checked_sub(previous) else {
        return 0;
    };
    let seconds = elapsed.as_secs_f64();
    if seconds <= f64::EPSILON {
        return 0;
    }
    let rate = (delta as f64) * (page_size as f64) / seconds;
    if !rate.is_finite() || rate >= u64::MAX as f64 {
        u64::MAX
    } else {
        rate.round() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_rate() {
        assert_eq!(byte_rate(10, 12, 4096, Duration::from_secs(1)), 8192);
    }

    #[test]
    fn fractional_elapsed_time() {
        assert_eq!(byte_rate(10, 11, 4096, Duration::from_millis(500)), 8192);
    }

    #[test]
    fn zero_time_and_counter_reset_are_zero() {
        assert_eq!(byte_rate(1, 2, 4096, Duration::ZERO), 0);
        assert_eq!(byte_rate(2, 1, 4096, Duration::from_secs(1)), 0);
    }

    #[test]
    fn overflow_saturates() {
        assert_eq!(
            byte_rate(0, u64::MAX, u64::MAX, Duration::from_nanos(1)),
            u64::MAX
        );
    }

    #[test]
    fn latency_uses_interval_deltas() {
        assert_eq!(average_latency_ms(1_000, 4_001_000, 10, 12), 2.0);
    }

    #[test]
    fn latency_handles_no_io_and_resets() {
        assert_eq!(average_latency_ms(1, 2, 4, 4), 0.0);
        assert_eq!(average_latency_ms(2, 1, 4, 5), 0.0);
        assert_eq!(average_latency_ms(1, 2, 5, 4), 0.0);
    }
}
