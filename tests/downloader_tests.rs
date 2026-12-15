use async_trait::async_trait;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use teldown::db::{
    count_task_errors, get_user_task, init_pool, insert_task, latest_task_error, run_migrations,
    NewTask, RetryPolicy, TaskStatus,
};
use teldown::downloader::{
    process_one_task, run_workers, DownloaderConfig, FileDownloader, RealFileDownloader,
    TelegramFile, TelegramFileClient,
};
use teldown::ownership::OutputOwnership;
use tokio_util::sync::CancellationToken;

async fn test_pool() -> sqlx::SqlitePool {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("test.db");
    let url = format!("sqlite://{}", db_path.display());
    std::mem::forget(dir);
    let pool = init_pool(&url).await.expect("pool");
    run_migrations(&pool).await.expect("migrations");
    pool
}

fn new_task(file_size: Option<i64>) -> NewTask {
    NewTask {
        added_by_user_id: 100,
        added_by_username: Some("alice".to_string()),
        added_by_display_name: "Alice".to_string(),
        chat_id: 100,
        message_id: 1,
        media_group_id: None,
        forward_origin_type: None,
        forward_origin_id: None,
        forward_origin_name: None,
        telegram_file_id: "file-id".to_string(),
        telegram_file_unique_id: "unique-id".to_string(),
        media_kind: "video".to_string(),
        mime_type: Some("video/mp4".to_string()),
        original_file_name: Some("clip.mp4".to_string()),
        file_size,
        created_at: 1_783_235_200,
    }
}

fn config(output_path: PathBuf, local_bot_api: bool) -> DownloaderConfig {
    DownloaderConfig {
        output_path,
        output_ownership: OutputOwnership::default(),
        api_base_url: "http://127.0.0.1:8081".to_string(),
        bot_token: "123:abc".to_string(),
        local_bot_api,
        concurrency: 1,
        retry_policy: RetryPolicy {
            max_retries: 2,
            initial_delay_seconds: 60,
            max_delay_seconds: 3600,
        },
        remote_file_limit_bytes: 20 * 1024 * 1024,
    }
}

#[cfg(unix)]
#[tokio::test]
async fn local_copy_sets_output_ownership_without_changing_the_source() {
    use std::os::unix::fs::MetadataExt;
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(Some(5))).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mp4");
    std::fs::write(&source, b"media").unwrap();
    let initial = source.metadata().unwrap();
    let mut cfg = config(dir.path().join("downloads"), true);
    cfg.output_ownership = common::output_ownership(&source);
    let telegram = FakeTelegram {
        file: TelegramFile {
            path: source.display().to_string(),
            size: Some(5),
        },
    };

    process_one_task(
        &pool,
        &cfg,
        &telegram,
        Arc::new(RealFileDownloader::default()),
    )
    .await
    .unwrap();

    let updated = get_user_task(&pool, 100, task.id).await.unwrap().unwrap();
    assert_eq!(updated.status, TaskStatus::Completed);
    let path = PathBuf::from(updated.output_path.unwrap());
    let metadata = path.metadata().unwrap();
    assert_eq!(metadata.uid(), cfg.output_ownership.uid.unwrap());
    assert_eq!(metadata.gid(), cfg.output_ownership.gid.unwrap());
    for relative in ["", "100", "100/2026", "100/2026/07"] {
        let metadata = cfg.output_path.join(relative).metadata().unwrap();
        assert_eq!(metadata.uid(), cfg.output_ownership.uid.unwrap());
        assert_eq!(metadata.gid(), cfg.output_ownership.gid.unwrap());
    }
    assert_eq!(std::fs::read(&path).unwrap(), b"media");
    assert_eq!(source.metadata().unwrap().uid(), initial.uid());
    assert_eq!(source.metadata().unwrap().gid(), initial.gid());
    assert_eq!(std::fs::read(&source).unwrap(), b"media");
}

