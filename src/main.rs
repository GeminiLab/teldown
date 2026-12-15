use clap::Parser;
use std::sync::Arc;
use teldown::config::AppConfigArgs;
use teldown::db::{init_pool, recover_stale_downloading, run_migrations, RetryPolicy};
use teldown::downloader::{run_workers, DownloaderConfig, RealFileDownloader};
use teldown::ownership::OutputOwnership;
use teldown::shutdown::{run_bot_api_shutdown_action, wait_for_shutdown_signal};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = AppConfigArgs::parse().finalize().await?;
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    tracing::info!(
        api_base_url = %config.api_base_url,
        local_bot_api = config.local_bot_api,
        concurrency = config.concurrency,
        max_retries = config.max_retries,
        retry_initial_seconds = config.retry_initial_seconds,
        retry_max_seconds = config.retry_max_seconds,
        shutdown_action = ?config.shutdown_bot_api_action,
        output_uid = ?config.output_uid,
        output_gid = ?config.output_gid,
        "starting teldown"
    );

    let output_ownership = OutputOwnership {
        uid: config.output_uid,
        gid: config.output_gid,
    };
    output_ownership.create_dir_all(&config.output_path)?;
    let pool = init_pool(&config.database_url).await?;
    run_migrations(&pool).await?;
    recover_stale_downloading(&pool, chrono::Utc::now().timestamp()).await?;

    let bot = teldown::bot::build_bot(&config.bot_token, &config.api_base_url)?;
    let downloader_config = DownloaderConfig {
        output_path: config.output_path.clone(),
        output_ownership,
        api_base_url: config.api_base_url.clone(),
        bot_token: config.bot_token.clone(),
        local_bot_api: config.local_bot_api,
        concurrency: config.concurrency,
        retry_policy: RetryPolicy {
            max_retries: config.max_retries,
            initial_delay_seconds: config.retry_initial_seconds,
            max_delay_seconds: config.retry_max_seconds,
        },
        remote_file_limit_bytes: 20 * 1024 * 1024,
    };

    let shutdown = CancellationToken::new();
    let signal_shutdown = shutdown.clone();
    let signal_task = tokio::spawn(async move {
        if let Err(error) = wait_for_shutdown_signal().await {
            tracing::error!(error = %error, "shutdown signal listener failed");
        }
        signal_shutdown.cancel();
    });

    let _workers = run_workers(
        pool.clone(),
        downloader_config,
        Arc::new(bot.clone()),
        Arc::new(RealFileDownloader::default()),
        shutdown.clone(),
    );

    teldown::bot::run_bot(bot.clone(), pool, shutdown.clone()).await;
    shutdown.cancel();
    signal_task.abort();

    for worker in _workers {
        if let Err(error) = worker.await {
            tracing::error!(error = %error, "downloader worker join failed");
        }
    }

    run_bot_api_shutdown_action(&bot, config.shutdown_bot_api_action).await?;
    Ok(())
}
