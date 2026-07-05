use async_trait::async_trait;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use teldown::db::{
    count_task_errors, get_user_task, init_pool, insert_task, run_migrations, NewTask, TaskStatus,
};
use teldown::downloader::{
    process_one_task, DownloaderConfig, FileDownloader, TelegramFile, TelegramFileClient,
};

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
        api_base_url: "http://127.0.0.1:8081".to_string(),
        bot_token: "123:abc".to_string(),
        local_bot_api,
        concurrency: 1,
        max_retries: 2,
        retry_delays_seconds: vec![60, 300],
        remote_file_limit_bytes: 20 * 1024 * 1024,
    }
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

#[derive(Default)]
struct FakeDownloader {
    readable: Mutex<HashMap<PathBuf, bool>>,
    local_copies: Mutex<usize>,
    http_downloads: Mutex<usize>,
    fail_http: Mutex<bool>,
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
