use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Layout, RichText, Sense, Stroke, Vec2,
};
use egui_plot::{Bar, BarChart, Legend, Line, Plot};
use macstat::format::format_bytes;
use macstat::macos;
use macstat::metrics::DisplayMetrics;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

const HISTORY_SECONDS: f64 = 5.0 * 60.0;
const DEFAULT_SAMPLE_INTERVAL_SECONDS: u64 = 3;
const SAMPLE_INTERVAL_OPTIONS: [u64; 3] = [1, 3, 5];
const MIB: f64 = 1024.0 * 1024.0;

const BLUE: Color32 = Color32::from_rgb(74, 144, 226);
const CYAN: Color32 = Color32::from_rgb(61, 201, 218);
const GREEN: Color32 = Color32::from_rgb(78, 201, 139);
const ORANGE: Color32 = Color32::from_rgb(239, 165, 65);
const PURPLE: Color32 = Color32::from_rgb(173, 120, 242);
const RED: Color32 = Color32::from_rgb(239, 91, 91);
const GRAY: Color32 = Color32::from_rgb(113, 124, 145);

#[derive(Clone)]
struct TimedMetrics {
    age_seconds: f64,
    metrics: DisplayMetrics,
}

struct SampleMessage {
    elapsed_seconds: f64,
    result: Result<DisplayMetrics, String>,
}

struct MonitorApp {
    receiver: mpsc::Receiver<SampleMessage>,
    interval_sender: mpsc::Sender<u64>,
    running: Arc<AtomicBool>,
    samples: VecDeque<TimedMetrics>,
    last_error: Option<String>,
    paused: bool,
    sample_interval_seconds: u64,
}

impl MonitorApp {
    fn new(context: &eframe::CreationContext<'_>) -> Self {
        configure_style(&context.egui_ctx);
        let (sender, receiver) = mpsc::channel();
        let (interval_sender, interval_receiver) = mpsc::channel();
        let running = Arc::new(AtomicBool::new(true));
        spawn_collector(
            Arc::clone(&running),
            sender,
            interval_receiver,
            context.egui_ctx.clone(),
        );
        Self {
            receiver,
            interval_sender,
            running,
            samples: VecDeque::with_capacity(HISTORY_SECONDS as usize + 2),
            last_error: None,
            paused: false,
            sample_interval_seconds: DEFAULT_SAMPLE_INTERVAL_SECONDS,
        }
    }

    fn receive_samples(&mut self) {
        while let Ok(message) = self.receiver.try_recv() {
            match message.result {
                Ok(metrics) => {
                    self.last_error = None;
                    if !self.paused {
                        self.samples.push_back(TimedMetrics {
                            age_seconds: message.elapsed_seconds,
                            metrics,
                        });
                        let cutoff = message.elapsed_seconds - HISTORY_SECONDS;
                        while self
                            .samples
                            .front()
                            .is_some_and(|sample| sample.age_seconds < cutoff)
                        {
                            self.samples.pop_front();
                        }
                    }
                }
                Err(error) => self.last_error = Some(error),
            }
        }
    }

    fn latest(&self) -> Option<&DisplayMetrics> {
        self.samples.back().map(|sample| &sample.metrics)
    }

    fn chart_points(&self, value: impl Fn(&DisplayMetrics) -> f64) -> Vec<[f64; 2]> {
        let Some(now) = self.samples.back().map(|sample| sample.age_seconds) else {
            return Vec::new();
        };
        self.samples
            .iter()
            .map(|sample| [sample.age_seconds - now, value(&sample.metrics)])
            .collect()
    }

