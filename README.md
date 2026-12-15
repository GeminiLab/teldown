# teldown

> [!CAUTION]
> This project is 100% AI-generated, no guarantees are made about its quality or correctness.

Rust Telegram bot for downloading images and videos from messages users send or forward to the bot.

## Features

- Supports Telegram `photo`, `video`, and `document` files with `image/*` or `video/*` MIME types.
- Stores download tasks and errors in SQLite through SQLx migrations.
- Downloads in background workers instead of blocking message handling.
- Writes files under `<OUTPUT_PATH>/<USER_ID>/<YEAR>/<MONTH>/`.
- Resolves duplicate filenames with suffixes such as `clip (1).mp4`.
- Records each failed attempt in `task_errors` and retries with configurable exponential backoff.
- Lets users query only their own tasks.
- Queues supported media without sending an acknowledgement; it does not proactively notify users when downloads complete or fail.

## Telegram API Modes

Default remote Bot API mode is useful for development and small files. In remote mode, tasks with a known file size larger than 20 MiB fail without retrying.

```bash
TELOXIDE_TOKEN="$(cat .secrets/.bot_key)" teldown
```

For larger videos, run a Local Bot API Server and start `teldown` with Local mode:

```bash
teldown \
  --bot-token-file .secrets/.bot_key \
  --api-base-url http://127.0.0.1:8081 \
  --local-bot-api \
  --output-path /data/telegram-downloads \
  --shutdown-bot-api-action close
```

In Local mode, the bot tries to copy the path returned by `getFile` when it is absolute and `is_file()` succeeds. If the path is relative or that check fails, it falls back to the configured server's `/file/bot<TOKEN>/<file_path>` endpoint. The check identifies a regular file but does not verify read permissions.

