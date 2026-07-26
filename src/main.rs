mod cli;

use clap::Parser;
use cli::Cli;
use macstat::metrics::DisplayMetrics;
use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("macstat: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> io::Result<()> {
    let running = Arc::new(AtomicBool::new(true));
    let signal_flag = Arc::clone(&running);
    ctrlc::set_handler(move || signal_flag.store(false, Ordering::SeqCst))
        .map_err(|error| io::Error::other(format!("cannot install signal handler: {error}")))?;

    let interval = Duration::from_secs_f64(cli.interval);
    let mut next_sample = Instant::now();
    let mut previous = None;
    let mut sample_number = 0_usize;
    let stdout = io::stdout();
    let mut output = stdout.lock();

    while running.load(Ordering::SeqCst) {
        let repeat_header = sample_number == 0
            || (!cli.no_header_repeat && sample_number.is_multiple_of(cli.header_every.get()));
        if repeat_header {
            writeln!(output, "{}", macstat::format::header(cli.bytes))?;
        }

        let snapshot = macstat::macos::capture().map_err(io::Error::other)?;
        let metrics = DisplayMetrics::from_snapshots(&snapshot, previous.as_ref());
        writeln!(output, "{}", macstat::format::row(&metrics, cli.bytes))?;
        output.flush()?;

        sample_number += 1;
        if cli.count.is_some_and(|count| sample_number >= count.get()) {
            break;
        }
        previous = Some(snapshot);

        next_sample += interval;
        sleep_until_interruptible(next_sample, &running);
        if Instant::now() > next_sample + interval {
            next_sample = Instant::now();
        }
    }
    Ok(())
}

fn sleep_until_interruptible(deadline: Instant, running: &AtomicBool) {
    while running.load(Ordering::SeqCst) {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        thread::sleep((deadline - now).min(Duration::from_millis(50)));
    }
}
