# OpusMail

Extremely fast, local-first desktop mail client written in Rust.

**Performance is the product:** instant startup, SQLite-backed offline cache with FTS5 search, async IO (Tokio), and lazy UI rendering for large mailboxes.

Long-term goal: feature parity with Microsoft Outlook across mail, calendar, contacts, tasks, rules, search, multi-account, attachments, HTML rendering, signatures, drafts, conversations, and Microsoft 365 / Gmail / IMAP / SMTP / Exchange-style / CalDAV / CardDAV support. See [ROADMAP.md](ROADMAP.md).

## Why egui?

Milestone 1 uses **[egui](https://www.egui.rs/) + eframe** for the GUI:

- Immediate-mode UI maps cleanly to virtualized message lists (only visible rows paint).
- Very fast cold start compared with heavier retained-mode toolkits.
- Pure Rust, easy to ship as a single binary with the core library.
- Async work stays on Tokio; the UI talks to `opusmail-core` over channels.

Alternatives like iced are excellent for retained widget trees; we can revisit if richer document layout becomes the bottleneck. Core mail logic lives in `opusmail-core` and does not depend on the GUI crate.

## Workspace layout

```
Cargo.toml                 # workspace root
ROADMAP.md                 # prioritized milestones
crates/
  opusmail-core/           # accounts, IMAP/SMTP, SQLite, search, MIME, drafts
  opusmail-app/            # egui desktop shell
```

## Build

Requires a recent Rust toolchain (stable; see `rust-toolchain.toml`).

```bash
cargo build --release
```

Debug build:

```bash
cargo build
```

### Installer / distributable packages

Build Linux + Windows binaries and a Windows Setup installer in one step:

```bash
# Needs mingw-w64 + nsis for the Windows .exe installer
./packaging/build-installer.sh
```

Outputs under `dist/`:

| File | Platform |
|------|----------|
| `OpusMail-Setup-0.1.0.exe` | Windows installer (Start Menu + Desktop shortcuts, uninstall) |
| `opusmail.exe` | Portable Windows binary |
| `opusmail-linux-x86_64` | Portable Linux binary |

Linux user install (copies into `~/.local/bin` + desktop entry):

```bash
cargo build --release -p opusmail-app
./packaging/linux/install.sh
```

### In-app updates

OpusMail can update itself without running Setup again:

1. Publish a GitHub Release tagged `opusmail-vX.Y.Z` with assets named `opusmail.exe` and `opusmail-linux-x86_64` (the release workflow does this on tag push).
2. In the app, click **Check for updates** → **Install & restart**.

The updater downloads the portable binary for your OS, swaps it in place, and relaunches. Optional overrides: `OPUSMAIL_UPDATE_OWNER`, `OPUSMAIL_UPDATE_REPO`, `OPUSMAIL_UPDATE_API`.

## Run

```bash
cargo run -p opusmail-app
```

Or after packaging: `./dist/opusmail-linux-x86_64` / `OpusMail-Setup-0.1.0.exe` on Windows.

On first launch the app creates demo accounts backed by an in-memory mock IMAP mailbox (no credentials required) and opens the local SQLite cache under your platform data directory (`~/.local/share/opusmail` on Linux).

Optional environment variables:

| Variable | Meaning |
|----------|---------|
| `OPUSMAIL_DB` | Override SQLite database path |
| `RUST_LOG` | Tracing filter, e.g. `opusmail=debug` |

## Test

```bash
cargo test --workspace
```

IMAP/SMTP flows are covered with a mock in-memory backend — no live mail servers or secrets.

## Lint

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
```

## Milestone 1 status

Working end-to-end against the mock backend:

- Multi-account IMAP + SMTP configuration
- Local SQLite cache + FTS5 search
- Folder list, threaded message list
- Message view (plain text + sanitized HTML)
- Compose / reply / forward with attachments
- Drafts

Next up: real IMAP/SMTP polish (IDLE, incremental sync, keyring) — see [ROADMAP.md](ROADMAP.md).
