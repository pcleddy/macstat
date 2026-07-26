# macstat — Implementation Specification

## 1. Mission

Build a small, production-quality macOS command-line program in Rust that provides the useful equivalent of:

```bash
dstat -vm
```

The finished program must continuously display macOS memory and virtual-memory activity in a compact, readable, column-oriented terminal stream.

The implementation must be ready to build and run locally on a modern macOS system after Codex completes this task. Do not stop at scaffolding, pseudocode, TODO comments, or a partial prototype.

## 2. Agent instructions

Implement the entire project described by this specification.

You are authorized to:

- Create and modify all files inside the current project directory.
- Initialize a Cargo project if one does not exist.
- Add appropriate Rust dependencies.
- Run formatting, compilation, tests, Clippy, and the resulting executable.
- Refactor the design when needed to satisfy the requirements.
- Resolve compiler errors and test failures without asking the user questions.
- Make conservative implementation decisions where this specification leaves minor details open.

Before finishing:

1. Run all required validation commands.
2. Fix all warnings and failures that are reasonably fixable.
3. Run the program for several samples and inspect its output.
4. Ensure the program exits cleanly on Ctrl-C.
5. Write a concise `README.md` with installation and usage instructions.
6. Report exactly what was implemented, what commands were run, and any genuine limitations.

Do not modify files outside the current project directory. Do not require root privileges. Do not use private or undocumented Apple frameworks.

## 3. Product name

The binary and Cargo package name shall be:

```text
macstat
```

## 4. Supported platform

Initial support is deliberately narrow:

- macOS only.
- Apple Silicon and Intel Macs.
- Current stable Rust toolchain.
- Terminal use; no GUI.
- No administrator privileges.
- No Linux or Windows compatibility layer is required.

Compilation on non-macOS platforms may fail with a clear compile-time message.

## 5. User experience

Running:

```bash
macstat
```

shall print one sample per second until interrupted.

Example shape:

```text
------ memory ------  -------- virtual memory --------
 used   free   wired  compr | pg-in  pg-out  swap-used
 9.3G   2.1G    2.4G   1.1G |   24K      0B      768M
 9.3G   2.1G    2.4G   1.1G |    0B      0B      768M
```

The exact spacing may differ, but output must:

- Fit comfortably in a typical terminal.
- Use aligned, fixed-width columns.
- Include a two-line header.
- Use human-readable binary units.
- Update by printing new lines, not by creating a full-screen TUI.
- Flush output after every sample.
- Repeat the header periodically during long runs.
- Remain readable when values grow.
- Avoid ANSI color by default.

## 6. Metrics

Each sample must display these values.

### 6.1 Memory gauges

Display:

- `used`
- `free`
- `wired`
- `compressed`

Use Mach host VM statistics as the primary source.

The program must document the exact formula used for `used`.

Preferred formula:

```text
used = total physical memory - free memory
```

This deliberately reports physical RAM that is not currently free. It avoids pretending that macOS VM categories map exactly to Linux's memory accounting.

Definitions:

- `free`: `free_count * page_size`
- `wired`: `wire_count * page_size`
- `compressed`: `compressor_page_count * page_size`
- `used`: `physical_memory - free`

Use saturating arithmetic where a subtraction could otherwise underflow.

### 6.2 Virtual-memory rates

Display rates per sampling interval for:

- `pg-in`: page-ins per second, converted to bytes per second.
- `pg-out`: page-outs per second, converted to bytes per second.

Use cumulative Mach VM counters and calculate deltas between consecutive samples:

```text
delta = current_counter - previous_counter
rate_per_second = delta * page_size / elapsed_seconds
```

Requirements:

- Use monotonic elapsed time.
- Do not assume an interval is exactly the requested duration.
- Handle counter reset or wrap defensively.
- The first displayed sample may show zero rates because no prior sample exists.
- Use the correct cumulative counters available in `vm_statistics64`.

### 6.3 Swap gauge

Display:

- `swap-used`

Read swap information using:

```text
sysctlbyname("vm.swapusage")
```

Use the system's `xsw_usage` structure and report its used-byte field.

If swap statistics cannot be read, return a useful error rather than silently fabricating a value.

## 7. Command-line interface

Implement the following interface without introducing a large CLI framework unless it materially improves the result.

```text
macstat [OPTIONS]
```

Options:

```text
-i, --interval <SECONDS>   Sampling interval; default: 1.0
-n, --count <COUNT>        Number of samples, then exit
    --no-header-repeat     Print the header only once
    --header-every <COUNT> Repeat header every COUNT samples; default: 20
    --bytes                Print raw byte values instead of human units
-h, --help                 Show help
-V, --version              Show version
```

Behavior:

- `--interval` accepts positive decimal seconds such as `0.5`, `1`, and `2.5`.
- Reject zero, negative, non-finite, and invalid intervals.
- `--count` must be a positive integer.
- `--header-every` must be a positive integer.
- Unknown arguments must cause a nonzero exit and a useful message.
- When `--count 3` is supplied, print exactly three data rows.
- Ctrl-C must terminate cleanly without a Rust panic or backtrace.