#[cfg(unix)]
#[tokio::test]
async fn both_http_paths_set_output_ownership() {
    use std::os::unix::fs::MetadataExt;
    for local_bot_api in [false, true] {
        let pool = test_pool().await;
        let task = insert_task(&pool, new_task(Some(4))).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config(dir.path().join("downloads"), local_bot_api);
        cfg.output_ownership = common::output_ownership(dir.path());
        let month = cfg.output_path.join("100/2026/07");
        std::fs::create_dir_all(&month).unwrap();
        let existing = month.join("clip.mp4");
        std::fs::write(&existing, b"previous download").unwrap();
        let existing_metadata = existing.metadata().unwrap();
        let directory_metadata = month.metadata().unwrap();
        let telegram = FakeTelegram {
            file: TelegramFile {
                path: "videos/file.mp4".to_string(),
                size: Some(4),
            },
        };

        process_one_task(&pool, &cfg, &telegram, Arc::new(FakeDownloader::default()))
            .await
            .unwrap();

        let updated = get_user_task(&pool, 100, task.id).await.unwrap().unwrap();
        assert_eq!(updated.status, TaskStatus::Completed);
        let path = PathBuf::from(updated.output_path.unwrap());
        assert_eq!(path.file_name().unwrap(), "clip (1).mp4");
        let metadata = path.metadata().unwrap();
        assert_eq!(metadata.uid(), cfg.output_ownership.uid.unwrap());
        assert_eq!(metadata.gid(), cfg.output_ownership.gid.unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"http");
        assert_eq!(std::fs::read(&existing).unwrap(), b"previous download");
        assert_eq!(existing.metadata().unwrap().uid(), existing_metadata.uid());
        assert_eq!(existing.metadata().unwrap().gid(), existing_metadata.gid());
        assert_eq!(month.metadata().unwrap().uid(), directory_metadata.uid());
        assert_eq!(month.metadata().unwrap().gid(), directory_metadata.gid());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn ownership_failure_retries_the_task_before_publishing_the_file() {
    use std::os::unix::fs::MetadataExt;
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(Some(4))).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    if dir.path().metadata().unwrap().uid() == 0 {
        return; // The permission failure requires an unprivileged process.
    }
    let root_metadata = dir.path().metadata().unwrap();
    let month = dir.path().join("100/2026/07");
    std::fs::create_dir_all(&month).unwrap();
    let mut cfg = config(dir.path().to_path_buf(), false);
    cfg.output_ownership = OutputOwnership {
        uid: Some(0),
        gid: None,
    };
    let telegram = FakeTelegram {
        file: TelegramFile {
            path: "videos/file.mp4".to_string(),
            size: Some(4),
        },
    };

    process_one_task(&pool, &cfg, &telegram, Arc::new(FakeDownloader::default()))
        .await
        .unwrap();

    let updated = get_user_task(&pool, 100, task.id).await.unwrap().unwrap();
    assert_eq!(updated.status, TaskStatus::RetryPending);
    assert_eq!(updated.retry_count, 1);
    assert!(updated.output_path.is_none());
    assert!(!month.join("clip.mp4").exists());
    assert!(month.join("clip.mp4.part").exists());
    let error = latest_task_error(&pool, task.id).await.unwrap().unwrap();
    assert_eq!(error.error_kind, "filesystem");
    assert!(error.error_message.contains("ownership"));
    assert_eq!(dir.path().metadata().unwrap().uid(), root_metadata.uid());
}

#[derive(Clone)]
struct FakeTelegram {
    file: TelegramFile,
}

#[async_trait]
impl TelegramFileClient for FakeTelegram {
    async fn get_file(&self, _file_id: &str) -> anyhow::Result<TelegramFile> {
        Ok(self.file.clone())
    }
}

struct FailingTelegram;

#[async_trait]
impl TelegramFileClient for FailingTelegram {
    async fn get_file(&self, _file_id: &str) -> anyhow::Result<TelegramFile> {
        Err(anyhow::anyhow!("Bad Request: file is too big"))
            .map_err(|error| error.context("Telegram getFile failed"))
    }
}

#[derive(Default)]
struct SequenceTelegram {
    files: Mutex<Vec<TelegramFile>>,
    calls: Mutex<usize>,
}

impl SequenceTelegram {
    fn new(files: Vec<TelegramFile>) -> Self {
        let mut reversed = files;
        reversed.reverse();
        Self {
            files: Mutex::new(reversed),
            calls: Mutex::new(0),
        }
    }

    fn calls(&self) -> usize {
        *self.calls.lock().unwrap()
    }
}

#[async_trait]
impl TelegramFileClient for SequenceTelegram {
    async fn get_file(&self, _file_id: &str) -> anyhow::Result<TelegramFile> {
        *self.calls.lock().unwrap() += 1;
        self.files
            .lock()
            .unwrap()
            .pop()
            .ok_or_else(|| anyhow::anyhow!("no file response queued"))
    }
}

#[derive(Default)]
struct FakeDownloader {
    readable: Mutex<HashMap<PathBuf, bool>>,
    local_copies: Mutex<usize>,
    http_downloads: Mutex<usize>,
    fail_http: Mutex<bool>,
    fail_next_local_not_found: Mutex<bool>,
}

impl FakeDownloader {
    fn set_readable(&self, path: PathBuf, readable: bool) {
        self.readable.lock().unwrap().insert(path, readable);
    }

    fn local_copies(&self) -> usize {
        *self.local_copies.lock().unwrap()
    }

    fn http_downloads(&self) -> usize {
        *self.http_downloads.lock().unwrap()
    }

    fn fail_http(&self) {
        *self.fail_http.lock().unwrap() = true;
    }

    fn fail_next_local_not_found(&self) {
        *self.fail_next_local_not_found.lock().unwrap() = true;
    }
}

#[async_trait]
impl FileDownloader for FakeDownloader {
    fn is_readable_local_file(&self, path: &Path) -> bool {
        self.readable
            .lock()
            .unwrap()
            .get(path)
            .copied()
            .unwrap_or(false)
    }

    async fn copy_local(&self, _source: &Path, destination_part: &Path) -> anyhow::Result<()> {
        *self.local_copies.lock().unwrap() += 1;
        if *self.fail_next_local_not_found.lock().unwrap() {
            *self.fail_next_local_not_found.lock().unwrap() = false;
            return Err(io::Error::new(io::ErrorKind::NotFound, "source disappeared").into());
        }
        tokio::fs::write(destination_part, b"local").await?;
        Ok(())
    }

    async fn download_http(&self, _url: &str, destination_part: &Path) -> anyhow::Result<()> {
        *self.http_downloads.lock().unwrap() += 1;
        if *self.fail_http.lock().unwrap() {
            anyhow::bail!("http failed");
        }
        tokio::fs::write(destination_part, b"http").await?;
        Ok(())
    }
}

#[tokio::test]
async fn fails_remote_oversized_file_without_retry() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(Some(21 * 1024 * 1024)))
        .await
        .unwrap();
    let output = tempfile::tempdir().unwrap();
    let downloader = Arc::new(FakeDownloader::default());
    let telegram = FakeTelegram {
        file: TelegramFile {
            path: "videos/file.mp4".to_string(),
            size: Some(21 * 1024 * 1024),
        },
    };

    process_one_task(
        &pool,
        &config(output.path().to_path_buf(), false),
        &telegram,
        downloader,
    )
    .await
    .unwrap();

    let updated = get_user_task(&pool, 100, task.id).await.unwrap().unwrap();
    assert_eq!(updated.status, TaskStatus::Failed);
    assert_eq!(updated.retry_count, 1);
    assert_eq!(updated.next_retry_at, None);
    assert_eq!(count_task_errors(&pool, task.id).await.unwrap(), 1);
}

