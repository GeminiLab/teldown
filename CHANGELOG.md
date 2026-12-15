# Changelog

## 0.2.0

### Added

- Configure download ownership with `--output-uid` / `TELDOWN_OUTPUT_UID` and `--output-gid` / `TELDOWN_OUTPUT_GID` on Unix. Each setting is optional; command-line arguments take precedence over environment variables.
- Apply ownership to newly created output directories and to downloaded files before their final rename. Ownership failures follow the normal retry policy.
- Pass the ownership environment variables to the bot through Compose.
- Run tests, Clippy, and formatting checks in GitHub Actions on branch pushes, pull requests, or manual dispatch, using stable Rust, four parallel Cargo build jobs, and build caches.

### Changed

- Build the Bot API image with four parallel CMake jobs. Its upstream version remains 10.5 with the existing pinned source revisions.

### Upgrading from 0.1.0

- No database schema changes are required. Unset ownership options preserve the previous behavior.
- To configure download ownership, use the updated `compose.yaml` and a `.env` file next to it, replacing these IDs with the desired host UID and GID:

  ```dotenv
  TELDOWN_OUTPUT_UID=1000
  TELDOWN_OUTPUT_GID=1000
  ```

- Existing directories and completed files retain their ownership. The bot's process identity, SQLite data, and Bot API cache ownership are unchanged. Assigning arbitrary IDs requires root or appropriate permissions such as `CAP_CHOWN` on Linux.
- The release workflow publishes both images for `linux/amd64` with matching tags `v0.2.0` and `latest`. To pin this release, set the images in `compose.yaml` to:

  ```yaml
  services:
    bot:
      image: ghcr.io/geminilab/teldown-bot:v0.2.0
    bot-api:
      image: ghcr.io/geminilab/teldown-bot-api:v0.2.0
  ```
