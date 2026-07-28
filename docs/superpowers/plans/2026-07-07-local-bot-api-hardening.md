# Local Bot API Hardening Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Harden teldown for Local Bot API Server deployments by adding token-file config, explicit shutdown actions, stoppable downloader workers, TDLib-GC-tolerant local copy retries, structured logs, and Docker layout.

**Architecture:** Keep one Rust bot binary with teloxide handlers and downloader workers, but add an application-level shutdown coordinator instead of relying on teloxide's Ctrl-C handler. Treat Bot API Server file paths as read-only TDLib-owned cache paths: copy immediately, retry `getFile` if a local source disappears, and use Docker mounts with identical absolute paths.

**Tech Stack:** Rust 2021, `tokio`, `teloxide`, `sqlx`, `clap`, `tracing`, `reqwest`, Docker, and focused red-green tests.

---

## File Structure

- `src/config.rs`: add `--bot-token-file`, shutdown action enum, config finalization, and tests.
- `src/shutdown.rs`: new shutdown signal/action helpers and Bot API `close`/`logOut` wrapper.
- `src/main.rs`: load finalized config, start stoppable workers, run dispatcher with shutdown token, then execute configured Bot API shutdown action.
- `src/bot.rs`: accept an external shutdown token instead of using `.enable_ctrlc_handler()`.
- `src/downloader.rs`: add worker shutdown token, local-source-disappeared retry flow, and more tracing.
- `src/lib.rs`: export `shutdown`.
- `tests/downloader_tests.rs`: add regression tests for local copy source disappearance and worker shutdown.
- `tests/shutdown_tests.rs`: verify shutdown action parsing and Bot API method selection helpers.
- `docker/bot-api/Dockerfile`: move the current Bot API Server Dockerfile content here.
- `docker/bot/Dockerfile`: build the Rust bot binary.
- `compose.yaml`: run Bot API Server and bot with shared read-only Bot API cache mounts for the bot.
- `README.md`: document local Bot API mode, shutdown action choice, cache GC behavior, and secret-file usage.

## Task 1: Config Finalization and Shutdown Action

- [ ] Add tests in `src/config.rs` that verify `--bot-token-file` reads a token from disk, explicit `--bot-token` overrides file content, and `--shutdown-bot-api-action` parses `none`, `close`, and `logout`.
- [ ] Run `cargo test config::tests -- --nocapture` and confirm the new tests fail because the fields and finalization method do not exist.
- [ ] Implement `ShutdownBotApiAction`, `AppConfigArgs`, `AppConfig`, and `AppConfigArgs::finalize()` so token loading happens after clap parsing without printing secrets.
- [ ] Update `src/main.rs` to parse `AppConfigArgs::parse().finalize().await?`.
- [ ] Re-run `cargo test config::tests -- --nocapture` and confirm the config tests pass.

## Task 2: Shutdown Module

- [ ] Add unit tests in `tests/shutdown_tests.rs` for converting shutdown actions to Bot API method names: `None -> None`, `Close -> close`, `Logout -> logOut`.
- [ ] Run `cargo test --test shutdown_tests -- --nocapture` and confirm failure because `src/shutdown.rs` does not exist.
- [ ] Create `src/shutdown.rs` with `bot_api_shutdown_method`, `wait_for_shutdown_signal`, and `run_bot_api_shutdown_action`.
- [ ] Export `pub mod shutdown;` from `src/lib.rs`.
- [ ] Re-run `cargo test --test shutdown_tests -- --nocapture` and confirm it passes.

## Task 3: Stoppable Dispatcher and Workers

- [ ] Add a downloader test that starts `run_workers` with a cancellation token, cancels it, and verifies all worker handles finish.
- [ ] Run the downloader worker shutdown test and confirm failure because `run_workers` does not accept a cancellation token.
- [ ] Change `run_workers` to accept `tokio_util::sync::CancellationToken` and use `tokio::select!` around idle/error sleeps.
- [ ] Change `bot::run_bot` to accept a `CancellationToken` and call `dispatch_with_listener` using teloxide's shutdown token wiring or equivalent dispatcher shutdown future.
- [ ] Update `main.rs` to create one cancellation token, spawn a signal waiter, cancel the token on SIGINT/SIGTERM, wait for dispatcher and workers, then call the configured Bot API shutdown action.
- [ ] Run `cargo test downloader_tests::workers_stop_when_cancelled -- --nocapture` and confirm it passes.

## Task 4: TDLib GC-Tolerant Local Copy

- [ ] Add a downloader test where Local Bot API mode returns an absolute local path, `is_readable_local_file` returns true, the first `copy_local` fails with `NotFound`, and a second `getFile` returns a readable replacement path. Expected result: task completes, `getFile` called twice, local copy called twice, no HTTP fallback.
- [ ] Run the new downloader test and confirm it fails because the downloader records a retry after the first local copy failure.
- [ ] Refactor `download_claimed_task` so Local Bot API local-copy attempts call `getFile` again once when the source disappears during copy.
- [ ] Keep HTTP fallback only for unreadable or relative paths, not for a source that was readable and then vanished mid-copy.
- [ ] Add tracing fields for task id, file id, source path, retry reason, and final output path.
- [ ] Re-run the new downloader test and the existing downloader tests.

## Task 5: Logging and Error Classification

- [ ] Add tests for `classify_error` or a small typed error wrapper so source-disappeared local copies classify as `local_file`, filesystem rename/write errors classify as `filesystem`, and HTTP failures classify as `download_http`.
- [ ] Run the classification tests and confirm failure for any missing cases.
- [ ] Add structured `tracing::{info,warn,error}` calls around startup, task claim, getFile, local copy, HTTP download, completion, retry scheduling, and shutdown action result.
- [ ] Re-run downloader and config tests.

## Task 6: Docker Layout and Documentation

- [ ] Create `docker/bot-api/Dockerfile` from the existing top-level Bot API Server Dockerfile content without deleting the user's top-level `Dockerfile`.
- [ ] Create `docker/bot/Dockerfile` for a multi-stage Rust release build.
- [ ] Create `compose.yaml` with `bot-api` and `bot` services. Mount Bot API Server `--dir` and `--temp-dir` at identical absolute paths in both containers; mount them read-only in the bot container; mount bot data/output/logs separately as writable.
- [ ] Document `.secrets` usage with secret files or env vars, avoiding token-in-argv examples as the recommended path.
- [ ] Document TDLib storage optimizer behavior: automatic background GC exists, but bot tasks must copy promptly and retry if source cache files disappear.

## Task 7: Full Verification

- [ ] Run `cargo fmt --all`.
- [ ] Run `cargo test`.
- [ ] Run `cargo check`.
- [ ] Inspect `git status --short` and confirm only intended files changed, with pre-existing user `.gitignore` and top-level `Dockerfile` changes preserved.