#[tokio::test]
async fn prefers_readable_local_file_in_local_mode() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(Some(1024))).await.unwrap();
    let output = tempfile::tempdir().unwrap();
    let source = output.path().join("source.mp4");
    tokio::fs::write(&source, b"source").await.unwrap();
    let downloader = Arc::new(FakeDownloader::default());
    downloader.set_readable(source.clone(), true);
    let telegram = FakeTelegram {
        file: TelegramFile {
            path: source.display().to_string(),
            size: Some(1024),
        },
    };

    process_one_task(
        &pool,
        &config(output.path().to_path_buf(), true),
        &telegram,
        downloader.clone(),
    )
    .await
    .unwrap();

    let updated = get_user_task(&pool, 100, task.id).await.unwrap().unwrap();
    assert_eq!(updated.status, TaskStatus::Completed);
    assert_eq!(downloader.local_copies(), 1);
    assert_eq!(downloader.http_downloads(), 0);
    assert!(PathBuf::from(updated.output_path.unwrap()).exists());
}

#[tokio::test]
async fn falls_back_to_http_when_local_path_unreadable() {
    let pool = test_pool().await;
    insert_task(&pool, new_task(Some(1024))).await.unwrap();
    let output = tempfile::tempdir().unwrap();
    let source = output.path().join("source.mp4");
    let downloader = Arc::new(FakeDownloader::default());
    downloader.set_readable(source.clone(), false);
    let telegram = FakeTelegram {
        file: TelegramFile {
            path: source.display().to_string(),
            size: Some(1024),
        },
    };

    process_one_task(
        &pool,
        &config(output.path().to_path_buf(), true),
        &telegram,
        downloader.clone(),
    )
    .await
    .unwrap();

    assert_eq!(downloader.local_copies(), 0);
    assert_eq!(downloader.http_downloads(), 1);
}

