use clap::Parser;
use std::num::NonZeroUsize;

#[derive(Debug, Parser)]
#[command(
    name = "macstat",
    version,
    about = "Display macOS memory and virtual-memory activity"
)]
pub struct Cli {
    /// Sampling interval in seconds
    #[arg(
        short = 'i',
        long,
        default_value = "1.0",
        value_name = "SECONDS",
        value_parser = parse_interval
    )]
    pub interval: f64,

    /// Number of samples to print, then exit
    #[arg(short = 'n', long, value_name = "COUNT")]
    pub count: Option<NonZeroUsize>,

    /// Print the header only once
    #[arg(long)]
    pub no_header_repeat: bool,

    /// Repeat the header every COUNT samples
    #[arg(long, default_value = "20", value_name = "COUNT")]
    pub header_every: NonZeroUsize,

    /// Print raw byte values instead of human-readable units
    #[arg(long)]
    pub bytes: bool,
}

fn parse_interval(value: &str) -> Result<f64, String> {
    let seconds: f64 = value
        .parse()
        .map_err(|_| "interval must be a positive, finite number".to_owned())?;
    if seconds.is_finite() && seconds > 0.0 {
        Ok(seconds)
    } else {
        Err("interval must be greater than zero and finite".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        let cli = Cli::try_parse_from(["macstat"]).unwrap();
        assert_eq!(cli.interval, 1.0);
        assert_eq!(cli.count, None);
        assert_eq!(cli.header_every.get(), 20);
        assert!(!cli.no_header_repeat);
        assert!(!cli.bytes);
    }

    #[test]
    fn accepts_fractional_interval_and_header_options() {
        let cli = Cli::try_parse_from([
            "macstat",
            "--interval",
            "0.5",
            "--count",
            "3",
            "--header-every",
            "7",
            "--no-header-repeat",
        ])
        .unwrap();
        assert_eq!(cli.interval, 0.5);
        assert_eq!(cli.count.unwrap().get(), 3);
        assert_eq!(cli.header_every.get(), 7);
        assert!(cli.no_header_repeat);
    }

    #[test]
    fn rejects_invalid_intervals() {
        for value in ["0", "-1", "NaN", "inf", "nope"] {
            assert!(Cli::try_parse_from(["macstat", "--interval", value]).is_err());
        }
    }

    #[test]
    fn rejects_zero_counts() {
        assert!(Cli::try_parse_from(["macstat", "--count", "0"]).is_err());
        assert!(Cli::try_parse_from(["macstat", "--header-every", "0"]).is_err());
    }
}
