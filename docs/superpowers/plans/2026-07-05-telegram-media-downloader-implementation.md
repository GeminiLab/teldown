# Telegram Media Downloader Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the first version of a Rust/teloxide Telegram bot that records media download tasks in SQLite, downloads supported image/video media into configured user/date directories, retries failures, and exposes user-scoped progress commands.

**Architecture:** One Rust binary owns Telegram update handling, SQLx/SQLite persistence, and a Tokio background downloader pool. Bot handlers only extract supported media and enqueue tasks; downloader workers claim tasks from SQLite and perform Local Bot API path copy or HTTP download with retry bookkeeping.

**Tech Stack:** Rust 2021, `tokio`, `teloxide`, `sqlx` with SQLite migrations, `clap`, `tracing`, `reqwest`, `anyhow`/`thiserror`, `tempfile`, and focused unit tests.

---

## File Structure

- `Cargo.toml`: package metadata and dependencies.
- `.gitignore`: ignore build output, local database files, and downloaded media.
- `migrations/20260705000000_init.sql`: SQLite schema for tasks and task errors.
- `src/main.rs`: process startup, configuration load, database init, worker startup, dispatcher startup, and shutdown wiring.
- `src/lib.rs`: public module declarations for tests.
- `src/config.rs`: `clap` configuration and validation.
- `src/db.rs`: SQLx pool setup, migrations, task repository, task claiming, retry/failure/completion updates, and query helpers.
- `src/media.rs`: media extraction types and helpers.
- `src/paths.rs`: output path generation, filename fallback, sanitization, and duplicate resolution.
- `src/downloader.rs`: downloader worker loop, file source resolution, HTTP/local copy, retry handling, and testable traits.
- `src/commands.rs`: command parsing and user-facing response formatting.
- `src/bot.rs`: teloxide handler assembly and message/command routing.
- `tests/db_tests.rs`: SQLite migration and repository behavior.
- `tests/paths_tests.rs`: path and filename behavior.
- `tests/downloader_tests.rs`: retry/state behavior using fakes.
- `tests/commands_tests.rs`: command formatting and authorization behavior.

## Task 1: Scaffold Rust Project

**Files:**
- Create: `Cargo.toml`
- Create: `.gitignore`
- Create: `src/lib.rs`
- Create: `src/main.rs`

- [ ] **Step 1: Create the package and dependency manifest**

Create `Cargo.toml` with:

```toml
[package]
name = "teldown"
version = "0.1.0"
edition = "2021"

[dependencies]
anyhow = "1"
async-trait = "0.1"
chrono = { version = "0.4", features = ["clock"] }
clap = { version = "4", features = ["derive", "env"] }
futures-util = "0.3"
mime = "0.3"
reqwest = { version = "0.12", default-features = false, features = ["rustls-tls", "stream"] }
sanitize-filename = "0.6"
sqlx = { version = "0.8", features = ["runtime-tokio-rustls", "sqlite", "chrono"] }
teloxide = { version = "0.17", features = ["macros", "rustls"] }
thiserror = "2"
tokio = { version = "1", features = ["macros", "rt-multi-thread", "fs", "signal", "io-util", "time"] }
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter", "fmt"] }

[dev-dependencies]
tempfile = "3"
```

- [ ] **Step 2: Add generated-file ignores**

Create `.gitignore` with:

```gitignore
/target/
*.db
*.db-shm
*.db-wal
/downloads/
/.sqlx/
```

- [ ] **Step 3: Create module skeleton**

Create `src/lib.rs` with:

```rust
pub mod bot;
pub mod commands;
pub mod config;
pub mod db;
pub mod downloader;
pub mod media;
pub mod paths;
```

Create `src/main.rs` with a temporary compile target:

```rust
fn main() {
    println!("teldown scaffold");
}
```

- [ ] **Step 4: Verify scaffold**

Run: `cargo check`

