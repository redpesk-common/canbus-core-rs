# sockcan

Rust workspace providing the `sockcan` library and a set of example applications on top of Linux **SocketCAN**:

- raw CAN and CAN FD sockets,
- Broadcast Manager (BCM) sockets,
- J1939 sockets,
- DBC-driven signal decoding demos (BMS, Model 3).

It targets in-vehicle / embedded applications that need a relatively low-level but ergonomic Rust interface to the Linux CAN stack.

> ⚠️ The API is still evolving. Expect breaking changes between versions.

---

## features

### core library (`sockcan`)

- Safe(ish) wrapper around Linux SocketCAN:
  - central `CanError` error type,
  - helpers for CAN IDs, DLC, and payload handling,
  - explicit classic CAN vs CAN FD frame types.
- Support for:
  - **raw CAN / CAN FD** sockets,
  - **Broadcast Manager (BCM)** sockets,
  - **J1939** sockets.
- Optional **serde** integration (enable via `serde` / `serde_json` features).
- DBC-oriented building blocks via the `dbcpool` module:
  - store decoded signals,
  - share typed values across the application,
  - used by the BMS and Model3 demos.

### example applications

All examples live under `examples/` and are regular Rust binaries that depend on the `lib_sockcan` package.

- `can-basic`:
  - `can-read`: simple CLI CAN reader.
  - `can-read-tui`: TUI viewer using `ratatui`.
  - `write-can`: send frames based on a text log file.
  - `load-can-dump`: import / normalize CAN dumps.
  - `can-bcm`: Broadcast Manager (BCM) demo.
  - `can-j1939`: J1939 demo.
- `can-bms`:
  - `can-bms`: CLI BMS viewer (DBC-based).
  - `can-bms-tui`: TUI BMS viewer (DBC-based).
- `can-model3`:
  - `can-model3`: DBC-driven Model 3 demo.

Each example uses `env_logger`, so log verbosity can be controlled with the `RUST_LOG` environment variable.

---

## repository layout

This repository is a Cargo workspace:

- `Cargo.toml` – workspace definition.
- `sockcan/` – main library crate:
  - `Cargo.toml` – `lib_sockcan` package, `sockcan` library.
  - `build.rs` – build-time glue to C headers and platform specifics.
  - `src/`:
    - `sockcan-lib.rs` – library root, re-exports, `prelude` module.
    - `socket-can.rs` – raw CAN / CAN FD support.
    - `socket-bcm.rs` – Broadcast Manager support.
    - `socket-j1939.rs` – J1939 support.
    - `dbcpool-mod.rs` – DBC pool and typed values.
    - `utils-mod.rs` – shared types (errors, timestamps, helpers).
    - `capi/` – low-level C bindings (`sockcan-map.h`, etc.).
- `examples/basic/` – basic CAN / BCM / J1939 examples:
  - `src/*.rs` – example binaries.
  - `etc/dbc/*.dbc` – small DBC files.
  - `etc/candump/*.log` – sample dumps.
- `examples/bms/` – BMS demo:
  - `src/bms-display.rs` – CLI BMS viewer.
  - `src/bms-display-tui.rs` – TUI BMS viewer.
  - `etc/BMS.dbc` – BMS DBC description.
  - `etc/candump/bms-dump.log` – capture file.
  - `etc/bms-player.sh` – replay helper using `canplayer`.
- `examples/model3/` – Model 3 demo:
  - `src/can-model3.rs` – decoder / viewer.
  - `etc/dbc/model3can.dbc` – Model 3 DBC description.
  - `etc/candump/*.log` – example captures.
  - `etc/model3-player.sh` – replay helper.
- `examples/scripts/createvcan.sh` – helper script to bring up a `vcan` interface.
- `CONTRIBUTE.md` – contribution and tooling guidelines.
- `deny.toml` – `cargo-deny` configuration.
- `.pre-commit-config.yaml` – local checks (`cargo fmt`, `clippy`, `deny`, `audit`, tests).
- `rustfmt.toml` – project formatting rules.
- `.vscode/` – optional VS Code tasks / launch settings.