    fn buckets(&self) -> Vec<Bucket> {
        let Some(now) = self.samples.back().map(|sample| sample.age_seconds) else {
            return Vec::new();
        };
        let mut buckets = Vec::new();
        for bucket_index in 0..60 {
            let start = -HISTORY_SECONDS + bucket_index as f64 * 5.0;
            let end = start + 5.0;
            let in_bucket: Vec<&DisplayMetrics> = self
                .samples
                .iter()
                .filter_map(|sample| {
                    let x = sample.age_seconds - now;
                    (x >= start && (x < end || bucket_index == 59)).then_some(&sample.metrics)
                })
                .collect();
            if in_bucket.is_empty() {
                continue;
            }
            let count = in_bucket.len() as f64;
            buckets.push(Bucket {
                x: start + 2.5,
                disk_read_mib: in_bucket
                    .iter()
                    .map(|m| m.disk_read_bytes_per_second as f64 / MIB)
                    .sum::<f64>()
                    / count,
                disk_write_mib: in_bucket
                    .iter()
                    .map(|m| m.disk_write_bytes_per_second as f64 / MIB)
                    .sum::<f64>()
                    / count,
                runnable: in_bucket
                    .iter()
                    .map(|m| m.runnable_processes as f64)
                    .sum::<f64>()
                    / count,
                blocked: in_bucket
                    .iter()
                    .map(|m| m.blocked_threads as f64)
                    .sum::<f64>()
                    / count,
            });
        }
        buckets
    }
}

impl eframe::App for MonitorApp {
    fn logic(&mut self, _context: &egui::Context, _frame: &mut eframe::Frame) {
        self.receive_samples();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("header")
            .frame(egui::Frame::new().fill(Color32::from_rgb(19, 23, 31)))
            .show(ui, |ui| {
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("macstat").size(24.0).strong());
                        ui.label(
                            RichText::new("Live system dashboard · rolling five minutes")
                                .color(Color32::from_gray(155)),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(16.0);
                        if ui
                            .button(if self.paused { "Resume" } else { "Pause" })
                            .clicked()
                        {
                            self.paused = !self.paused;
                        }
                        let (status_color, status) = if self.last_error.is_some() {
                            (RED, "Collector error".to_owned())
                        } else if self.paused {
                            (ORANGE, "Paused".to_owned())
                        } else if self.samples.is_empty() {
                            (ORANGE, "Starting…".to_owned())
                        } else {
                            (GREEN, format!("Live · {}s", self.sample_interval_seconds))
                        };
                        ui.colored_label(status_color, status);
                        ui.separator();
                        for seconds in SAMPLE_INTERVAL_OPTIONS.into_iter().rev() {
                            if ui
                                .selectable_label(
                                    self.sample_interval_seconds == seconds,
                                    format!("{seconds}s"),
                                )
                                .clicked()
                                && self.sample_interval_seconds != seconds
                            {
                                self.sample_interval_seconds = seconds;
                                let _ = self.interval_sender.send(seconds);
                            }
                        }
                        ui.label("Sample");
                    });
                });
                ui.add_space(12.0);
            });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(12.0);
                if let Some(error) = &self.last_error {
                    egui::Frame::new()
                        .fill(Color32::from_rgb(68, 31, 35))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(12.0)
                        .show(ui, |ui| {
                            ui.colored_label(Color32::from_rgb(255, 174, 174), error);
                        });
                    ui.add_space(10.0);
                }

                if let Some(latest) = self.latest() {
                    summary_cards(ui, latest);
                    ui.add_space(12.0);
                    memory_bar(ui, latest);
                    ui.add_space(12.0);
                    detail_cards(ui, latest);
                    ui.add_space(12.0);
                }

                let available = ui.available_width();
                if available >= 900.0 {
                    ui.columns(2, |columns| {
                        load_chart(&mut columns[0], self);
                        network_chart(&mut columns[1], self);
                    });
                    ui.add_space(12.0);
                    let buckets = self.buckets();
                    ui.columns(2, |columns| {
                        disk_chart(&mut columns[0], &buckets);
                        activity_chart(&mut columns[1], &buckets);
                    });
                } else {
                    load_chart(ui, self);
                    ui.add_space(12.0);
                    network_chart(ui, self);
                    ui.add_space(12.0);
                    let buckets = self.buckets();
                    disk_chart(ui, &buckets);
                    ui.add_space(12.0);
                    activity_chart(ui, &buckets);
                }
                ui.add_space(16.0);
            });
        });
    }
}

impl Drop for MonitorApp {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        let _ = self.interval_sender.send(self.sample_interval_seconds);
    }
}

struct Bucket {
    x: f64,
    disk_read_mib: f64,
    disk_write_mib: f64,
    runnable: f64,
    blocked: f64,
}

