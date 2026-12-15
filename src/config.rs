use clap::Parser;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ShutdownBotApiAction {
    None,
    Close,
    Logout,
}

#[derive(Debug, Clone, Parser)]
#[command(name = "teldown", version, about = "Telegram media downloader bot")]
pub struct AppConfigArgs {
    #[arg(long, env = "TELOXIDE_TOKEN", hide_env_values = true)]
    pub bot_token: Option<String>,

    #[arg(long, hide_env_values = true)]
    pub bot_token_file: Option<PathBuf>,

    #[arg(long, default_value = "sqlite://teldown.db")]
    pub database_url: String,

    #[arg(long, default_value = "./downloads")]
    pub output_path: PathBuf,

    /// Numeric owner UID for new output directories and downloaded files.
    #[arg(long, env = "TELDOWN_OUTPUT_UID", value_parser = parse_output_id)]
    pub output_uid: Option<u32>,

    /// Numeric owner GID for new output directories and downloaded files.
    #[arg(long, env = "TELDOWN_OUTPUT_GID", value_parser = parse_output_id)]
    pub output_gid: Option<u32>,

    #[arg(long, default_value = "https://api.telegram.org")]
    pub api_base_url: String,

    #[arg(long, default_value_t = false)]
    pub local_bot_api: bool,

    #[arg(long, default_value_t = 2)]
    pub concurrency: usize,

    #[arg(long, default_value_t = 12)]
    pub max_retries: u32,

    #[arg(long, default_value_t = 60)]
    pub retry_initial_seconds: i64,

    #[arg(long, default_value_t = 3600)]
    pub retry_max_seconds: i64,

    #[arg(long, value_enum, default_value_t = ShutdownBotApiAction::Close)]
    pub shutdown_bot_api_action: ShutdownBotApiAction,
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub bot_token: String,
    pub bot_token_file: Option<PathBuf>,

    pub database_url: String,
    pub output_path: PathBuf,
    pub output_uid: Option<u32>,
    pub output_gid: Option<u32>,
    pub api_base_url: String,
    pub local_bot_api: bool,
    pub concurrency: usize,
    pub max_retries: u32,
    pub retry_initial_seconds: i64,
    pub retry_max_seconds: i64,
    pub shutdown_bot_api_action: ShutdownBotApiAction,
}

impl AppConfigArgs {
    pub async fn finalize(self) -> anyhow::Result<AppConfig> {
        #[cfg(not(unix))]
        if self.output_uid.is_some() || self.output_gid.is_some() {
            anyhow::bail!("output UID/GID ownership is only supported on Unix");
        }

        let bot_token = match (self.bot_token, self.bot_token_file.as_ref()) {
            (Some(token), _) if !token.trim().is_empty() => token,
            (_, Some(path)) => tokio::fs::read_to_string(path)
                .await
                .map(|value| value.trim().to_string())
                .map_err(|error| {
                    anyhow::anyhow!("failed to read bot token file {}: {error}", path.display())
                })?,
            _ => anyhow::bail!(
                "missing bot token; pass --bot-token, TELOXIDE_TOKEN, or --bot-token-file"
            ),
        };

        if bot_token.is_empty() {
            anyhow::bail!("bot token is empty");
        }

        Ok(AppConfig {
            bot_token,
            bot_token_file: self.bot_token_file,
            database_url: self.database_url,
            output_path: self.output_path,
            output_uid: self.output_uid,
            output_gid: self.output_gid,
            api_base_url: self.api_base_url,
            local_bot_api: self.local_bot_api,
            concurrency: self.concurrency,
            max_retries: self.max_retries,
            retry_initial_seconds: self.retry_initial_seconds,
            retry_max_seconds: self.retry_max_seconds,
            shutdown_bot_api_action: self.shutdown_bot_api_action,
        })
    }
}

fn parse_output_id(value: &str) -> Result<u32, String> {
    match value.parse::<u32>() {
        Ok(id) if id != u32::MAX => Ok(id),
        _ => Err("expected a numeric ID between 0 and 4294967294".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::{AppConfigArgs, ShutdownBotApiAction};
    use clap::Parser;
    use std::path::PathBuf;

    #[test]
    fn parses_cli_defaults() {
        let cfg = AppConfigArgs::parse_from(["teldown", "--bot-token", "123:abc"]);
        assert_eq!(cfg.bot_token.as_deref(), Some("123:abc"));
        assert_eq!(cfg.database_url, "sqlite://teldown.db");
        assert_eq!(cfg.output_path, PathBuf::from("./downloads"));
        assert_eq!(cfg.api_base_url, "https://api.telegram.org");
        assert!(!cfg.local_bot_api);
        assert_eq!(cfg.concurrency, 2);
        assert_eq!(cfg.max_retries, 12);
        assert_eq!(cfg.retry_initial_seconds, 60);
        assert_eq!(cfg.retry_max_seconds, 3600);
        assert_eq!(cfg.shutdown_bot_api_action, ShutdownBotApiAction::Close);
    }

    #[test]
    fn parses_local_mode_options() {
        let cfg = AppConfigArgs::parse_from([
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
            "--retry-initial-seconds",
            "30",
            "--retry-max-seconds",
            "600",
            "--shutdown-bot-api-action",
            "logout",
        ]);
        assert_eq!(cfg.database_url, "sqlite://custom.db");
        assert_eq!(cfg.output_path, PathBuf::from("/data/out"));
        assert_eq!(cfg.api_base_url, "http://127.0.0.1:8081");
        assert!(cfg.local_bot_api);
        assert_eq!(cfg.concurrency, 4);
        assert_eq!(cfg.max_retries, 5);
        assert_eq!(cfg.retry_initial_seconds, 30);
        assert_eq!(cfg.retry_max_seconds, 600);
        assert_eq!(cfg.shutdown_bot_api_action, ShutdownBotApiAction::Logout);
    }

    #[tokio::test]
    async fn reads_bot_token_from_file() {
        let dir = tempfile::tempdir().unwrap();
        let token_path = dir.path().join("bot-token");
        tokio::fs::write(&token_path, "123:file-token\n")
            .await
            .unwrap();

        let cfg = AppConfigArgs::parse_from([
            "teldown",
            "--bot-token-file",
            token_path.to_str().unwrap(),
        ])
        .finalize()
        .await
        .unwrap();

        assert_eq!(cfg.bot_token, "123:file-token");
    }

    #[tokio::test]
    async fn explicit_bot_token_overrides_token_file() {
        let dir = tempfile::tempdir().unwrap();
        let token_path = dir.path().join("bot-token");
        tokio::fs::write(&token_path, "123:file-token\n")
            .await
            .unwrap();

        let cfg = AppConfigArgs::parse_from([
            "teldown",
            "--bot-token",
            "123:cli-token",
            "--bot-token-file",
            token_path.to_str().unwrap(),
        ])
        .finalize()
        .await
        .unwrap();

        assert_eq!(cfg.bot_token, "123:cli-token");
    }

    #[test]
    fn parses_shutdown_action_none() {
        let cfg = AppConfigArgs::parse_from([
            "teldown",
            "--bot-token",
            "123:abc",
            "--shutdown-bot-api-action",
            "none",
        ]);

        assert_eq!(cfg.shutdown_bot_api_action, ShutdownBotApiAction::None);
    }
}