Using `clap` is acceptable and preferred if it keeps parsing and help output robust.

## 8. Units and formatting

Default human-readable formatting shall use binary scaling:

```text
1 KiB = 1024 bytes
1 MiB = 1024 KiB
1 GiB = 1024 MiB
1 TiB = 1024 GiB
```

Compact suffixes are acceptable:

```text
B, K, M, G, T
```

Formatting expectations:

- Values under 1024 bytes display as bytes.
- Larger values use the largest sensible unit.
- Preserve useful precision while fitting a compact fixed-width column.
- Prefer examples such as `999B`, `1.5K`, `112M`, and `9.3G`.
- A formatter must never panic for very large values.
- Raw `--bytes` mode prints integer byte values in aligned columns.
- Rates represent bytes per second, though `/s` does not need to be repeated in every cell if the header or README makes it clear.

Put formatting logic in testable pure functions.

## 9. Architecture

Keep the project small, but do not force everything into one file if separation improves correctness.

Preferred layout:

```text
macstat/
├── Cargo.toml
├── README.md
├── SPEC.md
└── src/
    ├── main.rs
    ├── cli.rs
    ├── format.rs
    └── macos.rs
```

Responsibilities:

### `main.rs`

- Parse CLI arguments.
- Run the sampling loop.
- Coordinate header and row output.
- Handle termination and top-level errors.

### `cli.rs`

- Define and validate command-line options.

### `format.rs`

- Human-readable byte formatting.
- Raw byte formatting.
- Header construction.
- Fixed-width row formatting where appropriate.

### `macos.rs`

- Safe wrappers around macOS APIs.
- Read page size.
- Read physical-memory size.
- Read `vm_statistics64`.
- Read `vm.swapusage`.
- Convert raw data into application-owned Rust structs.
- Contain all necessary `unsafe` code.

A simpler layout is acceptable when the final implementation remains clean and testable. Avoid needless abstractions, plugin systems, asynchronous runtimes, and full-screen TUI libraries.

## 10. macOS implementation requirements

Use supported macOS system interfaces through Rust FFI and/or maintained crates.

Expected APIs include:

- `mach_host_self`
- `host_page_size` or an equivalent supported page-size API
- `host_statistics64`
- `HOST_VM_INFO64`
- `sysctlbyname`
- `sysctl` or another supported mechanism for physical RAM if necessary

Implementation rules:

- Keep `unsafe` blocks as small as practical.
- Explain safety invariants with concise comments.
- Initialize FFI structures correctly.
- Pass correct structure counts to Mach calls.
- Check every kernel and C return code.
- Convert failures into descriptive Rust errors.
- Avoid shelling out to `vm_stat`, `sysctl`, `memory_pressure`, or other subprocesses for normal metric collection.
- Do not parse human-readable command output.
- Do not use `powermetrics`.
- Do not require `sudo`.
- Do not read undocumented kernel memory.
- Do not use private Apple frameworks.

A small crate that exposes Mach types/constants is acceptable. Prefer minimal dependencies and inspect their current APIs before committing to them.

## 11. Sampling model

Define an application-owned snapshot similar to:

```rust
struct MemorySnapshot {
    captured_at: std::time::Instant,
    page_size: u64,
    physical_bytes: u64,
    free_pages: u64,
    wired_pages: u64,
    compressed_pages: u64,
    pageins: u64,
    pageouts: u64,
    swap_used_bytes: u64,
}
```

Derived display data should be calculated outside the raw FFI call where practical.

The loop shall:

1. Capture a snapshot.
2. Derive gauges and rates.
3. Print a row.
4. Stop if the requested sample count has been reached.
5. Sleep until the next target sample time.

Use `Instant` for timing.

Avoid accumulating obvious drift. Prefer scheduling against a rolling target deadline rather than simply doing work followed by a full interval sleep.

If collection overruns the interval, continue safely without a panic and establish a sensible next deadline.

## 12. Error handling

Use idiomatic Rust error handling.

Requirements:

- No `unwrap()` or `expect()` in production execution paths unless the condition is demonstrably impossible and documented.
- Errors shown to users must be concise and actionable.
- Exit nonzero after an unrecoverable collection or argument error.
- Broken pipe, such as `macstat | head`, must exit quietly or with minimal noise rather than panic.
- Ctrl-C must not produce a scary error.
- Tests may use `unwrap()` where appropriate.

Using `thiserror` and/or `anyhow` is acceptable, but dependency count should remain reasonable.

## 13. Signal handling

Handle SIGINT/Ctrl-C cleanly.

A lightweight crate such as `ctrlc` is acceptable.

The process should:

- Stop the sampling loop.
- Exit successfully or with the conventional interrupt status.
- Avoid printing a panic.
- Avoid leaving a partial corrupted row.

