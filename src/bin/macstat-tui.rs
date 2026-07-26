use macstat::format::{format_bytes, format_latency};
use macstat::macos::{self, MemorySnapshot};
use macstat::metrics::DisplayMetrics;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols;
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Axis, Block, Borders, Chart, Dataset, GraphType, Paragraph, Sparkline, Wrap,
};
use ratatui::{DefaultTerminal, Frame};
use std::collections::VecDeque;
use std::io;
use std::time::{Duration, Instant};

const HISTORY_SECONDS: f64 = 5.0 * 60.0;
const DEFAULT_INTERVAL_SECONDS: u64 = 3;
const MIB: f64 = 1024.0 * 1024.0;

#[derive(Clone)]
struct TimedMetrics {
    elapsed_seconds: f64,
    metrics: DisplayMetrics,
}

struct TuiApp {
    started: Instant,
    previous: Option<MemorySnapshot>,
    samples: VecDeque<TimedMetrics>,
    interval_seconds: u64,
    next_sample: Instant,
    paused: bool,
    should_quit: bool,
    last_error: Option<String>,
}

impl TuiApp {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            previous: None,
            samples: VecDeque::with_capacity(HISTORY_SECONDS as usize + 2),
            interval_seconds: DEFAULT_INTERVAL_SECONDS,
            next_sample: Instant::now(),
            paused: false,
            should_quit: false,
            last_error: None,
        }
    }

    fn capture_if_due(&mut self) {
        let now = Instant::now();
        if self.paused || now < self.next_sample {
            return;
        }
        match macos::capture() {
            Ok(snapshot) => {
                let metrics = DisplayMetrics::from_snapshots(&snapshot, self.previous.as_ref());
                self.previous = Some(snapshot);
                self.push_sample(self.started.elapsed().as_secs_f64(), metrics);
                self.last_error = None;
            }
            Err(error) => self.last_error = Some(error.to_string()),
        }
        self.next_sample = Instant::now() + Duration::from_secs(self.interval_seconds);
    }

    fn push_sample(&mut self, elapsed_seconds: f64, metrics: DisplayMetrics) {
        self.samples.push_back(TimedMetrics {
            elapsed_seconds,
            metrics,
        });
        let cutoff = elapsed_seconds - HISTORY_SECONDS;
        while self
            .samples
            .front()
            .is_some_and(|sample| sample.elapsed_seconds < cutoff)
        {
            self.samples.pop_front();
        }
    }

    fn latest(&self) -> Option<&DisplayMetrics> {
        self.samples.back().map(|sample| &sample.metrics)
    }

    fn handle_key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        if modifiers.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }
        match code {
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Char('p') | KeyCode::Char(' ') => {
                self.paused = !self.paused;
                if !self.paused {
                    self.next_sample = Instant::now();
                }
            }
            KeyCode::Char('1') => self.set_interval(1),
            KeyCode::Char('3') => self.set_interval(3),
            KeyCode::Char('5') => self.set_interval(5),
            _ => {}
        }
    }

    fn set_interval(&mut self, seconds: u64) {
        self.interval_seconds = seconds;
        if !self.paused {
            self.next_sample = Instant::now();
        }
    }

    fn poll_timeout(&self) -> Duration {
        if self.paused {
            Duration::from_secs(24 * 60 * 60)
        } else {
            self.next_sample.saturating_duration_since(Instant::now())
        }
    }

    fn chart_points(&self, value: impl Fn(&DisplayMetrics) -> f64) -> Vec<(f64, f64)> {
        let Some(now) = self.samples.back().map(|sample| sample.elapsed_seconds) else {
            return Vec::new();
        };
        self.samples
            .iter()
            .map(|sample| (sample.elapsed_seconds - now, value(&sample.metrics)))
            .collect()
    }

    fn bucket_averages(&self, value: impl Fn(&DisplayMetrics) -> u64) -> Vec<u64> {
        const BUCKET_COUNT: usize = 60;
        let mut sums = [0_u128; BUCKET_COUNT];
        let mut counts = [0_u64; BUCKET_COUNT];
        let Some(now) = self.samples.back().map(|sample| sample.elapsed_seconds) else {
            return vec![0; BUCKET_COUNT];
        };
        for sample in &self.samples {
            let age = sample.elapsed_seconds - now;
            let index = ((age + HISTORY_SECONDS) / 5.0).floor() as isize;
            let index = index.clamp(0, BUCKET_COUNT as isize - 1) as usize;
            sums[index] = sums[index].saturating_add(value(&sample.metrics) as u128);
            counts[index] += 1;
        }
        sums.into_iter()
            .zip(counts)
            .map(|(sum, count)| {
                if count == 0 {
                    0
                } else {
                    (sum / count as u128).min(u64::MAX as u128) as u64
                }
            })
            .collect()
    }

    fn render(&self, frame: &mut Frame) {
        let area = frame.area();
        if area.width < 80 || area.height < 20 {
            let message = Paragraph::new(vec![
                Line::from(Span::styled(
                    "macstat terminal dashboard",
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from("Enlarge the terminal to at least 80 x 20."),
                Line::from("Press q to quit."),
            ])
            .block(Block::bordered().title(" macstat "))
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true });
            frame.render_widget(message, area);
            return;
        }

        let sections = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Length(5),
                Constraint::Min(10),
                Constraint::Length(3),
            ])
            .split(area);
        self.render_header(frame, sections[0]);
        self.render_summaries(frame, sections[1]);
        self.render_history(frame, sections[2]);
        self.render_footer(frame, sections[3]);
    }

    fn render_header(&self, frame: &mut Frame, area: Rect) {
        let status = if self.last_error.is_some() {
            Span::styled(
                " ERROR ",
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            )
        } else if self.paused {
            Span::styled(" PAUSED ", Style::default().fg(Color::Yellow))
        } else {
            Span::styled(
                format!(" LIVE {}s ", self.interval_seconds),
                Style::default().fg(Color::Green),
            )
        };
        let interval = |seconds| {
            let style = if self.interval_seconds == seconds {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            Span::styled(format!(" {seconds}s "), style)
        };
        let descriptor = if area.width >= 100 {
            "five-minute system dashboard   sample "
        } else {
            "5m dashboard   "
        };
        let line = Line::from(vec![
            Span::styled(
                " macstat ",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(descriptor),
            interval(1),
            Span::raw(" "),
            interval(3),
            Span::raw(" "),
            interval(5),
            Span::raw("   "),
            status,
            Span::styled("  p pause  q quit ", Style::default().fg(Color::DarkGray)),
        ]);
        frame.render_widget(
            Paragraph::new(line)
                .block(Block::default().borders(Borders::ALL))
                .alignment(Alignment::Center),
            area,
        );
    }

    fn render_summaries(&self, frame: &mut Frame, area: Rect) {
        let columns = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Ratio(1, 4); 4])
            .split(area);
        let metrics = self.latest().cloned().unwrap_or_default();
        let cards = [
            (
                " Load / threads ",
                Color::Blue,
                vec![
                    Line::from(format!(
                        "1m{:.1}  5m{:.1}  15m{:.1}",
                        metrics.load_average[0], metrics.load_average[1], metrics.load_average[2]
                    )),
                    Line::from(format!(
                        "run {}   blocked {}",
                        metrics.runnable_processes, metrics.blocked_threads
                    )),
                ],
            ),
            (
                " Memory ",
                Color::Magenta,
                vec![
                    Line::from(format!(
                        "used {}  free {}",
                        format_bytes(metrics.used_bytes),
                        format_bytes(metrics.free_bytes)
                    )),
                    Line::from(format!(
                        "wire {}  comp {}",
                        format_bytes(metrics.wired_bytes),
                        format_bytes(metrics.compressed_bytes)
                    )),
                ],
            ),
            (
                " Disk ",
                Color::Yellow,
                vec![
                    Line::from(format!(
                        "R {}/s  W {}/s",
                        format_bytes(metrics.disk_read_bytes_per_second),
                        format_bytes(metrics.disk_write_bytes_per_second)
                    )),
                    Line::from(format!(
                        "lat {} / {}",
                        format_latency(metrics.disk_read_latency_ms),
                        format_latency(metrics.disk_write_latency_ms)
                    )),
                ],
            ),
            (
                " Network ",
                Color::Cyan,
                vec![
                    Line::from(format!(
                        "receive {}/s",
                        format_bytes(metrics.network_receive_bytes_per_second)
                    )),
                    Line::from(Span::styled(
                        format!(
                            "send    {}/s",
                            format_bytes(metrics.network_send_bytes_per_second)
                        ),
                        Style::default().fg(Color::Yellow),
                    )),
                ],
            ),
        ];
        for (column, (title, color, lines)) in columns.iter().zip(cards) {
            frame.render_widget(
                Paragraph::new(lines).block(
                    Block::bordered()
                        .title(title)
                        .border_style(Style::default().fg(color)),
                ),
                *column,
            );
        }
    }

    fn render_history(&self, frame: &mut Frame, area: Rect) {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Ratio(1, 2); 2])
            .split(area);
        let top = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Ratio(1, 2); 2])
            .split(rows[0]);
        let bottom = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Ratio(1, 2); 2])
            .split(rows[1]);
        self.render_load_chart(frame, top[0]);
        self.render_network_chart(frame, top[1]);
        self.render_disk_bars(frame, bottom[0]);
        self.render_thread_bars(frame, bottom[1]);
    }

    fn render_load_chart(&self, frame: &mut Frame, area: Rect) {
        let one = self.chart_points(|m| m.load_average[0]);
        let five = self.chart_points(|m| m.load_average[1]);
        let fifteen = self.chart_points(|m| m.load_average[2]);
        let max = max_y([&one, &five, &fifteen]);
        let datasets = vec![
            line_dataset("1m", Color::Blue, &one),
            line_dataset("5m", Color::Magenta, &five),
            line_dataset("15m", Color::DarkGray, &fifteen),
        ];
        frame.render_widget(history_chart(" Load average ", datasets, max), area);
    }

    fn render_network_chart(&self, frame: &mut Frame, area: Rect) {
        let receive = self.chart_points(|m| m.network_receive_bytes_per_second as f64 / MIB);
        let send = self.chart_points(|m| m.network_send_bytes_per_second as f64 / MIB);
        let max = max_y([&receive, &send]);
        let datasets = vec![
            line_dataset("receive", Color::Cyan, &receive),
            line_dataset("send", Color::Yellow, &send),
        ];
        frame.render_widget(history_chart(" Network MiB/s ", datasets, max), area);
    }

    fn render_disk_bars(&self, frame: &mut Frame, area: Rect) {
        let read = self.bucket_averages(|m| m.disk_read_bytes_per_second / 1024);
        let write = self.bucket_averages(|m| m.disk_write_bytes_per_second / 1024);
        let metrics = self.latest().cloned().unwrap_or_default();
        render_spark_pair(
            frame,
            area,
            " Disk throughput · 5s bars ",
            (
                format!(
                    "read {}/s",
                    format_bytes(metrics.disk_read_bytes_per_second)
                ),
                &read,
                Color::Cyan,
            ),
            (
                format!(
                    "write {}/s",
                    format_bytes(metrics.disk_write_bytes_per_second)
                ),
                &write,
                Color::Yellow,
            ),
        );
    }

    fn render_thread_bars(&self, frame: &mut Frame, area: Rect) {
        let runnable = self.bucket_averages(|m| m.runnable_processes);
        let blocked = self.bucket_averages(|m| m.blocked_threads);
        let metrics = self.latest().cloned().unwrap_or_default();
        render_spark_pair(
            frame,
            area,
            " Thread activity · 5s bars ",
            (
                format!("runnable {}", metrics.runnable_processes),
                &runnable,
                Color::Green,
            ),
            (
                format!("blocked {}", metrics.blocked_threads),
                &blocked,
                Color::Red,
            ),
        );
    }

    fn render_footer(&self, frame: &mut Frame, area: Rect) {
        let metrics = self.latest().cloned().unwrap_or_default();
        let mut spans = vec![
            Span::styled(
                " VM ",
                Style::default()
                    .fg(Color::Blue)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(
                "page-in {}/s  page-out {}/s  swap {}",
                format_bytes(metrics.pagein_bytes_per_second),
                format_bytes(metrics.pageout_bytes_per_second),
                format_bytes(metrics.swap_used_bytes)
            )),
        ];
        if let Some(error) = &self.last_error {
            spans.push(Span::styled(
                format!("   collector error: {error}"),
                Style::default().fg(Color::Red),
            ));
        } else {
            spans.push(Span::styled(
                "   history -5m to now",
                Style::default().fg(Color::DarkGray),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans))
                .block(Block::default().borders(Borders::ALL))
                .alignment(Alignment::Center),
            area,
        );
    }
}

