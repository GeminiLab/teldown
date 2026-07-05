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