## 14. Tests

Add useful automated tests.

At minimum, test:

### Unit formatting

- Zero bytes.
- Boundary values around 1024.
- MiB/GiB transitions.
- Very large values.
- Raw-byte mode.
- Column width behavior.

### Delta/rate calculation

- Normal positive counter delta.
- Fractional elapsed time.
- Zero or near-zero elapsed-time protection.
- Counter decrease/reset behavior.
- Multiplication overflow protection.

### CLI validation

- Default values.
- Valid fractional interval.
- Invalid zero interval.
- Invalid negative interval.
- Invalid count.
- Header options.

### Integration or smoke tests

Where practical:

- `macstat --help` exits successfully.
- `macstat --version` exits successfully.
- `macstat --count 1 --interval 0.01` exits successfully on macOS and prints one data row.
- Output contains expected headings.

Tests that require macOS must be guarded appropriately.

## 15. Documentation

Create `README.md` containing:

- What the program does.
- Its relationship to the useful subset of `dstat -vm`.
- Supported macOS versions or a candid statement that it targets modern macOS.
- Prerequisites:
  - Apple Command Line Tools
  - stable Rust installed through rustup
- Build instructions:

```bash
cargo build --release
```

- Run instructions:

```bash
cargo run --release
./target/release/macstat
./target/release/macstat --interval 0.5 --count 10
```

- Installation example:

```bash
install -m 755 target/release/macstat /usr/local/bin/macstat
```

Mention that Apple Silicon users may instead choose a directory already on their `PATH`, and do not assume `/usr/local/bin` exists.

- Explanation of each displayed field.
- Exact `used` formula.
- Explanation that page-in/page-out values are byte rates based on counter deltas.
- Explanation that macOS memory categories do not exactly match Linux.
- CLI option reference.
- Known limitations.
- Uninstall instructions.
- Development validation commands.

Do not claim Homebrew availability unless a formula is actually included.

## 16. Code quality

The completed code must:

- Build on stable Rust.
- Be formatted with `cargo fmt`.
- Pass `cargo test`.
- Pass `cargo clippy --all-targets --all-features -- -D warnings`.
- Contain no unfinished TODOs related to required functionality.
- Avoid dead code and unused dependencies.
- Use clear names and small functions.
- Include comments where macOS FFI details are non-obvious.
- Prefer correctness and clarity over cleverness.
- Avoid excessive abstraction for this small application.

## 17. Required validation

Before reporting completion, run:

```bash
cargo fmt --check
cargo check
cargo test
cargo clippy --all-targets --all-features -- -D warnings
cargo build --release
```

On macOS, also run:

```bash
./target/release/macstat --help
./target/release/macstat --version
./target/release/macstat --count 3 --interval 0.2
./target/release/macstat --count 1 --bytes
```

Inspect the sample output for:

- Correct headers.
- Exactly the requested number of rows.
- Sensible, nonnegative memory values.
- Aligned columns.
- Plausible swap usage.
- No panic or warning text.

Also test a pipe where available:

```bash
./target/release/macstat | head -n 5
```

The process must handle the closed pipe gracefully.

## 18. Acceptance criteria

The task is complete only when all of the following are true:

- A complete Cargo project exists in the current directory.
- `cargo build --release` succeeds on macOS.
- The release binary is named `macstat`.
- Running it without arguments prints one row per second.
- It displays used, free, wired, compressed, page-in rate, page-out rate, and swap used.
- Memory gauges come from supported macOS APIs.
- Page rates are derived from cumulative counters and actual monotonic elapsed time.
- Swap usage comes from `vm.swapusage`.
- No metric collection depends on parsing another command's text output.
- No root access is required.
- `--interval`, `--count`, header controls, `--bytes`, help, and version work.
- Ctrl-C and broken pipes are handled cleanly.
- Unit tests cover formatting, rate calculation, and argument validation.
- Formatting, tests, Clippy, and release build pass.
- `README.md` accurately explains installation, usage, metrics, and limitations.
- There are no required implementation TODOs left behind.

## 19. Explicit non-goals

Do not implement these in this version:

- CPU statistics.
- Disk statistics.
- Network statistics.
- Per-process statistics.
- GPU, ANE, energy, temperature, or fan metrics.
- A full-screen TUI.
- Charts.
- CSV or JSON export.
- Plugins.
- Remote monitoring.
- Linux compatibility.
- Homebrew packaging.
- Launch agents or background services.
- Privileged helpers.
- Configuration files.
- Dynamic column selection.

## 20. Final report format

When the implementation is complete, report:

1. A concise summary of the result.
2. The final file tree.
3. Key technical choices for Mach VM and swap collection.
4. Every validation command run and whether it passed.
5. One short sample of actual output.
6. Any remaining limitations that are real and material.
7. The exact command the user should run next:

```bash
cargo run --release
```

Do not merely describe how the project could be built. Build it.