fn line_dataset<'a>(name: &'a str, color: Color, data: &'a [(f64, f64)]) -> Dataset<'a> {
    Dataset::default()
        .name(name)
        .marker(symbols::Marker::Braille)
        .graph_type(GraphType::Line)
        .style(Style::default().fg(color))
        .data(data)
}

fn max_y<const N: usize>(series: [&Vec<(f64, f64)>; N]) -> f64 {
    let max = series
        .into_iter()
        .flat_map(|points| points.iter().map(|point| point.1))
        .fold(0.0_f64, f64::max);
    (max * 1.1).max(1.0)
}

fn history_chart<'a>(title: &'a str, datasets: Vec<Dataset<'a>>, max: f64) -> Chart<'a> {
    Chart::new(datasets)
        .block(Block::bordered().title(title))
        .x_axis(
            Axis::default()
                .bounds([-HISTORY_SECONDS, 0.0])
                .labels(["-5m", "-2.5m", "now"]),
        )
        .y_axis(
            Axis::default()
                .bounds([0.0, max])
                .labels(["0".to_owned(), format!("{max:.1}")]),
        )
}

fn render_spark_pair(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    first: (String, &[u64], Color),
    second: (String, &[u64], Color),
) {
    let outer = Block::bordered().title(title);
    let inner = outer.inner(area);
    frame.render_widget(outer, area);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Ratio(1, 2); 2])
        .split(inner);
    frame.render_widget(
        Sparkline::default()
            .block(Block::default().title(first.0))
            .data(first.1)
            .style(Style::default().fg(first.2)),
        rows[0],
    );
    frame.render_widget(
        Sparkline::default()
            .block(Block::default().title(second.0))
            .data(second.1)
            .style(Style::default().fg(second.2)),
        rows[1],
    );
}