---

## requirements

This project is **Linux-only** and assumes a kernel with **SocketCAN** support.

You will typically need:

- Linux kernel with:
  - CAN support enabled,
  - `vcan` module (for virtual bus testing).
- A recent **Rust stable** toolchain (edition 2021).
- **can-utils**:
  - `candump`, `canplayer`, `cansend`, etc.
- (optional, but recommended for development):
  - `pre-commit`,
  - `cargo-deny`,
  - `cargo-audit`.

### virtual CAN setup

You can either use the helper script:

```bash
./examples/scripts/createvcan.sh
```

or create a vcan0 interface manually:

```bash
sudo modprobe vcan
sudo ip link add dev vcan0 type vcan
sudo ip link set up vcan0
```

Verify with:

```bash
ip link show vcan0
```

## build

### From the workspace root

```bash
# Build everything (library + all examples)
cargo build
```

To build only the library crate:

```bash
cargo build -p lib_sockcan
```

To build only examples

```bash
# Basic CAN tools
cargo build -p can-basic

# BMS demo
cargo build -p can-bms

# Model 3 demo
cargo build -p can-model3
```

## running the basic examples

All commands below assume you are at the workspace root and have a CAN interface (real or virtual) called vcan0. Replace vcan0 with your actual interface name if needed.

### write frames from a log (write-can)

write-can reads a text log and sends frames to a CAN interface. The exact log format follows the script’s expectations (see the comments and the regex in src/write-can.rs), typically inspired by candump output.

Example:

```bash
RUST_LOG=info cargo run -p can-basic --bin write-can -- \
  ./examples/basic/etc/candump/j1939-pgn129285.log \
  vcan0
```

Check --help for the actual CLI options

```bash
cargo run -p can-basic --bin write-can -- --help
```

### CAN text reader (can-read)

Simple text output for incoming frames

```bash
RUST_LOG=info cargo run -p can-basic --bin can-read -- vcan0
```

Typical usage:

- prints CAN ID, DLC, and payload bytes,
- runs until interrupted (Ctrl-C),
- logging level can be tuned via RUST_LOG (e.g. debug, info, warn).

### CAN TUI viewer (can-read-tui)

Interactive terminal UI with ratatui

```bash
RUST_LOG=info cargo run -p can-basic --bin can-read-tui -- vcan0
```

Behavior:

- maintains a table of observed CAN IDs,
- updates rows as new frames are received,
- shows decoded fields at a glance (depending on the implementation),
- quit with Ctrl-C or the key described in the on-screen help.

### parse / normalize CAN dump (load-can-dump)

load-can-dump demonstrates how to parse text-based CAN dumps and convert them into a more structured format.

Example:

```bash
cargo run -p can-basic --bin load-can-dump -- \
  ./examples/basic/etc/candump/j1939-pgn129285.log \
  /tmp/normalized.log
```

The program reads the input log, parses CAN frames, and writes a processed representation to the output file. See src/load-can-dump.rs for the exact output format.

### Broadcast Manager demo (can-bcm)

can-bcm exercises the Broadcast Manager API

```bash
RUST_LOG=info cargo run -p can-basic --bin can-bcm -- vcan0
```

It demonstrates how to:

- configure BCM filters in the kernel,
- subscribe to value changes,
- get notifications on timeouts or missing updates.

The code in src/read-bcm.rs is a good starting point if you want kernel-side filtering and periodic checks with minimal user-space overhead.

### J1939 demo (can-j1939)

can-j1939 showcases the J1939 socket interface:

```bash
RUST_LOG=info cargo run -p can-basic --bin can-j1939 -- vcan0
```

This example aims to illustrate:

- how to open a J1939 socket,
- how to receive and parse J1939 messages (PGN, source address, etc.),
- basic error handling and logging.

