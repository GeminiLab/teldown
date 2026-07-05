use clap::Parser;
use std::sync::Arc;
use teldown::config::AppConfig;
use teldown::db::{init_pool, recover_stale_downloading, run_migrations};
use teldown::downloader::{run_workers, DownloaderConfig, RealFileDownloader};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = AppConfig::parse();
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    tokio::fs::create_dir_all(&config.output_path).await?;
    let pool = init_pool(&config.database_url).await?;
    run_migrations(&pool).await?;
    recover_stale_downloading(&pool, chrono::Utc::now().timestamp()).await?;

    let bot = teldown::bot::build_bot(&config.bot_token, &config.api_base_url)?;
    let downloader_config = DownloaderConfig {
        output_path: config.output_path.clone(),
        api_base_url: config.api_base_url.clone(),
        bot_token: config.bot_token.clone(),
        local_bot_api: config.local_bot_api,
        concurrency: config.concurrency,
        max_retries: config.max_retries,
        retry_delays_seconds: AppConfig::RETRY_DELAYS_SECONDS.to_vec(),
        remote_file_limit_bytes: 20 * 1024 * 1024,
    };

    let _workers = run_workers(
        pool.clone(),
        downloader_config,
        Arc::new(bot.clone()),
        Arc::new(RealFileDownloader::default()),
    );

    teldown::bot::run_bot(bot, pool).await;
    Ok(())
}