Expected: dependency resolution succeeds and compilation only fails if declared modules are missing. Add empty files for the declared modules before rerunning.

- [ ] **Step 5: Commit**

Run:

```bash
git add Cargo.toml .gitignore src
git commit -m "chore: scaffold Rust project"
```

## Task 2: Configuration

**Files:**
- Create: `src/config.rs`
- Modify: `src/main.rs`

- [ ] **Step 1: Write configuration tests**

Add unit tests in `src/config.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::AppConfig;
    use clap::Parser;
    use std::path::PathBuf;

    #[test]
    fn parses_cli_defaults() {
        let cfg = AppConfig::parse_from(["teldown", "--bot-token", "123:abc"]);
        assert_eq!(cfg.bot_token, "123:abc");
        assert_eq!(cfg.database_url, "sqlite://teldown.db");
        assert_eq!(cfg.output_path, PathBuf::from("./downloads"));
        assert_eq!(cfg.api_base_url, "https://api.telegram.org");
        assert!(!cfg.local_bot_api);
        assert_eq!(cfg.concurrency, 2);
        assert_eq!(cfg.max_retries, 3);
    }

    #[test]
    fn parses_local_mode_options() {
        let cfg = AppConfig::parse_from([
            "teldown",
            "--bot-token",
            "123:abc",
            "--database-url",
            "sqlite://custom.db",
            "--output-path",
            "/data/out",
            "--api-base-url",
            "http://127.0.0.1:8081",
            "--local-bot-api",
            "--concurrency",
            "4",
            "--max-retries",
            "5",
        ]);
        assert_eq!(cfg.database_url, "sqlite://custom.db");
        assert_eq!(cfg.output_path, PathBuf::from("/data/out"));
        assert_eq!(cfg.api_base_url, "http://127.0.0.1:8081");
        assert!(cfg.local_bot_api);
        assert_eq!(cfg.concurrency, 4);
        assert_eq!(cfg.max_retries, 5);
    }
}
```

- [ ] **Step 2: Run tests and confirm failure**

Run: `cargo test config::tests -- --nocapture`

Expected: FAIL because `AppConfig` is not implemented.

- [ ] **Step 3: Implement `AppConfig`**

Implement `src/config.rs`:

```rust
use clap::Parser;
use std::path::PathBuf;

#[derive(Debug, Clone, Parser)]
#[command(name = "teldown", version, about = "Telegram media downloader bot")]
pub struct AppConfig {
    #[arg(long, env = "TELOXIDE_TOKEN", hide_env_values = true)]
    pub bot_token: String,

    #[arg(long, default_value = "sqlite://teldown.db")]
    pub database_url: String,

    #[arg(long, default_value = "./downloads")]
    pub output_path: PathBuf,

    #[arg(long, default_value = "https://api.telegram.org")]
    pub api_base_url: String,

    #[arg(long, default_value_t = false)]
    pub local_bot_api: bool,

    #[arg(long, default_value_t = 2)]
    pub concurrency: usize,

    #[arg(long, default_value_t = 3)]
    pub max_retries: u32,
}

impl AppConfig {
    pub const RETRY_DELAYS_SECONDS: [i64; 3] = [60, 300, 1800];
}
```

- [ ] **Step 4: Wire startup parsing**

Update `src/main.rs`:

```rust
use clap::Parser;
use teldown::config::AppConfig;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _config = AppConfig::parse();
    Ok(())
}
```

- [ ] **Step 5: Verify and commit**

Run: `cargo test config::tests -- --nocapture`

Expected: PASS.

Commit:

```bash
git add src/config.rs src/main.rs
git commit -m "feat: add CLI configuration"
```

## Task 3: SQLite Schema and Repository

**Files:**
- Create: `migrations/20260705000000_init.sql`
- Create: `src/db.rs`
- Create: `tests/db_tests.rs`

- [ ] **Step 1: Write migration**

Create `migrations/20260705000000_init.sql` with `tasks` and `task_errors`. Use integer timestamps for Unix seconds and text task statuses:

```sql
CREATE TABLE tasks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    added_by_user_id INTEGER NOT NULL,
    added_by_username TEXT,
    added_by_display_name TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    message_id INTEGER NOT NULL,
    media_group_id TEXT,
    forward_origin_type TEXT,
    forward_origin_id INTEGER,
    forward_origin_name TEXT,
    telegram_file_id TEXT NOT NULL,
    telegram_file_unique_id TEXT NOT NULL,
    media_kind TEXT NOT NULL,
    mime_type TEXT,
    original_file_name TEXT,
    file_size INTEGER,
    status TEXT NOT NULL DEFAULT 'queued',
    output_dir TEXT,
    output_file_name TEXT,
    output_path TEXT,
    downloaded_bytes INTEGER NOT NULL DEFAULT 0,
    retry_count INTEGER NOT NULL DEFAULT 0,
    next_retry_at INTEGER,
    created_at INTEGER NOT NULL,
    started_at INTEGER,
    completed_at INTEGER,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_tasks_owner_created ON tasks(added_by_user_id, created_at DESC);
CREATE INDEX idx_tasks_status_retry ON tasks(status, next_retry_at);

CREATE TABLE task_errors (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    attempt INTEGER NOT NULL,
    error_kind TEXT NOT NULL,
    error_message TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX idx_task_errors_task_created ON task_errors(task_id, created_at DESC);
```

- [ ] **Step 2: Write repository tests**

Create `tests/db_tests.rs` covering migrations, task insertion, task claiming, failure retry, and user-scoped queries.

Use these test names:

```rust
#[tokio::test]
async fn creates_and_lists_user_tasks() {}

#[tokio::test]
async fn claims_only_queued_tasks_once() {}

#[tokio::test]
async fn records_retry_then_failure() {}

#[tokio::test]
async fn recovers_stale_downloading_tasks() {}
```

- [ ] **Step 3: Run tests and confirm failure**

Run: `cargo test --test db_tests -- --nocapture`

Expected: FAIL because `db` types and functions are missing.

- [ ] **Step 4: Implement repository**

Implement `src/db.rs` with:

- `TaskStatus` enum using string conversion.
- `NewTask` input struct.
- `TaskRecord` output struct.
- `TaskSummary` counts struct.
- `init_pool(database_url: &str) -> anyhow::Result<SqlitePool>`.
- `run_migrations(pool: &SqlitePool) -> anyhow::Result<()>`.
- `insert_task(pool, new_task) -> anyhow::Result<TaskRecord>`.
- `list_user_tasks(pool, user_id, limit, offset)`.
- `get_user_task(pool, user_id, task_id)`.
- `summarize_user_tasks(pool, user_id)`.
- `claim_next_task(pool, now_ts)`.
- `mark_completed(pool, task_id, output_dir, output_file_name, output_path)`.
- `record_failure(pool, task_id, error_kind, error_message, max_retries, retry_delays, now_ts)`.
- `recover_stale_downloading(pool)`.

Use SQLx runtime queries rather than `query!` macros so the first implementation does not require offline SQLx metadata.

- [ ] **Step 5: Verify and commit**

Run: `cargo test --test db_tests -- --nocapture`

Expected: PASS.

Commit:

```bash
git add migrations src/db.rs tests/db_tests.rs
git commit -m "feat: add SQLite task repository"
```

## Task 4: Output Paths and Filenames

**Files:**
- Create: `src/paths.rs`
- Create: `tests/paths_tests.rs`

- [ ] **Step 1: Write path tests**

Create tests:

```rust
#[test]
fn builds_user_year_month_directory() {}

#[test]
fn keeps_original_filename_when_available() {}

#[test]
fn generates_fallback_photo_name() {}

#[test]
fn appends_suffix_when_name_exists() {}

#[test]
fn sanitizes_path_separators() {}
```

- [ ] **Step 2: Run tests and confirm failure**

