# local development override using Cargo patch (no source changes)

This guide explains how a developer can work with a **local checkout** while keeping the project sources unchanged, by using a **local patch configuration**. The upstream dependency source is:

- `https://github.com/redpesk-common/canforge-rs.git`

The goal is:

- the repository you build does **not** need any `Cargo.toml` modification committed to it;
- each developer can opt-in locally by adding a `patch` in their own configuration.

## 1) clone the upstream repo locally

Choose a directory where you keep your dev checkouts:

```bash
mkdir -p ~/dev/redpesk-common
cd ~/dev/redpesk-common
git clone https://github.com/redpesk-common/canforge-rs.git
```

(Optional) checkout the branch you want to develop on:

```bash
cd ~/dev/redpesk-common/canforge-rs
git checkout main
```

## 2) identify the crate(s) you want to override

From inside the consumer project (the project that depends on the git repo), determine which crate name(s) are coming from the `canforge-rs` git source.

Example for `dbcparser`:

```bash
cargo tree | grep -E "dbcparser|canforge-rs"
```

The **crate name** is the `package.name` inside the crate’s `Cargo.toml`. For `dbcparser`, it is typically `dbcparser`.

If you need to confirm, in your local checkout:

```bash
cd ~/dev/redpesk-common/canforge-rs
cat dbcparser/Cargo.toml | grep -E '^name\s*='
```

## 3) add a local patch in Cargo user config (per-developer)

Cargo supports user-level configuration in:

- `~/.cargo/config.toml` (recommended)

Create or edit this file and add a patch section targeting the git URL.

### example: override `dbcparser` to a local checkout

```toml
# ~/.cargo/config.toml

[patch."https://github.com/redpesk-common/canforge-rs.git"]
dbcparser = { path = "/home/<you>/dev/redpesk-common/canforge-rs/dbcparser" }
```

Notes:

- Use an **absolute path** to avoid surprises.
- Replace `/home/<you>/...` with your actual path.
- You can patch multiple crates from the same git repo under the same section.

### patch multiple crates from canforge-rs (if needed)

```toml
# ~/.cargo/config.toml

[patch."https://github.com/redpesk-common/canforge-rs.git"]
dbcparser = { path = "/home/<you>/dev/redpesk-common/canforge-rs/dbcparser" }
some-other-crate = { path = "/home/<you>/dev/redpesk-common/canforge-rs/some-other-crate" }
```

## 4) build normally (no repo changes)

In the consumer project:

```bash
cargo build
cargo test
```

Cargo will keep resolving the dependency as coming from the git URL, but will **replace** the selected crate(s) with your local `path` version.

## 5) verify the override is active

From the consumer project:

```bash
cargo tree | grep -E "dbcparser|canforge-rs"
```

You should see `dbcparser` resolved from a local path rather than pulled from git.

If you need more detail:

```bash
cargo tree -i dbcparser
```

## 6) common pitfalls

### the patch has no effect

Most common causes:

- The git URL in the project dependency does not exactly match the patch key.
  - The patch key must match the dependency URL character-for-character (including `.git`).
- The crate name is wrong (must match `package.name`).
- The project depends on a different crate than you think (check with `cargo tree`).

### lockfile confusion

If the consumer project uses `Cargo.lock`, changes in patching can appear “sticky” if you switch back and forth.

Try:

```bash
cargo clean
cargo build
```

In stubborn cases:

```bash
rm -rf target
cargo build
```

## 7) how to disable the local override

Remove (or comment out) the `[patch."https://github.com/redpesk-common/canforge-rs.git"]` section in `~/.cargo/config.toml`, then rebuild.

```bash
cargo clean
cargo build
```

## 8) recommended team convention

- Do not commit any patch to the repo.
- Document the local patch approach in `CONTRIBUTING.md` (or similar).
- Developers opt in by editing `~/.cargo/config.toml` only.