### Battery Management System demo (can-bms and can-bms-tui)

The BMS demo uses:

- the sockcan library for I/O,
- a DBC file (examples/bms/etc/dbc/BMS.dbc) for signal definitions,
- a captured log (examples/bms/etc/candump/bms-dump.log),
- canplayer to replay traffic into vcan0.

1. start the replay

Assuming vcan0 is up and can-utils is installed:

```bash
./examples/bms/etc/bms-player.sh
```

This script replays the BMS capture into vcan0 using canplayer. You can also run an equivalent canplayer command manually if needed.

2. run the CLI viewer

```bash
RUST_LOG=info cargo run -p can-bms --bin bms-display -- --iface vcan0
```

The CLI viewer typically displays:

- pack voltage / current,
- state of charge,
- cell min / max values,
- diagnostic flags (depending on the DBC content).

3. run the TUI viewer

```bash
RUST_LOG=info cargo run -p can-bms --bin bms-display-tui -- --iface vcan0
```

The TUI variant shows the same information in a richer terminal UI, with panels and periodic refresh. It is a good reference for integrating ratatui with sockcan and a DBC-based signal layer.

### Model 3 demo (can-model3)

The Model 3 demo lives in examples/model3/ and is built as the can-model3 package. It uses:

- sockcan for raw CAN access,
- dbcparser (build dependency) to consume model3can.dbc,
- sample CAN traces under examples/model3/etc/candump/.

Note: dbcparser is expected at ../../../canforge-rs/dbcparser relative to this crate. Make sure that repository is available at that path or adjust Cargo.toml accordingly.

1. start the Model 3 replay

With vcan0 up and can-utils installed:

```bash
./examples/model3/etc/model3-player.sh
```

This replays model3.log into vcan0.

2. run the demo

```bash
RUST_LOG=info cargo run -p can-model3 --bin can-model3 -- vcan0
```

The program decodes signals defined in model3can.dbc and prints or visualizes them (vehicle speed, steering, etc., depending on the DBC content). It is a realistic example of using sockcan together with a DBC-driven decoding pipeline.

## using the library in your own project

The workspace library package is named lib_sockcan, and the Rust crate it exposes is sockcan.

path dependency (same workspace or mono-repo)

If you have a Cargo workspace that includes this repository (or if you vendor sockcan/ directly), you can depend on it via a path:

```toml
[dependencies]
sockcan = { package = "lib_sockcan", path = "path/to/sockcan" }
```

In your Rust code:

```rust
use sockcan::prelude::*;

// now you can use the types re-exported in `prelude`:
// - raw CAN / CAN FD helpers
// - BCM and J1939 utilities
// - dbcpool and common error types
```

For more concrete examples, look at the code in examples/basic/, examples/bms/ and examples/model3/.

### development and quality checks

The repo is configured for a “CI-first” workflow with:
- rustfmt for formatting,
- clippy for linting,
- cargo-deny for license / dependency policy,
- cargo-audit for known vulnerabilities,
- a full cargo test run (including doctests).

### pre-commit hooks

To get the same checks locally as CI:

```bash
pipx install pre-commit  # or: pip install --user pre-commit
pre-commit install

# Optional: run once on the full tree
pre-commit run --all-files
```

This will run, among other things:

- cargo fmt --all --check,
- cargo clippy --all-targets --all-features -- -D warnings,
- cargo deny check,
- cargo audit,
- a full cargo test suite.

You can also invoke those commands directly if you prefer not to use pre-commit.

For more detail, see CONTRIBUTE.md.

### license

The Rust crate (lib_sockcan / sockcan) is licensed under the MIT license, as declared in sockcan/Cargo.toml.

Individual files may carry additional SPDX headers, but the overall project is intended to be MIT-licensed and suitable for integration in both open-source and proprietary codebases.

Please consult the source headers and your organization’s policies if you have stricter compliance requirements.