Run: `cargo test --test paths_tests -- --nocapture`

Expected: FAIL because path helpers are missing.

- [ ] **Step 3: Implement path helpers**

Implement:

- `OutputPlan { dir: PathBuf, file_name: String, path: PathBuf }`.
- `MediaKindForPath` enum or reuse a DB/media enum.
- `plan_output_path(root, user_id, created_at, task_id, media_kind, mime_type, original_file_name)`.
- `unique_path(dir, desired_file_name)`.

Use `chrono::DateTime<Utc>` to derive year and month. Use `sanitize_filename` and preserve extensions. Duplicate handling must produce `name (1).ext`.

- [ ] **Step 4: Verify and commit**

Run: `cargo test --test paths_tests -- --nocapture`

Expected: PASS.

Commit:

```bash
git add src/paths.rs tests/paths_tests.rs
git commit -m "feat: add output path planning"
```

## Task 5: Media Extraction

**Files:**
- Create: `src/media.rs`

- [ ] **Step 1: Write media unit tests**

Add tests to `src/media.rs` for pure helpers:

```rust
#[test]
fn accepts_image_and_video_documents() {}

#[test]
fn rejects_non_media_documents() {}

#[test]
fn infers_extension_from_mime() {}
```

- [ ] **Step 2: Run tests and confirm failure**

Run: `cargo test media::tests -- --nocapture`

Expected: FAIL because media helpers are missing.

- [ ] **Step 3: Implement media types and helpers**

Implement:

- `MediaKind { Photo, Video, Document }`.
- `MediaCandidate` with file IDs, kind, MIME, file size, original filename, message metadata, media group ID, and owner metadata.
- `is_supported_document_mime(mime: Option<&str>) -> bool`.
- `extension_for_mime(mime: Option<&str>, kind: MediaKind) -> &'static str`.
- `extract_media_candidates(message: &teloxide::types::Message) -> Vec<MediaCandidate>`.

For `photo`, choose the largest size by file size when available, otherwise by width multiplied by height. For `document`, require MIME type starting with `image/` or `video/`.

- [ ] **Step 4: Verify and commit**

Run: `cargo test media::tests -- --nocapture`

Expected: PASS.

Commit:

```bash
git add src/media.rs
git commit -m "feat: extract supported Telegram media"
```

## Task 6: Downloader Core

**Files:**
- Create: `src/downloader.rs`
- Create: `tests/downloader_tests.rs`

- [ ] **Step 1: Write downloader state tests**

Create tests using fake file providers:

```rust
#[tokio::test]
async fn fails_remote_oversized_file_without_retry() {}

#[tokio::test]
async fn prefers_readable_local_file_in_local_mode() {}

#[tokio::test]
async fn falls_back_to_http_when_local_path_unreadable() {}

#[tokio::test]
async fn records_retry_for_transient_download_error() {}
```

- [ ] **Step 2: Run tests and confirm failure**

Run: `cargo test --test downloader_tests -- --nocapture`

Expected: FAIL because downloader APIs are missing.

- [ ] **Step 3: Implement downloader interfaces**

Implement:

- `DownloaderConfig`.
- `TelegramFile { path: String, size: Option<i64> }`.
- `TelegramFileClient` trait with `get_file`.
- `FileDownloader` trait with local copy and HTTP download operations.
- `process_one_task(...)` function that claims or accepts a task, plans output path, resolves file source, writes `.part`, renames final file, and updates DB.
- `run_workers(...)` loop that runs `concurrency` worker tasks and polls queued/due tasks.

Keep Telegram API access behind traits so tests do not require live credentials.

- [ ] **Step 4: Verify and commit**

Run: `cargo test --test downloader_tests -- --nocapture`

Expected: PASS.

Commit:

```bash
git add src/downloader.rs tests/downloader_tests.rs
git commit -m "feat: add downloader worker core"
```

## Task 7: Commands and Formatting