If the first copy attempt fails with `NotFound` (for example, because TDLib's storage optimizer removed the source), the bot calls `getFile` once more and repeats the source selection above. Any other copy failure, including a repeated `NotFound` or a permission error, is recorded and handled by the normal task retry policy.

The Local Bot API Server owns its `--dir` and `--temp-dir` contents. Do not move or delete files returned by `getFile`; the bot only copies them. TDLib enables a background storage optimizer in Bot API Server mode, so cache files can be removed later. Treat the cache as transient and keep teldown's output directory separate.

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
--output-uid <UID>                Owner UID for new output directories and files; also reads TELDOWN_OUTPUT_UID
--output-gid <GID>                Owner GID for new output directories and files; also reads TELDOWN_OUTPUT_GID
--api-base-url <URL>              Bot API base URL, default https://api.telegram.org
--local-bot-api                   Enable Local Bot API Server behavior
--concurrency <N>                 Downloader worker count, default 2
--max-retries <N>                 Automatic retries after the initial attempt, default 12
--retry-initial-seconds <N>       Initial retry delay in seconds, clamped to at least 0; default 60
--retry-max-seconds <N>           Retry delay cap, raised to at least the initial delay; default 3600
--shutdown-bot-api-action <MODE>  none, close, or logout; default close
```

Retry delays double after each failed attempt. The effective initial delay is `max(0, --retry-initial-seconds)`, and the effective cap is `max(initial delay, --retry-max-seconds)`. For example, an initial delay of 120 seconds and a configured cap of 60 seconds produce a delay of 120 seconds for every retry. With the defaults, delays are 60, 120, 240 seconds, and so on up to one hour. `--max-retries 12` allows up to twelve retries after the initial attempt. `/retry <id>` manually requeues one of your failed tasks and resets its retry count; its previous error records are kept.

The bot token can come from `--bot-token`, `TELOXIDE_TOKEN`, or `--bot-token-file`; a non-empty CLI/environment token takes precedence over the token file. Prefer the token file or environment variable to avoid exposing the token in process arguments.

On Unix, `--output-uid` and `--output-gid` set numeric ownership for newly created output directories and downloaded files. Each option is independent, CLI values override the corresponding environment variable, and an unset option preserves the filesystem's default ownership. IDs must be between 0 and 4294967294. For example:

```bash
teldown --bot-token-file .secrets/.bot_key --output-uid 1000 --output-gid 1000
```

Ownership is set on each `.part` file after downloading or copying and before renaming it to the final filename. An ownership error follows the normal task retry policy. Existing directories and completed files keep their ownership; the bot does not scan or recursively chown historical downloads. These options do not change the bot's process identity, SQLite ownership, or Bot API cache ownership, and do not configure permission modes. The bot needs permission to assign the requested IDs, typically root or `CAP_CHOWN` on Linux; ownership options are rejected on non-Unix platforms.

Logs use `tracing` and can be filtered with `RUST_LOG`:

```bash
RUST_LOG=info teldown --bot-token "$TELOXIDE_TOKEN"
```

## Docker Compose

The default Compose configuration pulls the public GHCR images tagged `latest`:

```bash
docker compose pull
docker compose up -d
```

For local development, layer `compose.dev.yaml` over the default file to build both images from the checked-out source:

```bash
docker compose -f compose.yaml -f compose.dev.yaml up --build
```

Provide these files before starting Compose:

```text
.secrets/.bot_key
.secrets/.api_id
.secrets/.api_hash
```

`bot-api` runs Telegram's Bot API Server in local mode. `bot` connects to `http://bot-api:8081`, reads the bot token from the Compose secret, stores SQLite data in `./data/db`, and writes completed downloads to `./data/downloads`. The Bot API data and temporary volumes are mounted read-only in the bot container at the same absolute paths used by the server, so teldown can copy files returned by `getFile` without changing the server-owned cache.

To assign new downloads to a host user and group, put their numeric IDs in a `.env` file next to `compose.yaml`, or export these variables in the shell before invoking Compose:

```dotenv
TELDOWN_OUTPUT_UID=1000
TELDOWN_OUTPUT_GID=1000
```

Compose passes these optional variables to `bot`; omit either variable to preserve its default ownership. The container continues to run with its existing identity so its database and Local Bot API access are preserved.

The workflow publishes when a `vMAJOR.MINOR.PATCH` tag with a lowercase ASCII `v` prefix is pushed. Both images receive that version tag (for example, `v0.2.0`) and `latest`. To pin a release instead of tracking `latest`, change the image tags in `compose.yaml` to the desired version. The Bot API source version and pinned source revisions are recorded in `docker/bot-api/version.env`. See [CHANGELOG.md](CHANGELOG.md) for release notes and upgrade guidance.

On the first successful publish, set both GHCR packages to Public in their package settings before pulling them without authentication.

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
/status       Show your task counts by status and total recorded errors
/tasks        Show your latest tasks, eight per page, with inline task and page buttons
/tasks 2      Show page 2 (pages are ordered newest first)
/task <id>    Show one of your tasks, including output path and latest error
/retry <id>   Retry one of your failed tasks
/help         Show available commands
/start        Show the help text
```

The `/tasks` page includes up to eight numbered task buttons and a navigation row for moving one or ten pages, or opening larger backward/forward jumps. Selecting a task opens its details; the detail buttons refresh it, return to its `/tasks` page, and offer retry when the task has failed. Task lists, details, and retries are scoped to the user who added the task.

The bot replies to unsupported media in private chats, but stays quiet about unsupported messages in groups. Successfully queued media messages receive no acknowledgement.

## Development

Run tests and lint checks with:

```bash
cargo +stable test --locked --all-features
cargo +stable clippy --locked --all-targets --all-features -- -D warnings
cargo +stable fmt --all -- --check
```

GitHub CI runs these checks in parallel on stable Rust for branch pushes and pull requests, and can also be triggered manually. Cargo builds use four parallel jobs, with separate dependency and build caches for tests and Clippy.
