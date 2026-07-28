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
TELOXIDE_TOKEN="$(cat .secrets/.bot_key)" teldown
```

Telegram's remote Bot API file download path is treated as limited to 20 MB. For larger videos, run a Local Bot API Server and start `teldown` with Local mode:

```bash
teldown \
  --bot-token-file .secrets/.bot_key \
  --api-base-url http://127.0.0.1:8081 \
  --local-bot-api \
  --output-path /data/telegram-downloads \
  --shutdown-bot-api-action close
```

In Local mode, the bot first tries to copy the absolute local path returned by `getFile`. If that path is not readable by the bot process, it falls back to the configured server's `/file/bot<TOKEN>/<file_path>` endpoint. If a readable local path disappears during copy because TDLib's storage optimizer cleaned it, the bot calls `getFile` once more and retries the local copy.

The Local Bot API Server owns its `--dir` and `--temp-dir` contents. Do not move or delete files returned by `getFile`; the bot only copies them. TDLib enables a background storage optimizer in Bot API Server mode, so cache files can be removed later based on TDLib's size/count/time thresholds. Treat the cache as transient and keep teldown's output directory separate.

Shutdown behavior is explicit:

```text
--shutdown-bot-api-action close   Call Bot API close on process shutdown; recommended default
--shutdown-bot-api-action logout  Call Bot API logOut; use for migration or intentional local state cleanup
--shutdown-bot-api-action none    Do not call a Bot API shutdown method
```

`logOut` can remove the bot's local Bot API Server state. Use `close` for ordinary restarts.

## Configuration

```text
--bot-token <TOKEN>               Telegram bot token; also reads TELOXIDE_TOKEN
--bot-token-file <PATH>           Read Telegram bot token from a file
--database-url <URL>              SQLite URL, default sqlite://teldown.db
--output-path <PATH>              Root output directory, default ./downloads
--api-base-url <URL>              Bot API base URL, default https://api.telegram.org
--local-bot-api                   Enable Local Bot API Server behavior
--concurrency <N>                 Downloader worker count, default 2
--max-retries <N>                 Maximum attempts per task, default 3
--shutdown-bot-api-action <MODE>  none, close, or logout; default close
```

Logs use `tracing` and can be filtered with `RUST_LOG`:

```bash
RUST_LOG=info teldown --bot-token "$TELOXIDE_TOKEN"
```

Prefer `--bot-token-file` or `TELOXIDE_TOKEN` over putting the token in command-line arguments. Passing `--bot-token "$(cat .secrets/.bot_key)"` avoids shell history in many shells but still exposes the token in process argv.

## Docker Compose

The repository includes a two-container Local Bot API deployment:

```bash
docker compose up --build
```

Expected secret files:

```text
.secrets/.bot_key
.secrets/.api_id
.secrets/.api_hash
```

`compose.yaml` runs:

- `bot-api`: Telegram Bot API Server with `--local`, `--dir=/var/lib/telegram-bot-api`, and `--temp-dir=/var/tmp/telegram-bot-api`.
- `bot`: teldown pointed at `http://bot-api:8081`.

The Bot API Server data and temp volumes are mounted into the bot container at the same absolute paths and as read-only. This lets teldown copy absolute `getFile` paths without being able to mutate TDLib-owned cache files. teldown writes SQLite data under `./data/db` and completed downloads under `./data/downloads`.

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
