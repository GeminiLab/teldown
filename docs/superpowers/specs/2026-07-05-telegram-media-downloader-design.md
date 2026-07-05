# Telegram Media Downloader Bot Design

Date: 2026-07-05

## Purpose

Build a Rust Telegram bot that downloads image and video media from messages users send or forward to the bot. The bot records each download as a SQLite-backed task, stores output files under a configurable directory, lets users query their own task progress, and records errors with retry scheduling. Download completion does not trigger proactive user notifications.

## Scope

The first version supports these media inputs:

- Telegram `photo`, selecting the largest available size.
- Telegram `video`.
- Telegram `document` when its MIME type is `image/*` or `video/*`.

Each media item becomes one task. Telegram media groups are not merged into a batch task; each message creates an independent task and stores the shared `media_group_id` when present.

The bot officially supports Local Bot API Server deployments for files larger than the remote Bot API download limit. Remote Bot API mode remains supported for small-file development and deployment.

## Chosen Approach

Use one Rust binary containing the Telegram bot, SQLite data access, and a background downloader worker pool.

This keeps deployment simple while still separating responsibilities in code. The bot handler receives updates, extracts media, writes tasks, and replies with a brief summary. Downloader workers run asynchronously in the same process, claim queued tasks from SQLite, download files, and update task state.

Alternatives considered:

- Separate bot and downloader processes. This improves operational isolation but adds another binary, deployment unit, and coordination surface before the project needs it.
- Local Bot API Server only. This simplifies large-file handling but makes local development and small-file usage unnecessarily heavy.

## Architecture

The project is organized around small modules with explicit responsibilities:

- `config`: CLI and environment configuration, including bot token, SQLite URL, output path, Bot API base URL, Local Bot API mode, download concurrency, and retry settings.
- `bot`: Teloxide dispatcher setup, message handling, command routing, and user-facing replies.
- `media`: Conversion from Telegram messages into internal `MediaCandidate` values.
- `db`: SQLx-backed SQLite migrations and repository-style functions for tasks, task errors, and status queries.
- `downloader`: Background worker loop, task claiming, Telegram file lookup, download/copy execution, retry scheduling, and completion updates.
- `paths`: Output directory creation, filename sanitization, fallback names, and duplicate filename resolution.
- `commands`: Formatting and behavior for `/status`, `/tasks`, `/task <id>`, and `/help`.

The data flow is:

1. Telegram update arrives.
2. The bot extracts supported media candidates.
3. The bot inserts one task per candidate.
4. The bot replies with a short task summary.
5. Downloader workers claim queued or due retry tasks.
6. The downloader writes the file to its final output location.
7. The downloader updates SQLite with completion or retry/failure information.

## Configuration

The binary uses `clap` for command-line parsing. Environment variables may provide sensitive or common configuration.

Recommended CLI shape:

```text
teldown \
  --bot-token <TOKEN> \
  --database-url sqlite://teldown.db \
  --output-path ./downloads \
  --api-base-url https://api.telegram.org \
  --local-bot-api false \
  --concurrency 2 \
  --max-retries 3
```

Configuration fields:

- `--bot-token`: Telegram bot token. Also read from `TELOXIDE_TOKEN` or `BOT_TOKEN`.
- `--database-url`: SQLite database URL. Defaults to `sqlite://teldown.db`.
- `--output-path`: Root download directory. Defaults to `./downloads`.
- `--api-base-url`: Telegram Bot API base URL. Defaults to `https://api.telegram.org`; Local Bot API Server deployments can use values such as `http://127.0.0.1:8081`.
- `--local-bot-api`: Enables Local Bot API behavior. This permits large files and prioritizes reading local paths returned by `getFile`.
- `--concurrency`: Number of concurrent downloader workers. Defaults to `2`.
- `--max-retries`: Maximum retry attempts. Defaults to `3`.

Retry delays are fixed in the first version: 60 seconds, 300 seconds, and 1800 seconds.

Logging uses `tracing`, with filtering controlled by `RUST_LOG`.

## Database

SQLite access uses `sqlx` with a shared `SqlitePool`. Schema migrations live in `migrations/` and run during startup.

### `tasks`

One row represents one media download task.

Important fields:

