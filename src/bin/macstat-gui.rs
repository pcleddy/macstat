use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Layout, RichText, Sense, Stroke, Vec2,
};
use egui_plot::{Bar, BarChart, Corner, Legend, Line, Plot};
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
const SAMPLE_INTERVAL_OPTIONS: [u64; 5] = [1, 3, 5, 30, 60];
const CHART_HEIGHT: f32 = 154.0;
const CHART_PANEL_HEIGHT: f32 = 188.0;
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
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new("macstat").size(18.0).strong());
                    ui.label(
                        RichText::new("rolling 5m")
                            .size(11.0)
                            .color(Color32::from_gray(145)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(6.0);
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
                        ui.label("Interval");
                    });
                });
                ui.add_space(4.0);
            });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(4.0);
                if let Some(error) = &self.last_error {
                    egui::Frame::new()
                        .fill(Color32::from_rgb(68, 31, 35))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(5.0)
                        .show(ui, |ui| {
                            ui.colored_label(Color32::from_rgb(255, 174, 174), error);
                        });
                    ui.add_space(4.0);
                }

                if let Some(latest) = self.latest().cloned() {
                    metrics_strip(ui, &latest);
                    ui.add_space(5.0);
                    let buckets = self.buckets();
                    let total_height = CHART_PANEL_HEIGHT * 2.0 + 5.0;
                    ui.horizontal(|ui| {
                        let memory_width = 66.0;
                        let swap_width = 58.0;
                        let charts_width = (ui.available_width()
                            - memory_width
                            - swap_width
                            - ui.spacing().item_spacing.x * 2.0)
                            .max(400.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(charts_width, total_height),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.columns(2, |columns| {
                                    load_chart(&mut columns[0], self);
                                    network_chart(&mut columns[1], self);
                                });
                                ui.add_space(5.0);
                                ui.columns(2, |columns| {
                                    disk_chart(&mut columns[0], &buckets);
                                    activity_chart(&mut columns[1], &buckets);
                                });
                            },
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(memory_width, total_height),
                            Layout::top_down(Align::Min),
                            |ui| {
                                memory_panel(ui, &latest, total_height);
                            },
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(swap_width, total_height),
                            Layout::top_down(Align::Min),
                            |ui| {
                                swap_panel(ui, &latest, total_height);
                            },
                        );
                    });
                }
                ui.add_space(4.0);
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
    visuals.widgets.inactive.corner_radius = CornerRadius::same(4);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(4);
    context.set_visuals(visuals);

    let mut style = (*context.global_style()).clone();
    style.spacing.item_spacing = Vec2::new(4.0, 4.0);
    style
        .text_styles
        .insert(egui::TextStyle::Heading, FontId::proportional(18.0));
    context.set_global_style(style);
}

fn metrics_strip(ui: &mut egui::Ui, metrics: &DisplayMetrics) {
    egui::Frame::new()
        .fill(Color32::from_rgb(23, 28, 37))
        .stroke(Stroke::new(1.0, Color32::from_rgb(38, 45, 58)))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(5.0)
        .show(ui, |ui| {
            egui::ScrollArea::horizontal()
                .id_salt("metrics_strip")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        strip_metric(ui, "LOAD", &format!("{:.2}", metrics.load_average[0]), BLUE);
                        strip_metric(
                            ui,
                            "RUN/BLK",
                            &format!("{}/{}", metrics.runnable_processes, metrics.blocked_threads),
                            GREEN,
                        );
                        strip_metric(ui, "MEM", &format_bytes(metrics.used_bytes), PURPLE);
                        strip_metric(
                            ui,
                            "DISK R/W",
                            &format!(
                                "{}/{}",
                                format_bytes(metrics.disk_read_bytes_per_second),
                                format_bytes(metrics.disk_write_bytes_per_second)
                            ),
                            ORANGE,
                        );
                        strip_metric(
                            ui,
                            "NET D/U",
                            &format!(
                                "{}/{}",
                                format_bytes(metrics.network_receive_bytes_per_second),
                                format_bytes(metrics.network_send_bytes_per_second)
                            ),
                            CYAN,
                        );
                        strip_metric(
                            ui,
                            "PG I/O",
                            &format!(
                                "{}/{}",
                                format_bytes(metrics.pagein_bytes_per_second),
                                format_bytes(metrics.pageout_bytes_per_second)
                            ),
                            BLUE,
                        );
                        strip_metric(ui, "SWAP", &format_bytes(metrics.swap_used_bytes), PURPLE);
                        strip_metric(
                            ui,
                            "LAT R/W",
                            &format!(
                                "{}/{}",
                                macstat::format::format_latency(metrics.disk_read_latency_ms),
                                macstat::format::format_latency(metrics.disk_write_latency_ms)
                            ),
                            ORANGE,
                        );
                    });
                });
        });
}

fn strip_metric(ui: &mut egui::Ui, label: &str, value: &str, color: Color32) {
    ui.label(
        RichText::new(label)
            .size(9.0)
            .color(Color32::from_gray(135)),
    );
    ui.label(RichText::new(value).size(12.0).strong().color(color));
    ui.separator();
}

