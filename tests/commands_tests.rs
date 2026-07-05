use teldown::commands::{
    format_status, format_task_detail, format_task_list, load_task_detail, TaskDetail,
};
use teldown::db::{
    get_task_by_id, init_pool, insert_task, latest_task_error, record_failure, run_migrations,
    NewTask, TaskSummary,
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

fn new_task(user_id: i64) -> NewTask {
    NewTask {
        added_by_user_id: user_id,
        added_by_username: Some("alice".to_string()),
        added_by_display_name: "Alice".to_string(),
        chat_id: user_id,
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
        file_size: Some(1024),
        created_at: 1_783_235_200,
    }
}

#[test]
fn formats_status_summary() {
    let text = format_status(&TaskSummary {
        queued: 1,
        downloading: 2,
        completed: 3,
        retry_pending: 4,
        failed: 5,
        recent_errors: 6,
    });

    assert!(text.contains("queued: 1"));
    assert!(text.contains("downloading: 2"));
    assert!(text.contains("completed: 3"));
    assert!(text.contains("retry_pending: 4"));
    assert!(text.contains("failed: 5"));
    assert!(text.contains("recent errors: 6"));
}

#[tokio::test]
async fn formats_task_list_page() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(100)).await.unwrap();
    let tasks = vec![get_task_by_id(&pool, task.id).await.unwrap().unwrap()];

    let text = format_task_list(&tasks, 1);
    assert!(text.contains("Tasks page 1"));
    assert!(text.contains(&format!("#{}", task.id)));
    assert!(text.contains("clip.mp4"));
    assert!(text.contains("queued"));
}

#[tokio::test]
async fn formats_task_detail_with_latest_error() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(100)).await.unwrap();
    record_failure(&pool, task.id, "download_http", "timeout", 2, &[60], 10)
        .await
        .unwrap();
    let task = get_task_by_id(&pool, task.id).await.unwrap().unwrap();
    let latest_error = latest_task_error(&pool, task.id).await.unwrap();

    let text = format_task_detail(&TaskDetail { task, latest_error });
    assert!(text.contains("Task #"));
    assert!(text.contains("status: retry_pending"));
    assert!(text.contains("latest error: download_http - timeout"));
}

#[tokio::test]
async fn rejects_task_that_user_does_not_own() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(100)).await.unwrap();

    let detail = load_task_detail(&pool, 200, task.id).await.unwrap();
    assert!(detail.is_none());
}