#[tokio::test]
async fn records_retry_for_transient_download_error() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(Some(1024))).await.unwrap();
    let output = tempfile::tempdir().unwrap();
    let downloader = Arc::new(FakeDownloader::default());
    downloader.fail_http();
    let telegram = FakeTelegram {
        file: TelegramFile {
            path: "videos/file.mp4".to_string(),
            size: Some(1024),
        },
    };

    process_one_task(
        &pool,
        &config(output.path().to_path_buf(), false),
        &telegram,
        downloader,
    )
    .await
    .unwrap();

    let updated = get_user_task(&pool, 100, task.id).await.unwrap().unwrap();
    assert_eq!(updated.status, TaskStatus::RetryPending);
    assert_eq!(updated.retry_count, 1);
    assert_eq!(updated.next_retry_at, Some(updated.updated_at + 60));
}

#[tokio::test]
async fn records_full_error_chain_for_get_file_failures() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(Some(1024))).await.unwrap();
    let output = tempfile::tempdir().unwrap();
    let downloader = Arc::new(FakeDownloader::default());

    process_one_task(
        &pool,
        &config(output.path().to_path_buf(), false),
        &FailingTelegram,
        downloader,
    )
    .await
    .unwrap();

    let latest_error = latest_task_error(&pool, task.id)
        .await
        .unwrap()
        .expect("task error");
    assert!(latest_error
        .error_message
        .contains("Telegram getFile failed"));
    assert!(latest_error
        .error_message
        .contains("Bad Request: file is too big"));
}

#[tokio::test]
async fn workers_stop_when_cancelled() {
    let pool = test_pool().await;
    let output = tempfile::tempdir().unwrap();
    let downloader = Arc::new(FakeDownloader::default());
    let telegram = Arc::new(FakeTelegram {
        file: TelegramFile {
            path: "videos/file.mp4".to_string(),
            size: Some(1024),
        },
    });
    let shutdown = CancellationToken::new();

    let workers = run_workers(
        pool,
        config(output.path().to_path_buf(), false),
        telegram,
        downloader,
        shutdown.clone(),
    );
    shutdown.cancel();

    for worker in workers {
        tokio::time::timeout(std::time::Duration::from_secs(1), worker)
            .await
            .expect("worker should stop after cancellation")
            .expect("worker task should not panic");
    }
}

#[tokio::test]
async fn retries_get_file_when_readable_local_source_disappears_during_copy() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(Some(1024))).await.unwrap();
    let output = tempfile::tempdir().unwrap();
    let first_source = output.path().join("first-source.mp4");
    let second_source = output.path().join("second-source.mp4");
    let downloader = Arc::new(FakeDownloader::default());
    downloader.set_readable(first_source.clone(), true);
    downloader.set_readable(second_source.clone(), true);
    downloader.fail_next_local_not_found();
    let telegram = SequenceTelegram::new(vec![
        TelegramFile {
            path: first_source.display().to_string(),
            size: Some(1024),
        },
        TelegramFile {
            path: second_source.display().to_string(),
            size: Some(1024),
        },
    ]);

    process_one_task(
        &pool,
        &config(output.path().to_path_buf(), true),
        &telegram,
        downloader.clone(),
    )
    .await
    .unwrap();

    let updated = get_user_task(&pool, 100, task.id).await.unwrap().unwrap();
    assert_eq!(updated.status, TaskStatus::Completed);
    assert_eq!(telegram.calls(), 2);
    assert_eq!(downloader.local_copies(), 2);
    assert_eq!(downloader.http_downloads(), 0);
}
mod common;
