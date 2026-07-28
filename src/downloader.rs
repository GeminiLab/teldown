use crate::db::{self, RetryPolicy, TaskRecord};
use crate::paths::{plan_output_path, MediaKindForPath};
use anyhow::{anyhow, Context};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use reqwest::Url;
use sqlx::SqlitePool;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use teloxide::prelude::*;
use tokio::io::AsyncWriteExt;
use tokio::time::{sleep, Duration};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct DownloaderConfig {
    pub output_path: PathBuf,
    pub api_base_url: String,
    pub bot_token: String,
    pub local_bot_api: bool,
    pub concurrency: usize,
    pub retry_policy: RetryPolicy,
    pub remote_file_limit_bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramFile {
    pub path: String,
    pub size: Option<i64>,
}

#[async_trait]
pub trait TelegramFileClient: Send + Sync {
    async fn get_file(&self, file_id: &str) -> anyhow::Result<TelegramFile>;
}

#[async_trait]
impl TelegramFileClient for Bot {
    async fn get_file(&self, file_id: &str) -> anyhow::Result<TelegramFile> {
        let file = teloxide::prelude::Requester::get_file(
            self,
            teloxide::types::FileId(file_id.to_string()),
        )
        .await
        .context("Telegram getFile failed")?;
        Ok(TelegramFile {
            path: file.path,
            size: Some(i64::from(file.meta.size)),
        })
    }
}

#[async_trait]
pub trait FileDownloader: Send + Sync {
    fn is_readable_local_file(&self, path: &Path) -> bool;
    async fn copy_local(&self, source: &Path, destination_part: &Path) -> anyhow::Result<()>;
    async fn download_http(&self, url: &str, destination_part: &Path) -> anyhow::Result<()>;
}

#[derive(Debug, Clone)]
pub struct RealFileDownloader {
    client: reqwest::Client,
}

impl Default for RealFileDownloader {
    fn default() -> Self {
        Self {
            client: reqwest::Client::new(),
        }
    }
}

#[async_trait]
impl FileDownloader for RealFileDownloader {
    fn is_readable_local_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    async fn copy_local(&self, source: &Path, destination_part: &Path) -> anyhow::Result<()> {
        tokio::fs::copy(source, destination_part)
            .await
            .with_context(|| {
                format!(
                    "copy local file {} to {}",
                    source.display(),
                    destination_part.display()
                )
            })?;
        Ok(())
    }

    async fn download_http(&self, url: &str, destination_part: &Path) -> anyhow::Result<()> {
        let response = self
            .client
            .get(url)
            .send()
            .await
            .with_context(|| format!("download {url}"))?
            .error_for_status()
            .with_context(|| format!("download status {url}"))?;

        let mut file = tokio::fs::File::create(destination_part)
            .await
            .with_context(|| format!("create {}", destination_part.display()))?;
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            file.write_all(&chunk.context("read HTTP download chunk")?)
                .await
                .context("write HTTP download chunk")?;
        }
        file.flush().await.context("flush HTTP download")?;
        Ok(())
    }
}

pub async fn process_one_task<C, D>(
    pool: &SqlitePool,
    config: &DownloaderConfig,
    telegram: &C,
    downloader: Arc<D>,
) -> anyhow::Result<bool>
where
    C: TelegramFileClient,
    D: FileDownloader,
{
    let now = now_ts();
    let Some(task) = db::claim_next_task(pool, now).await? else {
        return Ok(false);
    };

    process_claimed_task(pool, config, telegram, downloader, task, now).await?;
    Ok(true)
}