**Files:**
- Create: `src/commands.rs`
- Create: `tests/commands_tests.rs`

- [ ] **Step 1: Write command formatting tests**

Create tests:

```rust
#[test]
fn formats_status_summary() {}

#[test]
fn formats_task_list_page() {}

#[test]
fn formats_task_detail_with_latest_error() {}

#[test]
fn rejects_task_that_user_does_not_own() {}
```

- [ ] **Step 2: Run tests and confirm failure**

Run: `cargo test --test commands_tests -- --nocapture`

Expected: FAIL because command formatting functions are missing.

- [ ] **Step 3: Implement commands module**

Implement:

- `Command` enum using `teloxide::utils::command::BotCommands` for `/status`, `/tasks`, `/task`, and `/help`.
- `format_status`.
- `format_task_list`.
- `format_task_detail`.
- DB-backed handlers that query only by requesting `added_by_user_id`.

- [ ] **Step 4: Verify and commit**

Run: `cargo test --test commands_tests -- --nocapture`

Expected: PASS.

Commit:

```bash
git add src/commands.rs tests/commands_tests.rs
git commit -m "feat: add user task commands"
```

## Task 8: Teloxide Bot Wiring

**Files:**
- Create: `src/bot.rs`
- Modify: `src/main.rs`

- [ ] **Step 1: Write handler tests for pure message decisions**

In `src/bot.rs`, add tests for:

```rust
#[test]
fn private_unsupported_message_gets_reply() {}

#[test]
fn group_unsupported_message_stays_silent() {}
```

- [ ] **Step 2: Run tests and confirm failure**

Run: `cargo test bot::tests -- --nocapture`

Expected: FAIL because bot decision helpers are missing.

- [ ] **Step 3: Implement bot wiring**

Implement:

- `build_dispatcher(bot, pool, config)` or `run_bot(config, pool)`.
- Command endpoint routing.
- Message endpoint routing for supported media.
- Summary reply after tasks are inserted.
- Private-chat unsupported message reply and group-chat silence.

Use `teloxide::adaptors::DefaultParseMode` only if needed; plain text is enough for the first version.

- [ ] **Step 4: Complete `main.rs` startup**

Update `main.rs` to:

1. Parse `AppConfig`.
2. Initialize `tracing_subscriber`.
3. Create output directory.
4. Initialize SQLx pool and migrations.
5. Recover stale `downloading` tasks.
6. Start downloader workers.
7. Start teloxide dispatcher.

- [ ] **Step 5: Verify and commit**

Run:

```bash
cargo test
cargo check
```

Expected: PASS.

Commit:

```bash
git add src/bot.rs src/main.rs
git commit -m "feat: wire Telegram bot runtime"
```

## Task 9: Final Verification and Documentation

**Files:**
- Create or modify: `README.md`

- [ ] **Step 1: Add usage documentation**

Create `README.md` with:

- Required Telegram bot token.
- Default remote Bot API usage.
- Local Bot API Server recommendation for files larger than 20 MB.
- Example CLI commands.
- Output directory layout.
- Supported Telegram message types.
- Query commands.

- [ ] **Step 2: Run full verification**

Run:

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo check
```

Expected: all commands pass.

- [ ] **Step 3: Commit final docs**

Run:

```bash
git add README.md
git commit -m "docs: add usage guide"
```

## Self-Review

- Spec coverage: The tasks cover Rust/teloxide setup, `clap` configuration, SQLx SQLite persistence, media extraction, output path rules, duplicate filename handling, Local Bot API Server behavior, retry/error logging, command queries, and no proactive completion notifications.
- Placeholder scan: The plan contains no unfinished marker or deferred requirement. Tests are named explicitly and each task has a verification command.
- Type consistency: Shared concepts are named consistently across tasks: `AppConfig`, `MediaCandidate`, `TaskStatus`, `TaskRecord`, `TaskSummary`, `DownloaderConfig`, `TelegramFileClient`, and `FileDownloader`.