- `id`: Internal task ID.
- `added_by_user_id`: Telegram numeric ID of the user who added the task.
- `added_by_username`: Username at task creation time, nullable.
- `added_by_display_name`: Display name at task creation time.
- `chat_id`: Chat where the message was received.
- `message_id`: Source message ID.
- `media_group_id`: Telegram media group ID, nullable.
- `forward_origin_type`: Optional forwarded-origin type when Telegram exposes it.
- `forward_origin_id`: Optional forwarded-origin user or chat ID when available.
- `forward_origin_name`: Optional forwarded-origin display name when available.
- `telegram_file_id`: File ID used to call `getFile`.
- `telegram_file_unique_id`: Stable Telegram file unique ID for identification, not downloading.
- `media_kind`: `photo`, `video`, or `document`.
- `mime_type`: MIME type when Telegram provides one.
- `original_file_name`: Telegram-provided filename when available.
- `file_size`: Telegram-provided file size when available.
- `status`: `queued`, `downloading`, `completed`, `retry_pending`, or `failed`.
- `output_dir`: Chosen output directory.
- `output_file_name`: Chosen final filename.
- `output_path`: Full final output path, nullable until assigned.
- `downloaded_bytes`: Best-effort progress marker.
- `retry_count`: Number of failed download attempts.
- `next_retry_at`: Scheduled retry time, nullable.
- `created_at`: Task creation time.
- `started_at`: Most recent download start time, nullable.
- `completed_at`: Completion time, nullable.
- `updated_at`: Last update time.

Task ownership and query authorization use `added_by_user_id`. Forwarded-origin fields are metadata only.

### `task_errors`

Each failed attempt writes one row.

Fields:

- `id`: Error log ID.
- `task_id`: Related task.
- `attempt`: Attempt number.
- `error_kind`: Machine-readable error category.
- `error_message`: Human-readable error summary.
- `created_at`: Error time.

### Task Status

Valid statuses:

```text
queued
downloading
completed
retry_pending
failed
```

Startup recovery:

- `queued` remains eligible for download.
- `retry_pending` becomes eligible when `next_retry_at` is due.
- `downloading` from a previous process is returned to `queued` or `retry_pending` so it cannot remain stuck forever.
- `completed` and `failed` are not automatically retried.

## Download Behavior

Downloader workers claim tasks with an atomic database update from `queued` or due `retry_pending` to `downloading`. This prevents multiple workers in the same process from downloading the same task.

For each claimed task:

1. Call `getFile` using `telegram_file_id`.
2. Resolve a target directory of `<OUTPUT_PATH>/<ADDED_BY_USER_ID>/<YEAR:04>/<MONTH:02>/`.
3. Choose a final filename.
4. Download or copy to a `.part` file.
5. Atomically rename the `.part` file to the final path.
6. Mark the task `completed`.

Download source selection:

- In Local Bot API mode, if `getFile.file_path` is an absolute local path and is readable by the bot process, copy from that path.
- In Local Bot API mode, if the local path is not readable or the server returns a relative path, fall back to HTTP download from the configured Bot API server's `/file/bot<TOKEN>/<file_path>` endpoint.
- In remote Bot API mode, download through Telegram's remote file endpoint. If Telegram reports a size above the remote API download limit, fail the task immediately with `file_too_large_remote_api`.

The default remote API file size limit is treated as 20 MB for design and validation. Large files require Local Bot API Server mode.

## Output Paths and Filenames

The output directory format is:

```text
<OUTPUT_PATH>/<ADDED_BY_USER_ID>/<YEAR:04>/<MONTH:02>/
```

`<ADDED_BY_USER_ID>` is the Telegram numeric ID of the user who sent or forwarded the message to the bot.

Filename selection:

- Prefer Telegram's original filename when present.
- If no original filename exists, generate a stable readable fallback such as `photo_<task_id>.jpg` or `video_<task_id>.mp4`.
- Infer extensions from MIME type or media kind when needed.
- Sanitize path separators and problematic filename characters.
- If the final filename already exists, append suffixes in the form ` (1)`, ` (2)`, and so on before the extension.

## Resume and Retry

Reliable retry is required. True HTTP resume is best-effort.

Retry policy:

- Default maximum attempts: 3.
- Delays: 1 minute, 5 minutes, 30 minutes.
- Each failed attempt writes a `task_errors` row and increments `retry_count`.
- If more attempts remain, the task becomes `retry_pending` with `next_retry_at`.
- When retries are exhausted, the task becomes `failed`.
- Configuration errors such as remote-mode oversized files fail immediately without wasting retry attempts.

Resume behavior:

- HTTP downloads write to a `.part` file and update `downloaded_bytes` when practical.
- If the server supports HTTP Range requests, a retry may resume from the `.part` size.
- If Range is unsupported or probing fails, the downloader restarts the file from byte 0.
- Local file copying does not support partial resume in the first version; failed copies retry from the beginning.

## Bot Interaction

For supported media messages, the bot inserts tasks and replies with a short summary. Example:

```text
已添加 1 个下载任务

任务 #42
类型: video
文件名: example.mp4
大小: 128.4 MB
状态: queued
```

For unsupported messages:

- In private chats, reply with a brief unsupported-message note.
- In group chats, stay silent to avoid noise.

The bot does not proactively notify users when downloads complete or fail. Users query state with commands.

Commands:

- `/status`: Show task statistics for the requesting user, including counts by status and recent error count.
- `/tasks`: Show the requesting user's recent tasks, defaulting to the latest 10.
- `/tasks <page>`: Show another page of the requesting user's tasks.
- `/task <id>`: Show details for one task, including status, filename, size, output path, retry count, and the latest error. The task must belong to the requesting user.
- `/help`: Show available commands.

## Error Categories

Errors written to `task_errors.error_kind` use these categories:

- `telegram_api`: `getFile` or other Telegram API calls failed.
- `file_too_large_remote_api`: Remote Bot API mode cannot download the file size.
- `download_http`: HTTP file download failed, returned an unexpected status, or failed Range handling.
- `local_file`: Local Bot API path was unreadable or local copy failed.
- `filesystem`: Directory creation, `.part` writing, atomic rename, or filename handling failed.
- `database`: Database update or error logging failed.
- `unsupported_media`: Only used for debug logging when a message is ignored before task creation.

## Startup and Shutdown

Startup sequence:

1. Parse configuration.
2. Initialize tracing.
3. Ensure the output root exists.
4. Create the `SqlitePool`.
5. Run `sqlx` migrations.
6. Recover stale `downloading` tasks.
7. Start downloader workers.
8. Start the teloxide dispatcher.

Shutdown sequence:

- On Ctrl-C, stop accepting new work where practical.
- In-flight downloads may be interrupted.
- On the next startup, stale `downloading` tasks are recovered through the normal startup rule.

## Testing Strategy

The first implementation should include focused tests around the risky boundaries:

- `media`: extraction of `photo`, `video`, and image/video `document`; rejection of unsupported documents; largest-photo selection; media group capture.
- `paths`: directory format, filename sanitization, fallback names, duplicate suffixing, and extension inference.
- `db`: migrations, task creation, state transitions, user-scoped queries, stale downloading recovery, and error log insertion.
- `downloader`: task claiming, retry scheduling, immediate oversized-file failure in remote mode, Local path preference, HTTP fallback, and completion updates. External Telegram calls should be hidden behind traits or small interfaces for testability.
- `commands`: `/status`, `/tasks`, `/task <id>`, pagination, formatting, and ownership filtering.

Real Telegram downloads are optional integration tests because they require live credentials and network access.

## Acceptance Criteria

The first version is complete when:

- The bot starts from CLI configuration.
- SQLite migrations run automatically.
- Users can send or forward `photo`, `video`, and image/video `document` messages.
- Each supported media item creates a task and receives a short summary reply.
- Downloader workers write files to `<OUTPUT_PATH>/<USER_ID>/<YEAR>/<MONTH>/`.
- Duplicate filenames are resolved without overwriting existing files.
- `/status`, `/tasks`, and `/task <id>` work and only show the requesting user's tasks.
- Failures are recorded in `task_errors`.
- Retry scheduling works with the fixed retry policy.
- Local Bot API Server mode is supported for large files, with local path copy preferred and HTTP fallback available.
- Remote Bot API mode fails oversized files with a clear recorded error.
