# Benchmarks for `lib_sockcan`

This document describes how to use and understand the micro-benchmarks around CAN frame construction in the `lib_sockcan` crate. The benchmarks are based on [Criterion.rs](https://bheisler.github.io/criterion.rs/book/index.html) and live in the `sockcan/benches/` directory.

The goal of these benchmarks is to:

- Measure the cost of constructing raw CAN and CAN FD frames (`CanFrameRaw`, `CanFdFrameRaw`).
- Measure the cost of the high-level helper `generate_frame`.
- Track performance regressions over time and across refactors.

---

## 1. Prerequisites

Before running the benchmarks, ensure that:

- You have a recent **Rust stable** toolchain installed (via `rustup`).
- You are in the **workspace root** of the project (`canbus-core-rs`).
- The `lib_sockcan` crate declares `criterion` under `dev-dependencies` in `sockcan/Cargo.toml`, for example:

```toml
[dev-dependencies]
criterion = { version = "0.7", features = ["html_reports"] }
```

No special OS privileges or CAN hardware are required: the benchmarks operate purely on in-memory frame construction, **without any socket I/O**.

---

## 2. Running the benchmarks

From the workspace root, you can run the benchmarks with:

```bash
# Run only lib_sockcan benchmarks
cargo bench -p lib_sockcan
```

or, if you want to enable all features:

```bash
cargo bench -p lib_sockcan --all-features
```

What happens:

- Cargo builds the crate in **bench profile** (optimized, with debug info).
- Criterion discovers the benchmark binaries in `sockcan/benches/`.
- All benchmark functions registered via `criterion_group!` and `criterion_main!` are executed.
- Results are printed on stdout and detailed reports are written under `target/criterion/`.

---

## 3. Benchmark layout

The main benchmark file is:

- `sockcan/benches/frame_generation.rs`

It imports the public API from the `sockcan` crate, typically through the prelude:

```rust
use sockcan::prelude::{CanAnyFrame, CanFrameRaw, CanFdFrameRaw, generate_frame};
```

Each benchmark function is registered in a Criterion benchmark group, e.g.:

```rust
criterion_group!(
    frame_generation,
    bench_can_frame_raw_new_len8,
    bench_can_frame_raw_new_len3,
    bench_generate_frame_classic_8_bytes,
    bench_generate_frame_fd_64_bytes,
    bench_generate_frame_promotes_to_fd_9_bytes,
    bench_generate_frame_fd_payload_too_big_error,
    bench_can_fd_frame_raw_new_len12,
);

criterion_main!(frame_generation);
```

This gives you a single benchmark binary that runs multiple micro-benchmarks for different scenarios.

---

## 4. What is benchmarked?

### 4.1 Raw classical CAN frame construction

Benchmarks around `CanFrameRaw` focus on the cost of constructing classical CAN frames (up to 8 bytes):

- `CanFrameRaw::new_len8`
  Constructs a full 8-byte classical CAN frame with:

  - A standard CAN identifier (11 bits) or an extended one (29 bits) passed already encoded in `canid`.
  - A `len` (DLC) parameter explicitly set to the payload size.
  - A fixed 8-byte payload buffer.

- `CanFrameRaw::new_len3`
  Similar to above, but with a shorter payload (`len = 3`), representing more realistic control frames with small DLC.

These benchmarks measure:

- Struct initialization cost.
- Any zeroing or field setup done inside the constructor.

There is **no I/O** and no dynamic allocation; the focus is purely on the CPU cycles needed to construct a frame.

### 4.2 Raw CAN FD frame construction

Benchmarks around `CanFdFrameRaw` focus on extended CAN FD frames (up to 64 bytes):

- `CanFdFrameRaw::new_len12`
  Constructs a CAN FD frame with:

  - A CAN identifier (`canid`) as expected by the kernel (flags may be already encoded).
  - A `len` field (0..=64) indicating the payload size.
  - Optional FD flags (e.g., BRS/ESI) and reserved fields.
  - A fixed 64-byte data buffer, with only the first `len` bytes considered payload.

Again, there is no I/O; we only measure the cost of initializing the underlying `cglue::canfd_frame` structure.

### 4.3 High-level helper: `generate_frame`

The `generate_frame` function is a high-level helper that decides between classical CAN and CAN FD:

- If `data.len() <= 8` → returns `Ok(CanAnyFrame::RawStd(_))`
- If `9 <= data.len() <= 64` → returns `Ok(CanAnyFrame::RawFd(_))`
- If `data.len() > 64` → returns `Err(CanError)`

The benchmarks cover several scenarios:

- `generate_frame_classic_8_bytes`
  Payload exactly 8 bytes → classical CAN, `RawStd`.

- `generate_frame_fd_64_bytes`
  Payload exactly 64 bytes → CAN FD, `RawFd` with maximum payload.

- `generate_frame_promotes_to_fd_9_bytes`
  Payload just above the classical limit (9 bytes) → checks the “promotion” boundary from classical to FD.

- `generate_frame_fd_payload_too_big_error`
  Payload > 64 bytes → error path measuring how cheap the rejection of invalid input is.

These benchmarks measure:

- Branching cost (deciding between classic/FD/error).
- Cost of the internal construction helpers (`build_std_frame`, `build_fd_frame`).
- Any extra logic around ID normalization and error path.

---

## 5. How the benchmarks are written

Each benchmark follows the Criterion pattern:

```rust
fn bench_something(c: &mut Criterion) {
    // Prepare any input data outside the inner loop
    let id: u32 = 0x123;
    let payload = [0xAAu8; 8];

    c.bench_function("some_name", |b| {
        b.iter(|| {
            // Hot path: call the function under test
            let res = generate_frame(id, &payload[..]);

            // Keep the result alive to avoid it being optimized out
            let _ = criterion::black_box(&res);

            // Invariants are checked with debug_assert! to avoid overhead in bench/profile
            debug_assert!(
                matches!(res, Ok(CanAnyFrame::RawStd(_))),
                "expected RawStd for payload <= 8 bytes"
            );
        });
    });
}
```

Important details:

- **`black_box`** prevents the compiler from optimizing away the computation under test.
- `debug_assert!` is used instead of `assert!` inside the hot loop to ensure:
  - correctness is checked in debug builds and during development,
  - no overhead in release/bench builds (debug asserts are compiled out).
- Inputs (IDs, payload arrays) are prepared **outside** the `b.iter` closure to avoid including setup time in the measurement.

---

## 6. Interpreting benchmark results

After running `cargo bench -p lib_sockcan`, Criterion prints a summary like:

```text
CanFrameRaw::new_len8
                        time:   [2.19 ns 2.20 ns 2.21 ns]
                        change: [-x.xx% -y.yy% +z.zz%] (p = ...)
                        ...
generate_frame_classic_8_bytes
                        time:   [7.xx ns 7.yy ns 7.zz ns]
                        ...
```

Key points:

- **`time`** shows a confidence interval `[min median max]` for the measured execution time.
- **`change`** compares the current run with the previous one (if present), indicating regression or improvement.
- Outliers are reported as “high mild”, “high severe”, etc. Some outliers are normal on noisy systems.

For deeper analysis, you can open the HTML report:

- Look under `target/criterion/frame_generation/` (or similar).
- Open `report/index.html` in a browser.
- You get charts of distribution, comparison across runs, etc.

Use these reports to:

- Detect performance regressions after code changes.
- Compare alternative implementations (e.g., different ID normalization strategies or construction patterns).
- Understand variance and stability of the measurements.

---

## 7. Best practices and next steps

### 7.1 Best practices for extending benchmarks

When adding new benchmarks:

- Keep each micro-benchmark **small and focused**:
  - 1 function, 1 hot path, 1 scenario.
- Avoid doing I/O (syscalls, sockets) in micro-benchmarks:
  - If you benchmark sending frames, isolate the syscall behind a mock or use a `socketpair` only if really needed.
- Use `black_box` systematically to avoid unwanted optimizations.
- Pair benchmarks with **unit tests** and, when possible, **property tests**:
  - Benchmarks for speed,
  - Tests for correctness and invariants.

### 7.2 Potential future benchmarks

Some useful extensions:

- Benchmarks for `write_frame` (with a mocked or in-memory sink instead of a real CAN socket).
- Benchmarks for frame parsing functions when they appear (e.g., DBC parser, binary decoder).
- Benchmarks focused on **error paths**, especially:
  - invalid payload lengths,
  - malformed frames,
  - misaligned buffers.

### 7.3 CI integration

Although benchmarks are not usually run in CI (too long, too noisy), you can:

- Run them locally before/after significant refactors.
- Check in the `criterion` regression files if you want stable behavior across runs.
- Optionally, use a separate job or manual workflow to run `cargo bench` on a controlled environment (dedicated machine, low noise).

---

## 8. Summary

- The benchmarks in `sockcan/benches/frame_generation.rs` measure the performance of CAN and CAN FD frame construction and `generate_frame`.
- They use Criterion for statistically robust measurements and regression tracking.
- Running `cargo bench -p lib_sockcan` is enough to execute them and produce both text and HTML reports.
- The design intentionally avoids I/O and focuses on the core data-path cost, making the results representative for embedded and low-latency use cases.
