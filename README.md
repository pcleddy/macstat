# macstat

`macstat` is a small macOS command-line monitor for system load, runnable
processes, memory, virtual memory, disk I/O, and network traffic. It covers the
useful system-wide subset of `dstat -vm` and related default dstat columns. It
prints aligned samples as ordinary
terminal lines and runs without administrator privileges.

It also includes an optional live desktop dashboard with a rolling five-minute
history. The dashboard uses line charts for load and network trends, five-second
bar buckets for disk and thread activity, and a current stacked memory view.
An ncurses-style terminal dashboard provides the same rolling view for SSH and
terminal-focused workflows.

It targets modern macOS on Apple Silicon and Intel Macs.

## Prerequisites and build

Install the Apple Command Line Tools and stable Rust (normally through
[`rustup`](https://rustup.rs/)), then build:

```bash
xcode-select --install
cargo build --release
```

Full Xcode is not required. Run the program with any of:

```bash
cargo run --release
./target/release/macstat
./target/release/macstat --interval 0.5 --count 10
```

Launch the graphical dashboard with:

```bash
cargo run --release --bin macstat-gui
```

Launch the interactive terminal dashboard with:

```bash
cargo run --release --bin macstat-tui
```

TUI controls: press **1**, **3**, or **5** to change the sampling interval;
press **p** or **Space** to pause; press **q**, **Esc**, or **Ctrl-C** to exit.
The alternate screen is restored automatically on exit.

To create a double-clickable macOS application bundle:

```bash
./scripts/build-app.sh
open target/release/macstat.app
```

The generated app is local and unsigned; signing and notarization can be added
later for distribution to other Macs.

The GUI samples every three seconds by default and keeps the most recent five
minutes in memory. Use the live **1s**, **3s**, **5s**, **30s**, or **60s**
controls to change the interval without restarting, or use **Pause** to freeze
the displayed history. No administrator privileges are required.

To install it system-wide, if that directory exists and is on your `PATH`:

```bash
install -m 755 target/release/macstat /usr/local/bin/macstat
```

Apple Silicon users can instead install it in any user-owned directory already
on their `PATH`.

## Metrics

- `1m`, `5m`, `15m`: native macOS load averages—the run queue averaged over
  the preceding 1, 5, and 15 minutes.
- `run`: an instantaneous best-effort count of non-idle threads in Mach's
  running/runnable state.
- `blk`: threads in Mach's uninterruptible-wait state. This is the closest
  public analogue to dstat's blocked count, but it is not necessarily disk I/O.
  Processes and threads that exit during enumeration are safely skipped.
- `used`: total physical memory minus free memory, using saturating subtraction.
- `free`: Mach `free_count` multiplied by the host page size.
- `wired`: Mach `wire_count` multiplied by the host page size.
- `compr`: Mach `compressor_page_count` multiplied by the host page size.
- `pg-in`, `pg-out`: bytes per second, calculated from deltas of the cumulative
  Mach page-in/page-out counters and the actual monotonic elapsed time.
- `swap-used`: the used-byte field returned by `vm.swapusage`.
- Disk `read`, `writ`: aggregate bytes per second across public
  `IOBlockStorageDriver` services.
- Disk `r-ms`, `w-ms`: average total I/O completion time per operation during
  the sample interval, derived from IOKit's cumulative time and operation
  counters. This is device service latency, not CPU `%iowait`.
- Network `recv`, `send`: aggregate bytes per second across non-loopback
  interfaces using macOS 64-bit routing-interface counters.

The default compact units are binary (1K = 1024 bytes). macOS memory categories
do not map exactly to Linux categories; in particular, `used` deliberately means
all physical RAM that is not currently free.

## Options

```text
-i, --interval <SECONDS>   Sampling interval (default: 1.0)
-n, --count <COUNT>        Number of samples, then exit
    --no-header-repeat     Print the header only once
    --header-every <COUNT> Repeat header every COUNT samples (default: 20)
    --bytes                Print raw byte values
-h, --help                 Show help
-V, --version              Show version
```

The first sample has zero page rates because it has no previous counter sample.
Collection stops with an error if a required supported system API is unavailable.
There is no CPU, per-process, historical, or non-macOS support.
macOS does not expose Linux-style CPU `%iowait` accounting or a directly
equivalent blocked-I/O process count, so `macstat` does not fabricate them.
Disk values aggregate attached block-storage drivers. Network totals can count
traffic at more than one layer when VPN or tunnel interfaces are active.

## Development

```bash
cargo fmt --check
cargo check
cargo test
cargo clippy --all-targets --all-features -- -D warnings
cargo build --release
```

The release build creates `target/release/macstat`, `target/release/macstat-gui`,
and `target/release/macstat-tui`.

Uninstall by deleting the copied binary, for example:

```bash
rm /usr/local/bin/macstat
```

## License

Licensed under the permissive [MIT License](LICENSE), including commercial use,
modification, and redistribution subject to its notice requirement.