fn memory_panel(ui: &mut egui::Ui, metrics: &DisplayMetrics, height: f32) {
    egui::Frame::new()
        .fill(Color32::from_rgb(23, 28, 37))
        .stroke(Stroke::new(1.0, Color32::from_rgb(38, 45, 58)))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(height - 12.0);
            ui.label(RichText::new("Memory").size(14.0).strong());
            ui.label(
                RichText::new("current")
                    .size(9.0)
                    .color(Color32::from_gray(135)),
            );

            let free = metrics.free_bytes as f64;
            let used = metrics.used_bytes as f64;
            let total = (free + used).max(1.0);
            let wired = (metrics.wired_bytes as f64).min(used);
            let compressed = (metrics.compressed_bytes as f64).min((used - wired).max(0.0));
            let other = (used - wired - compressed).max(0.0);
            let segments = [
                ("Used", other, BLUE),
                ("Wired", wired, PURPLE),
                ("Comp", compressed, ORANGE),
                ("Free", free, GREEN),
            ];

            ui.add_space(3.0);
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                let bar_height = (height - 78.0).max(220.0);
                segmented_bar(ui, "memory", 34.0, bar_height, total, &segments);
            });
        });
}

fn swap_panel(ui: &mut egui::Ui, metrics: &DisplayMetrics, height: f32) {
    egui::Frame::new()
        .fill(Color32::from_rgb(23, 28, 37))
        .stroke(Stroke::new(1.0, Color32::from_rgb(38, 45, 58)))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(height - 12.0);
            ui.label(RichText::new("Swap").size(14.0).strong());
            ui.label(
                RichText::new("current")
                    .size(9.0)
                    .color(Color32::from_gray(135)),
            );

            let used = metrics.swap_used_bytes as f64;
            let reported_total = (metrics.swap_total_bytes as f64).max(used);
            let total = reported_total.max(1.0);
            let free = (reported_total - used).max(0.0);
            let segments = [("Used", used, CYAN), ("Free", free, GRAY)];

            ui.add_space(3.0);
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                let bar_height = (height - 78.0).max(220.0);
                segmented_bar(ui, "swap", 30.0, bar_height, total, &segments);
            });
        });
}

fn segmented_bar(
    ui: &mut egui::Ui,
    id_salt: &'static str,
    width: f32,
    height: f32,
    total: f64,
    segments: &[(&str, f64, Color32)],
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(2), Color32::from_rgb(34, 41, 53));

    let mut bottom = rect.bottom();
    for (name, bytes, color) in segments {
        let segment_height = rect.height() * (*bytes / total) as f32;
        if segment_height <= 0.0 {
            continue;
        }
        let segment = egui::Rect::from_min_max(
            egui::pos2(rect.left(), (bottom - segment_height).max(rect.top())),
            egui::pos2(rect.right(), bottom),
        );
        ui.painter()
            .rect_filled(segment, CornerRadius::same(2), *color);
        ui.interact(
            segment,
            ui.make_persistent_id((id_salt, *name)),
            Sense::hover(),
        )
        .on_hover_ui(|ui| {
            ui.label(RichText::new(*name).strong().color(*color));
            ui.label(format_bytes(*bytes as u64));
            ui.label(format!("{:.1}%", *bytes / total * 100.0));
        });
        bottom -= segment_height;
    }
}

fn load_chart(ui: &mut egui::Ui, app: &MonitorApp) {
    chart_frame(ui, "Load average", "1m, 5m and 15m", |ui| {
        Plot::new("load_history")
            .height(CHART_HEIGHT)
            .include_x(-HISTORY_SECONDS)
            .include_x(0.0)
            .include_y(0.0)
            .allow_drag(false)
            .allow_zoom(false)
            .legend(Legend::default().position(Corner::LeftTop))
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
            .height(CHART_HEIGHT)
            .include_x(-HISTORY_SECONDS)
            .include_x(0.0)
            .include_y(0.0)
            .allow_drag(false)
            .allow_zoom(false)
            .legend(Legend::default().position(Corner::LeftTop))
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
                .height(CHART_HEIGHT)
                .include_x(-HISTORY_SECONDS)
                .include_x(0.0)
                .include_y(0.0)
                .allow_drag(false)
                .allow_zoom(false)
                .legend(Legend::default().position(Corner::LeftTop))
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
                .height(CHART_HEIGHT)
                .include_x(-HISTORY_SECONDS)
                .include_x(0.0)
                .include_y(0.0)
                .allow_drag(false)
                .allow_zoom(false)
                .legend(Legend::default().position(Corner::LeftTop))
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
        .corner_radius(CornerRadius::same(4))
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(CHART_PANEL_HEIGHT - 12.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(14.0).strong());
                ui.label(
                    RichText::new(subtitle)
                        .size(9.0)
                        .color(Color32::from_gray(135)),
                );
            });
            contents(ui);
        });
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("macstat")
            .with_inner_size([913.0, 500.0])
            .with_min_inner_size([600.0, 480.0]),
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
        assert_eq!(SAMPLE_INTERVAL_OPTIONS, [1, 3, 5, 30, 60]);
        assert!(SAMPLE_INTERVAL_OPTIONS.contains(&DEFAULT_SAMPLE_INTERVAL_SECONDS));
        assert_eq!(DEFAULT_SAMPLE_INTERVAL_SECONDS, 3);
        assert_eq!(CHART_HEIGHT, 154.0);
    }
}
