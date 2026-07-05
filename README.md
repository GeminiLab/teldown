# teldown

Rust Telegram bot for downloading images and videos from messages users send or forward to the bot.

## Features

- Supports Telegram `photo`, `video`, and `document` files with `image/*` or `video/*` MIME types.
- Stores download tasks and errors in SQLite through SQLx migrations.
- Downloads in background workers instead of blocking message handling.
- Writes files under `<OUTPUT_PATH>/<USER_ID>/<YEAR>/<MONTH>/`.
- Resolves duplicate filenames with suffixes such as `clip (1).mp4`.
- Records failed attempts in `task_errors` and retries with fixed delays.
- Lets users query only their own tasks.
- Does not proactively notify users when downloads complete or fail.

## Telegram API Modes

Default remote Bot API mode is useful for development and small files:

```bash
teldown --bot-token "$TELOXIDE_TOKEN"
```

Telegram's remote Bot API file download path is treated as limited to 20 MB. For larger videos, run a Local Bot API Server and start `teldown` with Local mode:

```bash
teldown \
  --bot-token "$TELOXIDE_TOKEN" \
  --api-base-url http://127.0.0.1:8081 \
  --local-bot-api \
  --output-path /data/telegram-downloads
```

In Local mode, the bot first tries to copy the local path returned by `getFile`. If that path is not readable by the bot process, it falls back to the configured server's `/file/bot<TOKEN>/<file_path>` endpoint.

## Configuration

```text
--bot-token <TOKEN>               Telegram bot token; also reads TELOXIDE_TOKEN
--database-url <URL>              SQLite URL, default sqlite://teldown.db
--output-path <PATH>              Root output directory, default ./downloads
--api-base-url <URL>              Bot API base URL, default https://api.telegram.org
--local-bot-api                   Enable Local Bot API Server behavior
--concurrency <N>                 Downloader worker count, default 2
--max-retries <N>                 Maximum attempts per task, default 3
```

Logs use `tracing` and can be filtered with `RUST_LOG`:

```bash
RUST_LOG=info teldown --bot-token "$TELOXIDE_TOKEN"
```

## Output Layout

Files are written to:

```text
<OUTPUT_PATH>/<USER_ID>/<YEAR:04>/<MONTH:02>/
```

Example:

```text
downloads/123456789/2026/07/clip.mp4
downloads/123456789/2026/07/clip (1).mp4
```

`USER_ID` is the Telegram numeric ID of the user who sent or forwarded the message to the bot. Username and display name are stored in SQLite only as metadata.

## Commands

```text
/status       Show task counts by status and recent error count
/tasks        Show the latest 10 tasks
/tasks 2      Show page 2 of recent tasks
/task <id>    Show one task with output path, retry count, and latest error
/help         Show available commands
```

## Development

Run migrations and tests through the normal binary/test flow:

```bash
cargo test
cargo clippy --all-targets --all-features -- -D warnings
```