fn spawn_collector(
    running: Arc<AtomicBool>,
    sender: mpsc::Sender<SampleMessage>,
    interval_receiver: mpsc::Receiver<u64>,
    context: egui::Context,
) {
    thread::spawn(move || {
        let started = Instant::now();
        let mut previous = None;
        let mut interval_seconds = DEFAULT_SAMPLE_INTERVAL_SECONDS;
        while running.load(Ordering::SeqCst) {
            let result = macos::capture().map(|snapshot| {
                let metrics = DisplayMetrics::from_snapshots(&snapshot, previous.as_ref());
                previous = Some(snapshot);
                metrics
            });
            if sender
                .send(SampleMessage {
                    elapsed_seconds: started.elapsed().as_secs_f64(),
                    result: result.map_err(|error| error.to_string()),
                })
                .is_err()
            {
                break;
            }
            context.request_repaint();
            match interval_receiver.recv_timeout(Duration::from_secs(interval_seconds)) {
                Ok(new_interval_seconds) => interval_seconds = new_interval_seconds,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
}

fn configure_style(context: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = Color32::from_rgb(14, 17, 23);
    visuals.window_fill = Color32::from_rgb(23, 28, 37);
    visuals.faint_bg_color = Color32::from_rgb(26, 32, 42);
    visuals.extreme_bg_color = Color32::from_rgb(10, 13, 18);
    visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(25, 30, 39);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
    context.set_visuals(visuals);

    let mut style = (*context.global_style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style
        .text_styles
        .insert(egui::TextStyle::Heading, FontId::proportional(18.0));
    context.set_global_style(style);
}

fn summary_cards(ui: &mut egui::Ui, metrics: &DisplayMetrics) {
    ui.columns(5, |columns| {
        summary_card(
            &mut columns[0],
            "LOAD · 1M",
            &format!("{:.2}", metrics.load_average[0]),
            BLUE,
        );
        summary_card(
            &mut columns[1],
            "RUNNABLE",
            &metrics.runnable_processes.to_string(),
            GREEN,
        );
        summary_card(
            &mut columns[2],
            "MEMORY USED",
            &format_bytes(metrics.used_bytes),
            PURPLE,
        );
        summary_card(
            &mut columns[3],
            "DISK R / W",
            &format!(
                "{} / {}",
                format_bytes(metrics.disk_read_bytes_per_second),
                format_bytes(metrics.disk_write_bytes_per_second)
            ),
            ORANGE,
        );
        summary_card(
            &mut columns[4],
            "NET DOWN / UP",
            &format!(
                "{} / {}",
                format_bytes(metrics.network_receive_bytes_per_second),
                format_bytes(metrics.network_send_bytes_per_second)
            ),
            CYAN,
        );
    });
}

fn summary_card(ui: &mut egui::Ui, label: &str, value: &str, color: Color32) {
    egui::Frame::new()
        .fill(Color32::from_rgb(23, 28, 37))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.set_min_height(58.0);
            ui.label(
                RichText::new(label)
                    .size(10.0)
                    .color(Color32::from_gray(145)),
            );
            ui.label(RichText::new(value).size(20.0).strong().color(color));
        });
}

fn detail_cards(ui: &mut egui::Ui, metrics: &DisplayMetrics) {
    ui.columns(4, |columns| {
        summary_card(
            &mut columns[0],
            "PAGE IN / OUT",
            &format!(
                "{} / {}",
                format_bytes(metrics.pagein_bytes_per_second),
                format_bytes(metrics.pageout_bytes_per_second)
            ),
            BLUE,
        );
        summary_card(
            &mut columns[1],
            "SWAP USED",
            &format_bytes(metrics.swap_used_bytes),
            PURPLE,
        );
        summary_card(
            &mut columns[2],
            "READ LATENCY",
            &macstat::format::format_latency(metrics.disk_read_latency_ms),
            GREEN,
        );
        summary_card(
            &mut columns[3],
            "WRITE LATENCY",
            &macstat::format::format_latency(metrics.disk_write_latency_ms),
            ORANGE,
        );
    });
}

fn memory_bar(ui: &mut egui::Ui, metrics: &DisplayMetrics) {
    chart_frame(ui, "Memory composition", "Current physical memory", |ui| {
        let free = metrics.free_bytes as f64;
        let used = metrics.used_bytes as f64;
        let total = (free + used).max(1.0);
        let wired = (metrics.wired_bytes as f64).min(used);
        let compressed = (metrics.compressed_bytes as f64).min((used - wired).max(0.0));
        let other = (used - wired - compressed).max(0.0);
        let segments = [
            ("Other used", other, BLUE),
            ("Wired", wired, PURPLE),
            ("Compressed", compressed, ORANGE),
            ("Free", free, GREEN),
        ];
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
        let mut left = rect.left();
        for (_, bytes, color) in segments {
            let width = rect.width() * (bytes / total) as f32;
            let segment = egui::Rect::from_min_max(
                egui::pos2(left, rect.top()),
                egui::pos2((left + width).min(rect.right()), rect.bottom()),
            );
            ui.painter()
                .rect_filled(segment, CornerRadius::same(3), color);
            left += width;
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for (name, bytes, color) in segments {
                ui.colored_label(color, format!("{name} {}", format_bytes(bytes as u64)));
                ui.add_space(8.0);
            }
        });
    });
}

fn load_chart(ui: &mut egui::Ui, app: &MonitorApp) {
    chart_frame(ui, "Load average", "1m, 5m and 15m", |ui| {
        Plot::new("load_history")
            .height(220.0)
            .include_x(-HISTORY_SECONDS)
            .include_x(0.0)
            .include_y(0.0)
            .allow_drag(false)
            .allow_zoom(false)
            .legend(Legend::default())
            .show(ui, |plot| {
                plot.line(Line::new("1m", app.chart_points(|m| m.load_average[0])).color(BLUE));
                plot.line(Line::new("5m", app.chart_points(|m| m.load_average[1])).color(PURPLE));
                plot.line(Line::new("15m", app.chart_points(|m| m.load_average[2])).color(GRAY));
            });
    });
}

fn network_chart(ui: &mut egui::Ui, app: &MonitorApp) {
    chart_frame(ui, "Network throughput", "MiB/s · receive and send", |ui| {
        Plot::new("network_history")
            .height(220.0)
            .include_x(-HISTORY_SECONDS)
            .include_x(0.0)
            .include_y(0.0)
            .allow_drag(false)
            .allow_zoom(false)
            .legend(Legend::default())
            .show(ui, |plot| {
                plot.line(
                    Line::new(
                        "Receive",
                        app.chart_points(|m| m.network_receive_bytes_per_second as f64 / MIB),
                    )
                    .color(CYAN)
                    .fill(0.0),
                );
                plot.line(
                    Line::new(
                        "Send",
                        app.chart_points(|m| m.network_send_bytes_per_second as f64 / MIB),
                    )
                    .color(ORANGE),
                );
            });
    });
}

fn disk_chart(ui: &mut egui::Ui, buckets: &[Bucket]) {
    chart_frame(
        ui,
        "Disk throughput",
        "MiB/s · five-second averages",
        |ui| {
            let reads = buckets
                .iter()
                .map(|bucket| Bar::new(bucket.x - 1.1, bucket.disk_read_mib))
                .collect();
            let writes = buckets
                .iter()
                .map(|bucket| Bar::new(bucket.x + 1.1, bucket.disk_write_mib))
                .collect();
            Plot::new("disk_history")
                .height(220.0)
                .include_x(-HISTORY_SECONDS)
                .include_x(0.0)
                .include_y(0.0)
                .allow_drag(false)
                .allow_zoom(false)
                .legend(Legend::default())
                .show(ui, |plot| {
                    plot.bar_chart(BarChart::new("Read", reads).width(2.0).color(BLUE));
                    plot.bar_chart(BarChart::new("Write", writes).width(2.0).color(ORANGE));
                });
        },
    );
}

fn activity_chart(ui: &mut egui::Ui, buckets: &[Bucket]) {
    chart_frame(
        ui,
        "Thread activity",
        "Count · five-second averages",
        |ui| {
            let runnable = buckets
                .iter()
                .map(|bucket| Bar::new(bucket.x - 1.1, bucket.runnable))
                .collect();
            let blocked = buckets
                .iter()
                .map(|bucket| Bar::new(bucket.x + 1.1, bucket.blocked))
                .collect();
            Plot::new("thread_history")
                .height(220.0)
                .include_x(-HISTORY_SECONDS)
                .include_x(0.0)
                .include_y(0.0)
                .allow_drag(false)
                .allow_zoom(false)
                .legend(Legend::default())
                .show(ui, |plot| {
                    plot.bar_chart(BarChart::new("Runnable", runnable).width(2.0).color(GREEN));
                    plot.bar_chart(BarChart::new("Blocked", blocked).width(2.0).color(RED));
                });
        },
    );
}

fn chart_frame(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(Color32::from_rgb(23, 28, 37))
        .stroke(Stroke::new(1.0, Color32::from_rgb(38, 45, 58)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(16.0).strong());
            ui.label(
                RichText::new(subtitle)
                    .size(11.0)
                    .color(Color32::from_gray(145)),
            );
            contents(ui);
        });
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("macstat")
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([760.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native(
        "macstat",
        options,
        Box::new(|context| Ok(Box::new(MonitorApp::new(context)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_points_end_at_now() {
        let (_sender, receiver) = mpsc::channel();
        let (interval_sender, _interval_receiver) = mpsc::channel();
        let app = MonitorApp {
            receiver,
            interval_sender,
            running: Arc::new(AtomicBool::new(false)),
            samples: VecDeque::from([
                TimedMetrics {
                    age_seconds: 10.0,
                    metrics: DisplayMetrics::default(),
                },
                TimedMetrics {
                    age_seconds: 12.5,
                    metrics: DisplayMetrics::default(),
                },
            ]),
            last_error: None,
            paused: false,
            sample_interval_seconds: DEFAULT_SAMPLE_INTERVAL_SECONDS,
        };
        let points = app.chart_points(|_| 1.0);
        assert_eq!(points, vec![[-2.5, 1.0], [0.0, 1.0]]);
    }

    #[test]
    fn buckets_average_samples() {
        let (_sender, receiver) = mpsc::channel();
        let (interval_sender, _interval_receiver) = mpsc::channel();
        let first = DisplayMetrics {
            runnable_processes: 2,
            disk_read_bytes_per_second: MIB as u64,
            ..Default::default()
        };
        let mut second = first.clone();
        second.runnable_processes = 4;
        second.disk_read_bytes_per_second = (3.0 * MIB) as u64;
        let app = MonitorApp {
            receiver,
            interval_sender,
            running: Arc::new(AtomicBool::new(false)),
            samples: VecDeque::from([
                TimedMetrics {
                    age_seconds: 10.0,
                    metrics: first,
                },
                TimedMetrics {
                    age_seconds: 11.0,
                    metrics: second,
                },
            ]),
            last_error: None,
            paused: false,
            sample_interval_seconds: DEFAULT_SAMPLE_INTERVAL_SECONDS,
        };
        let buckets = app.buckets();
        let last = buckets.last().unwrap();
        assert_eq!(last.runnable, 3.0);
        assert_eq!(last.disk_read_mib, 2.0);
    }

    #[test]
    fn received_history_is_trimmed_to_five_minutes() {
        let (sender, receiver) = mpsc::channel();
        let (interval_sender, _interval_receiver) = mpsc::channel();
        for elapsed_seconds in [0.0, HISTORY_SECONDS + 1.0] {
            sender
                .send(SampleMessage {
                    elapsed_seconds,
                    result: Ok(DisplayMetrics::default()),
                })
                .unwrap();
        }
        let mut app = MonitorApp {
            receiver,
            interval_sender,
            running: Arc::new(AtomicBool::new(false)),
            samples: VecDeque::new(),
            last_error: None,
            paused: false,
            sample_interval_seconds: DEFAULT_SAMPLE_INTERVAL_SECONDS,
        };
        app.receive_samples();
        assert_eq!(app.samples.len(), 1);
        assert_eq!(
            app.samples.front().unwrap().age_seconds,
            HISTORY_SECONDS + 1.0
        );
    }

    #[test]
    fn latency_formatter_remains_available_to_gui() {
        assert_eq!(macstat::format::format_latency(2.5), "2.5ms");
    }

    #[test]
    fn sampling_options_are_supported_and_default_to_three_seconds() {
        assert_eq!(SAMPLE_INTERVAL_OPTIONS, [1, 3, 5]);
        assert!(SAMPLE_INTERVAL_OPTIONS.contains(&DEFAULT_SAMPLE_INTERVAL_SECONDS));
        assert_eq!(DEFAULT_SAMPLE_INTERVAL_SECONDS, 3);
    }
}