pub async fn process_claimed_task<C, D>(
    pool: &SqlitePool,
    config: &DownloaderConfig,
    telegram: &C,
    downloader: Arc<D>,
    task: TaskRecord,
    started_at: i64,
) -> anyhow::Result<()>
where
    C: TelegramFileClient,
    D: FileDownloader,
{
    if !config.local_bot_api
        && task
            .file_size
            .is_some_and(|size| size > config.remote_file_limit_bytes)
    {
        db::record_failure(
            pool,
            task.id,
            "file_too_large_remote_api",
            "file exceeds remote Bot API download limit; enable Local Bot API Server mode",
            config.retry_policy,
            started_at,
        )
        .await?;
        return Ok(());
    }

    tracing::info!(
        task_id = task.id,
        file_id = %task.telegram_file_id,
        media_kind = %task.media_kind,
        "processing download task"
    );
    let result = download_claimed_task(config, telegram, downloader, &task).await;
    match result {
        Ok((output_dir, output_file_name, output_path)) => {
            db::mark_completed(
                pool,
                task.id,
                &output_dir,
                &output_file_name,
                &output_path,
                now_ts(),
            )
            .await?;
            tracing::info!(
                task_id = task.id,
                output_path = %output_path,
                "download task completed"
            );
        }
        Err(error) => {
            let error_kind = classify_error(&error);
            let error_chain = format_error_chain(&error);
            tracing::warn!(
                task_id = task.id,
                error_kind,
                error = %error,
                error_chain = %error_chain,
                "download task failed; recording retry or failure"
            );
            db::record_failure(
                pool,
                task.id,
                error_kind,
                &error_chain,
                config.retry_policy,
                now_ts(),
            )
            .await?;
        }
    }

    Ok(())
}

async fn download_claimed_task<C, D>(
    config: &DownloaderConfig,
    telegram: &C,
    downloader: Arc<D>,
    task: &TaskRecord,
) -> anyhow::Result<(String, String, String)>
where
    C: TelegramFileClient,
    D: FileDownloader,
{
    let created_at = DateTime::<Utc>::from_timestamp(task.created_at, 0)
        .ok_or_else(|| anyhow!("invalid task created_at: {}", task.created_at))?;
    let media_kind = media_kind_for_path(&task.media_kind);
    let output = plan_output_path(
        &config.output_path,
        task.added_by_user_id,
        created_at,
        task.id,
        media_kind,
        task.mime_type.as_deref(),
        task.original_file_name.as_deref(),
    )?;
    let part_path = output.path.with_extension(format!(
        "{}part",
        output
            .path
            .extension()
            .and_then(|value| value.to_str())
            .map(|ext| format!("{ext}."))
            .unwrap_or_default()
    ));

    if config.local_bot_api {
        let mut last_file_path = None;
        for attempt in 0..2 {
            let file = telegram.get_file(&task.telegram_file_id).await?;
            last_file_path = Some(file.path.clone());
            let local_path = PathBuf::from(&file.path);
            if local_path.is_absolute() && downloader.is_readable_local_file(&local_path) {
                tracing::info!(
                    task_id = task.id,
                    file_id = %task.telegram_file_id,
                    source_path = %local_path.display(),
                    "copying Local Bot API file"
                );
                match downloader.copy_local(&local_path, &part_path).await {
                    Ok(()) => {
                        tokio::fs::rename(&part_path, &output.path)
                            .await
                            .with_context(|| {
                                format!(
                                    "rename {} to {}",
                                    part_path.display(),
                                    output.path.display()
                                )
                            })?;
                        tracing::info!(
                            task_id = task.id,
                            output_path = %output.path.display(),
                            "local file copy completed"
                        );
                        return Ok(output_tuple(output));
                    }
                    Err(error) if attempt == 0 && is_not_found_error(&error) => {
                        tracing::warn!(
                            task_id = task.id,
                            source_path = %local_path.display(),
                            "Local Bot API source disappeared during copy; refreshing getFile"
                        );
                        let _ = tokio::fs::remove_file(&part_path).await;
                        continue;
                    }
                    Err(error) => return Err(error),
                }
            }
            break;
        }

        let file_path =
            last_file_path.ok_or_else(|| anyhow!("Telegram getFile returned no path"))?;
        let url = file_url(config, &file_path)?;
        tracing::info!(task_id = task.id, url = %url, "downloading via HTTP fallback");
        downloader.download_http(url.as_str(), &part_path).await?;
        tokio::fs::rename(&part_path, &output.path)
            .await
            .with_context(|| {
                format!(
                    "rename {} to {}",
                    part_path.display(),
                    output.path.display()
                )
            })?;
        return Ok(output_tuple(output));
    }

    let file = telegram.get_file(&task.telegram_file_id).await?;
    let url = file_url(config, &file.path)?;
    tracing::info!(task_id = task.id, url = %url, "downloading via HTTP");
    downloader.download_http(url.as_str(), &part_path).await?;
    tokio::fs::rename(&part_path, &output.path)
        .await
        .with_context(|| {
            format!(
                "rename {} to {}",
                part_path.display(),
                output.path.display()
            )
        })?;
    Ok(output_tuple(output))
}