fn run(terminal: &mut DefaultTerminal) -> io::Result<()> {
    let mut app = TuiApp::new();
    while !app.should_quit {
        app.capture_if_due();
        terminal.draw(|frame| app.render(frame))?;
        if event::poll(app.poll_timeout())? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    app.handle_key(key.code, key.modifiers);
                }
            }
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    ratatui::run(run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn interval_keys_select_supported_rates() {
        let mut app = TuiApp::new();
        assert_eq!(app.interval_seconds, 3);
        for (key, expected) in [('1', 1), ('5', 5), ('3', 3)] {
            app.handle_key(KeyCode::Char(key), KeyModifiers::NONE);
            assert_eq!(app.interval_seconds, expected);
        }
    }

    #[test]
    fn history_is_trimmed_to_five_minutes() {
        let mut app = TuiApp::new();
        app.push_sample(0.0, DisplayMetrics::default());
        app.push_sample(HISTORY_SECONDS + 1.0, DisplayMetrics::default());
        assert_eq!(app.samples.len(), 1);
        assert_eq!(
            app.samples.front().unwrap().elapsed_seconds,
            HISTORY_SECONDS + 1.0
        );
    }

    #[test]
    fn buckets_average_values() {
        let mut app = TuiApp::new();
        let first = DisplayMetrics {
            runnable_processes: 2,
            ..Default::default()
        };
        let second = DisplayMetrics {
            runnable_processes: 4,
            ..Default::default()
        };
        app.push_sample(10.0, first);
        app.push_sample(11.0, second);
        let buckets = app.bucket_averages(|metrics| metrics.runnable_processes);
        assert_eq!(buckets.last(), Some(&3));
    }

    #[test]
    fn dashboard_renders_at_standard_terminal_size() {
        let backend = TestBackend::new(120, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        let app = TuiApp::new();
        terminal.draw(|frame| app.render(frame)).unwrap();
        let rendered = terminal.backend().to_string();
        assert!(rendered.contains("macstat"));
        assert!(rendered.contains("Load average"));
        assert!(rendered.contains("Network"));
    }
}
