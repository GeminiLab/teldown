use teldown::db::{
    claim_next_task, count_task_errors, get_user_task, init_pool, insert_task, list_user_tasks,
    mark_completed, record_failure, recover_stale_downloading, reset_failed_task_for_retry,
    run_migrations, NewTask, RetryPolicy, TaskStatus,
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

fn new_task(user_id: i64, message_id: i64, created_at: i64) -> NewTask {
    NewTask {
        added_by_user_id: user_id,
        added_by_username: Some("alice".to_string()),
        added_by_display_name: "Alice".to_string(),
        chat_id: user_id,
        message_id,
        media_group_id: None,
        forward_origin_type: None,
        forward_origin_id: None,
        forward_origin_name: None,
        telegram_file_id: format!("file-{message_id}"),
        telegram_file_unique_id: format!("unique-{message_id}"),
        media_kind: "video".to_string(),
        mime_type: Some("video/mp4".to_string()),
        original_file_name: Some(format!("video-{message_id}.mp4")),
        file_size: Some(1024),
        created_at,
    }
}

fn retry_policy(max_retries: u32) -> RetryPolicy {
    RetryPolicy {
        max_retries,
        initial_delay_seconds: 60,
        max_delay_seconds: 3600,
    }
}

#[tokio::test]
async fn creates_and_lists_user_tasks() {
    let pool = test_pool().await;
    let first = insert_task(&pool, new_task(100, 1, 10)).await.unwrap();
    insert_task(&pool, new_task(200, 2, 11)).await.unwrap();

    let tasks = list_user_tasks(&pool, 100, 10, 0).await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].id, first.id);
    assert_eq!(tasks[0].status, TaskStatus::Queued);
    assert_eq!(tasks[0].original_file_name.as_deref(), Some("video-1.mp4"));

    assert!(get_user_task(&pool, 100, first.id).await.unwrap().is_some());
    assert!(get_user_task(&pool, 200, first.id).await.unwrap().is_none());
}

#[tokio::test]
async fn claims_only_queued_tasks_once() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(100, 1, 10)).await.unwrap();

    let claimed = claim_next_task(&pool, 20).await.unwrap().expect("claim");
    assert_eq!(claimed.id, task.id);
    assert_eq!(claimed.status, TaskStatus::Downloading);
    assert_eq!(claimed.started_at, Some(20));

    assert!(claim_next_task(&pool, 21).await.unwrap().is_none());
}

#[tokio::test]
async fn records_retry_then_failure() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(100, 1, 10)).await.unwrap();
    let claimed = claim_next_task(&pool, 20).await.unwrap().unwrap();
    let policy = retry_policy(1);

    let retry = record_failure(&pool, claimed.id, "download_http", "timeout", policy, 30)
        .await
        .unwrap();
    assert_eq!(retry.status, TaskStatus::RetryPending);
    assert_eq!(retry.retry_count, 1);
    assert_eq!(retry.next_retry_at, Some(90));

    let failed = record_failure(&pool, task.id, "download_http", "timeout again", policy, 91)
        .await
        .unwrap();
    assert_eq!(failed.status, TaskStatus::Failed);
    assert_eq!(failed.retry_count, 2);
    assert_eq!(failed.next_retry_at, None);
    assert_eq!(count_task_errors(&pool, task.id).await.unwrap(), 2);
}

#[tokio::test]
async fn clears_next_retry_at_after_retry_is_claimed_and_completed() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(100, 1, 10)).await.unwrap();
    let retry = record_failure(
        &pool,
        task.id,
        "download_http",
        "timeout",
        retry_policy(3),
        30,
    )
    .await
    .unwrap();
    assert_eq!(retry.next_retry_at, Some(90));

    let claimed = claim_next_task(&pool, 90).await.unwrap().expect("claim");
    assert_eq!(claimed.status, TaskStatus::Downloading);
    assert_eq!(claimed.next_retry_at, None);

    let completed = mark_completed(&pool, task.id, "/out", "video.mp4", "/out/video.mp4", 100)
        .await
        .unwrap();
    assert_eq!(completed.status, TaskStatus::Completed);
    assert_eq!(completed.next_retry_at, None);
}

#[tokio::test]
async fn retry_delay_doubles_until_maximum() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(100, 1, 10)).await.unwrap();
    let policy = RetryPolicy {
        max_retries: 12,
        initial_delay_seconds: 60,
        max_delay_seconds: 180,
    };

    let first = record_failure(&pool, task.id, "download_http", "1", policy, 100)
        .await
        .unwrap();
    assert_eq!(first.next_retry_at, Some(160));

    let second = record_failure(&pool, task.id, "download_http", "2", policy, 200)
        .await
        .unwrap();
    assert_eq!(second.next_retry_at, Some(320));

    let third = record_failure(&pool, task.id, "download_http", "3", policy, 300)
        .await
        .unwrap();
    assert_eq!(third.next_retry_at, Some(480));

    let fourth = record_failure(&pool, task.id, "download_http", "4", policy, 400)
        .await
        .unwrap();
    assert_eq!(fourth.next_retry_at, Some(580));
}

#[tokio::test]
async fn resets_failed_task_for_retry_without_deleting_error_log() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(100, 1, 10)).await.unwrap();
    record_failure(
        &pool,
        task.id,
        "download_http",
        "timeout",
        retry_policy(0),
        30,
    )
    .await
    .unwrap();

    let reset = reset_failed_task_for_retry(&pool, 100, task.id, 40)
        .await
        .unwrap()
        .expect("failed task should reset");

    assert_eq!(reset.status, TaskStatus::Queued);
    assert_eq!(reset.retry_count, 0);
    assert_eq!(reset.next_retry_at, None);
    assert_eq!(reset.updated_at, 40);
    assert_eq!(count_task_errors(&pool, task.id).await.unwrap(), 1);
}

#[tokio::test]
async fn does_not_reset_unowned_or_non_failed_task() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(100, 1, 10)).await.unwrap();

    assert!(reset_failed_task_for_retry(&pool, 200, task.id, 40)
        .await
        .unwrap()
        .is_none());
    assert!(reset_failed_task_for_retry(&pool, 100, task.id, 40)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn recovers_stale_downloading_tasks() {
    let pool = test_pool().await;
    let task = insert_task(&pool, new_task(100, 1, 10)).await.unwrap();
    claim_next_task(&pool, 20).await.unwrap().unwrap();

    let recovered = recover_stale_downloading(&pool, 30).await.unwrap();
    assert_eq!(recovered, 1);

    let again = get_user_task(&pool, 100, task.id).await.unwrap().unwrap();
    assert_eq!(again.status, TaskStatus::Queued);
    assert_eq!(again.started_at, None);
    assert_eq!(again.updated_at, 30);
}