fn is_not_found_error(error: &anyhow::Error) -> bool {
    error
        .chain()
        .filter_map(|cause| cause.downcast_ref::<io::Error>())
        .any(|error| error.kind() == io::ErrorKind::NotFound)
}

pub fn run_workers<C, D>(
    pool: SqlitePool,
    config: DownloaderConfig,
    telegram: Arc<C>,
    downloader: Arc<D>,
    shutdown: CancellationToken,
) -> Vec<tokio::task::JoinHandle<()>>
where
    C: TelegramFileClient + 'static,
    D: FileDownloader + 'static,
{
    (0..config.concurrency())
        .map(|_| {
            let pool = pool.clone();
            let config = config.clone();
            let telegram = Arc::clone(&telegram);
            let downloader = Arc::clone(&downloader);
            let shutdown = shutdown.clone();
            tokio::spawn(async move {
                loop {
                    if shutdown.is_cancelled() {
                        tracing::info!("downloader worker stopping after cancellation");
                        break;
                    }

                    match process_one_task(
                        &pool,
                        &config,
                        telegram.as_ref(),
                        Arc::clone(&downloader),
                    )
                    .await
                    {
                        Ok(true) => {}
                        Ok(false) => {
                            tokio::select! {
                                _ = shutdown.cancelled() => {
                                    tracing::info!("downloader worker idle sleep cancelled");
                                    break;
                                }
                                _ = sleep(Duration::from_secs(2)) => {}
                            }
                        }
                        Err(error) => {
                            tracing::error!(error = %error, "downloader worker iteration failed");
                            tokio::select! {
                                _ = shutdown.cancelled() => {
                                    tracing::info!("downloader worker error sleep cancelled");
                                    break;
                                }
                                _ = sleep(Duration::from_secs(5)) => {}
                            }
                        }
                    }
                }
            })
        })
        .collect()
}

impl DownloaderConfig {
    fn concurrency(&self) -> usize {
        self.concurrency.max(1)
    }
}

fn media_kind_for_path(value: &str) -> MediaKindForPath {
    match value {
        "photo" => MediaKindForPath::Photo,
        "video" => MediaKindForPath::Video,
        _ => MediaKindForPath::Document,
    }
}

fn output_tuple(output: crate::paths::OutputPlan) -> (String, String, String) {
    (
        output.dir.display().to_string(),
        output.file_name,
        output.path.display().to_string(),
    )
}

fn file_url(config: &DownloaderConfig, file_path: &str) -> anyhow::Result<Url> {
    let base = config.api_base_url.trim_end_matches('/');
    let path = file_path.trim_start_matches('/');
    Url::parse(&format!("{base}/file/bot{}/{path}", config.bot_token)).context("build file URL")
}

fn classify_error(error: &anyhow::Error) -> &'static str {
    let message = error.to_string();
    if is_not_found_error(error) || message.contains("local") || message.contains("copy") {
        "local_file"
    } else if message.contains("database") {
        "database"
    } else if message.contains("create") || message.contains("rename") || message.contains("write")
    {
        "filesystem"
    } else {
        "download_http"
    }
}

fn format_error_chain(error: &anyhow::Error) -> String {
    error
        .chain()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
}

fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use super::classify_error;
    use anyhow::anyhow;
    use std::io;

    #[test]
    fn classifies_missing_local_source_as_local_file() {
        let error: anyhow::Error =
            io::Error::new(io::ErrorKind::NotFound, "source disappeared").into();

        assert_eq!(classify_error(&error), "local_file");
    }

    #[test]
    fn classifies_filesystem_errors() {
        let error = anyhow!("rename /tmp/a to /tmp/b");

        assert_eq!(classify_error(&error), "filesystem");
    }

    #[test]
    fn classifies_http_download_errors() {
        let error = anyhow!("http failed");

        assert_eq!(classify_error(&error), "download_http");
    }
}
