use crate::db::{self, TaskRecord};
use crate::paths::{plan_output_path, MediaKindForPath};
use anyhow::{anyhow, Context};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use reqwest::Url;
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use teloxide::prelude::*;
use tokio::io::AsyncWriteExt;
use tokio::time::{sleep, Duration};

#[derive(Debug, Clone)]
pub struct DownloaderConfig {
    pub output_path: PathBuf,
    pub api_base_url: String,
    pub bot_token: String,
    pub local_bot_api: bool,
    pub concurrency: usize,
    pub max_retries: u32,
    pub retry_delays_seconds: Vec<i64>,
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
            config.max_retries,
            &config.retry_delays_seconds,
            started_at,
        )
        .await?;
        return Ok(());
    }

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
        }
        Err(error) => {
            db::record_failure(
                pool,
                task.id,
                classify_error(&error),
                &error.to_string(),
                config.max_retries,
                &config.retry_delays_seconds,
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
    let file = telegram.get_file(&task.telegram_file_id).await?;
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
        let local_path = PathBuf::from(&file.path);
        if local_path.is_absolute() && downloader.is_readable_local_file(&local_path) {
            downloader.copy_local(&local_path, &part_path).await?;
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
    }

    let url = file_url(config, &file.path)?;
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

pub fn run_workers<C, D>(
    pool: SqlitePool,
    config: DownloaderConfig,
    telegram: Arc<C>,
    downloader: Arc<D>,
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
            tokio::spawn(async move {
                loop {
                    match process_one_task(
                        &pool,
                        &config,
                        telegram.as_ref(),
                        Arc::clone(&downloader),
                    )
                    .await
                    {
                        Ok(true) => {}
                        Ok(false) => sleep(Duration::from_secs(2)).await,
                        Err(error) => {
                            tracing::error!(error = %error, "downloader worker iteration failed");
                            sleep(Duration::from_secs(5)).await;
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
    if message.contains("local") || message.contains("copy") {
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

fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
