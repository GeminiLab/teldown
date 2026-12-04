use anyhow::{anyhow, Context};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    Queued,
    Downloading,
    Completed,
    RetryPending,
    Failed,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Completed => "completed",
            Self::RetryPending => "retry_pending",
            Self::Failed => "failed",
        }
    }
}

impl FromStr for TaskStatus {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "queued" => Ok(Self::Queued),
            "downloading" => Ok(Self::Downloading),
            "completed" => Ok(Self::Completed),
            "retry_pending" => Ok(Self::RetryPending),
            "failed" => Ok(Self::Failed),
            other => Err(anyhow!("unknown task status: {other}")),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewTask {
    pub added_by_user_id: i64,
    pub added_by_username: Option<String>,
    pub added_by_display_name: String,
    pub chat_id: i64,
    pub message_id: i64,
    pub media_group_id: Option<String>,
    pub forward_origin_type: Option<String>,
    pub forward_origin_id: Option<i64>,
    pub forward_origin_name: Option<String>,
    pub telegram_file_id: String,
    pub telegram_file_unique_id: String,
    pub media_kind: String,
    pub mime_type: Option<String>,
    pub original_file_name: Option<String>,
    pub file_size: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct TaskRecord {
    pub id: i64,
    pub added_by_user_id: i64,
    pub added_by_username: Option<String>,
    pub added_by_display_name: String,
    pub chat_id: i64,
    pub message_id: i64,
    pub media_group_id: Option<String>,
    pub forward_origin_type: Option<String>,
    pub forward_origin_id: Option<i64>,
    pub forward_origin_name: Option<String>,
    pub telegram_file_id: String,
    pub telegram_file_unique_id: String,
    pub media_kind: String,
    pub mime_type: Option<String>,
    pub original_file_name: Option<String>,
    pub file_size: Option<i64>,
    pub status: TaskStatus,
    pub output_dir: Option<String>,
    pub output_file_name: Option<String>,
    pub output_path: Option<String>,
    pub downloaded_bytes: i64,
    pub retry_count: i64,
    pub next_retry_at: Option<i64>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub completed_at: Option<i64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskSummary {
    pub queued: i64,
    pub downloading: i64,
    pub completed: i64,
    pub retry_pending: i64,
    pub failed: i64,
    pub recent_errors: i64,
}

#[derive(Debug, Clone)]
pub struct TaskErrorRecord {
    pub id: i64,
    pub task_id: i64,
    pub attempt: i64,
    pub error_kind: String,
    pub error_message: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub initial_delay_seconds: i64,
    pub max_delay_seconds: i64,
}

impl RetryPolicy {
    pub fn delay_for_attempt(self, attempt: i64) -> i64 {
        let initial = self.initial_delay_seconds.max(0);
        let max = self.max_delay_seconds.max(initial);
        let exponent = attempt.saturating_sub(1).min(62) as u32;
        initial
            .saturating_mul(2_i64.saturating_pow(exponent))
            .min(max)
    }
}

pub async fn init_pool(database_url: &str) -> anyhow::Result<SqlitePool> {
    let options = SqliteConnectOptions::from_str(database_url)
        .with_context(|| format!("invalid SQLite URL: {database_url}"))?
        .create_if_missing(true)
        .foreign_keys(true);

    SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await
        .context("connect SQLite")
}

pub async fn run_migrations(pool: &SqlitePool) -> anyhow::Result<()> {
    sqlx::migrate!("./migrations")
        .run(pool)
        .await
        .context("run SQLite migrations")
}

pub async fn insert_task(pool: &SqlitePool, task: NewTask) -> anyhow::Result<TaskRecord> {
    let id = sqlx::query(
        r#"
        INSERT INTO tasks (
            added_by_user_id, added_by_username, added_by_display_name, chat_id, message_id,
            media_group_id, forward_origin_type, forward_origin_id, forward_origin_name,
            telegram_file_id, telegram_file_unique_id, media_kind, mime_type, original_file_name,
            file_size, status, created_at, updated_at
        )
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'queued', ?, ?)
        "#,
    )
    .bind(task.added_by_user_id)
    .bind(task.added_by_username)
    .bind(task.added_by_display_name)
    .bind(task.chat_id)
    .bind(task.message_id)
    .bind(task.media_group_id)
    .bind(task.forward_origin_type)
    .bind(task.forward_origin_id)
    .bind(task.forward_origin_name)
    .bind(task.telegram_file_id)
    .bind(task.telegram_file_unique_id)
    .bind(task.media_kind)
    .bind(task.mime_type)
    .bind(task.original_file_name)
    .bind(task.file_size)
    .bind(task.created_at)
    .bind(task.created_at)
    .execute(pool)
    .await
    .context("insert task")?
    .last_insert_rowid();

    get_task_by_id(pool, id)
        .await?
        .ok_or_else(|| anyhow!("inserted task not found: {id}"))
}

pub async fn list_user_tasks(
    pool: &SqlitePool,
    user_id: i64,
    limit: i64,
    offset: i64,
) -> anyhow::Result<Vec<TaskRecord>> {
    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM tasks WHERE added_by_user_id = ? ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?"
    );
    let rows = sqlx::query(&sql)
        .bind(user_id)
        .bind(limit)
        .bind(offset)
        .fetch_all(pool)
        .await
        .context("list user tasks")?;

    rows.into_iter().map(row_to_task).collect()
}

pub async fn get_user_task(
    pool: &SqlitePool,
    user_id: i64,
    task_id: i64,
) -> anyhow::Result<Option<TaskRecord>> {
    let sql = format!("SELECT {TASK_COLUMNS} FROM tasks WHERE added_by_user_id = ? AND id = ?");
    let row = sqlx::query(&sql)
        .bind(user_id)
        .bind(task_id)
        .fetch_optional(pool)
        .await
        .context("get user task")?;

    row.map(row_to_task).transpose()
}

pub async fn count_user_tasks_before_or_at_task(
    pool: &SqlitePool,
    user_id: i64,
    task: &TaskRecord,
) -> anyhow::Result<i64> {
    let row = sqlx::query(
        r#"
        SELECT COUNT(*) AS count
        FROM tasks
        WHERE added_by_user_id = ?
          AND (created_at > ? OR (created_at = ? AND id >= ?))
        "#,
    )
    .bind(user_id)
    .bind(task.created_at)
    .bind(task.created_at)
    .bind(task.id)
    .fetch_one(pool)
    .await
    .context("count user tasks before or at task")?;

    row.try_get("count").context("read task page position")
}

pub async fn get_task_by_id(pool: &SqlitePool, task_id: i64) -> anyhow::Result<Option<TaskRecord>> {
    let sql = format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?");
    let row = sqlx::query(&sql)
        .bind(task_id)
        .fetch_optional(pool)
        .await
        .context("get task by id")?;

    row.map(row_to_task).transpose()
}

pub async fn summarize_user_tasks(pool: &SqlitePool, user_id: i64) -> anyhow::Result<TaskSummary> {
    let rows = sqlx::query(
        "SELECT status, COUNT(*) AS count FROM tasks WHERE added_by_user_id = ? GROUP BY status",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .context("summarize user tasks")?;

    let mut summary = TaskSummary::default();
    for row in rows {
        let status: String = row.try_get("status")?;
        let count: i64 = row.try_get("count")?;
        match TaskStatus::from_str(&status)? {
            TaskStatus::Queued => summary.queued = count,
            TaskStatus::Downloading => summary.downloading = count,
            TaskStatus::Completed => summary.completed = count,
            TaskStatus::RetryPending => summary.retry_pending = count,
            TaskStatus::Failed => summary.failed = count,
        }
    }

    summary.recent_errors = sqlx::query(
        r#"
        SELECT COUNT(*) AS count
        FROM task_errors
        JOIN tasks ON tasks.id = task_errors.task_id
        WHERE tasks.added_by_user_id = ?
        "#,
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?
    .try_get("count")?;

    Ok(summary)
}

pub async fn claim_next_task(pool: &SqlitePool, now_ts: i64) -> anyhow::Result<Option<TaskRecord>> {
    let sql = format!(
        "UPDATE tasks SET status = 'downloading', next_retry_at = NULL, started_at = ?, updated_at = ? \
         WHERE id = (\
         SELECT id FROM tasks WHERE status = 'queued' OR (status = 'retry_pending' AND next_retry_at <= ?) \
         ORDER BY created_at ASC, id ASC LIMIT 1\
         ) RETURNING {TASK_COLUMNS}"
    );
    let row = sqlx::query(&sql)
        .bind(now_ts)
        .bind(now_ts)
        .bind(now_ts)
        .fetch_optional(pool)
        .await
        .context("claim next task")?;

    row.map(row_to_task).transpose()
}

pub async fn mark_completed(
    pool: &SqlitePool,
    task_id: i64,
    output_dir: &str,
    output_file_name: &str,
    output_path: &str,
    now_ts: i64,
) -> anyhow::Result<TaskRecord> {
    let sql = format!(
        "UPDATE tasks SET status = ?, output_dir = ?, output_file_name = ?, output_path = ?, \
         next_retry_at = NULL, \
         completed_at = ?, updated_at = ? WHERE id = ? RETURNING {TASK_COLUMNS}"
    );
    let row = sqlx::query(&sql)
        .bind(TaskStatus::Completed.as_str())
        .bind(output_dir)
        .bind(output_file_name)
        .bind(output_path)
        .bind(now_ts)
        .bind(now_ts)
        .bind(task_id)
        .fetch_one(pool)
        .await
        .context("mark task completed")?;

    row_to_task(row)
}

pub async fn record_failure(
    pool: &SqlitePool,
    task_id: i64,
    error_kind: &str,
    error_message: &str,
    retry_policy: RetryPolicy,
    now_ts: i64,
) -> anyhow::Result<TaskRecord> {
    let current = get_task_by_id(pool, task_id)
        .await?
        .ok_or_else(|| anyhow!("task not found: {task_id}"))?;
    let attempt = current.retry_count + 1;

    sqlx::query(
        "INSERT INTO task_errors (task_id, attempt, error_kind, error_message, created_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(task_id)
    .bind(attempt)
    .bind(error_kind)
    .bind(error_message)
    .bind(now_ts)
    .execute(pool)
    .await
    .context("insert task error")?;

    let retry_allowed =
        error_kind != "file_too_large_remote_api" && attempt <= i64::from(retry_policy.max_retries);
    let status = if retry_allowed {
        TaskStatus::RetryPending
    } else {
        TaskStatus::Failed
    };
    let next_retry_at = if retry_allowed {
        Some(now_ts + retry_policy.delay_for_attempt(attempt))
    } else {
        None
    };

    let sql = format!(
        "UPDATE tasks SET status = ?, retry_count = ?, next_retry_at = ?, updated_at = ? \
         WHERE id = ? RETURNING {TASK_COLUMNS}"
    );
    let row = sqlx::query(&sql)
        .bind(status.as_str())
        .bind(attempt)
        .bind(next_retry_at)
        .bind(now_ts)
        .bind(task_id)
        .fetch_one(pool)
        .await
        .context("update failed task")?;

    row_to_task(row)
}

pub async fn reset_failed_task_for_retry(
    pool: &SqlitePool,
    user_id: i64,
    task_id: i64,
    now_ts: i64,
) -> anyhow::Result<Option<TaskRecord>> {
    let sql = format!(
        "UPDATE tasks SET status = 'queued', retry_count = 0, next_retry_at = NULL, \
         started_at = NULL, updated_at = ? \
         WHERE added_by_user_id = ? AND id = ? AND status = 'failed' RETURNING {TASK_COLUMNS}"
    );
    let row = sqlx::query(&sql)
        .bind(now_ts)
        .bind(user_id)
        .bind(task_id)
        .fetch_optional(pool)
        .await
        .context("reset failed task for retry")?;

    row.map(row_to_task).transpose()
}

pub async fn recover_stale_downloading(pool: &SqlitePool, now_ts: i64) -> anyhow::Result<u64> {
    let result = sqlx::query(
        "UPDATE tasks SET status = 'queued', started_at = NULL, updated_at = ? WHERE status = 'downloading'",
    )
    .bind(now_ts)
    .execute(pool)
    .await
    .context("recover stale downloading tasks")?;

    Ok(result.rows_affected())
}

pub async fn count_task_errors(pool: &SqlitePool, task_id: i64) -> anyhow::Result<i64> {
    let row = sqlx::query("SELECT COUNT(*) AS count FROM task_errors WHERE task_id = ?")
        .bind(task_id)
        .fetch_one(pool)
        .await
        .context("count task errors")?;
    row.try_get("count").context("read task error count")
}

pub async fn latest_task_error(
    pool: &SqlitePool,
    task_id: i64,
) -> anyhow::Result<Option<TaskErrorRecord>> {
    let row = sqlx::query(
        r#"
        SELECT id, task_id, attempt, error_kind, error_message, created_at
        FROM task_errors
        WHERE task_id = ?
        ORDER BY created_at DESC, id DESC
        LIMIT 1
        "#,
    )
    .bind(task_id)
    .fetch_optional(pool)
    .await
    .context("latest task error")?;

    row.map(|row| {
        Ok(TaskErrorRecord {
            id: row.try_get("id")?,
            task_id: row.try_get("task_id")?,
            attempt: row.try_get("attempt")?,
            error_kind: row.try_get("error_kind")?,
            error_message: row.try_get("error_message")?,
            created_at: row.try_get("created_at")?,
        })
    })
    .transpose()
}

fn row_to_task(row: sqlx::sqlite::SqliteRow) -> anyhow::Result<TaskRecord> {
    let status: String = row.try_get("status")?;
    Ok(TaskRecord {
        id: row.try_get("id")?,
        added_by_user_id: row.try_get("added_by_user_id")?,
        added_by_username: row.try_get("added_by_username")?,
        added_by_display_name: row.try_get("added_by_display_name")?,
        chat_id: row.try_get("chat_id")?,
        message_id: row.try_get("message_id")?,
        media_group_id: row.try_get("media_group_id")?,
        forward_origin_type: row.try_get("forward_origin_type")?,
        forward_origin_id: row.try_get("forward_origin_id")?,
        forward_origin_name: row.try_get("forward_origin_name")?,
        telegram_file_id: row.try_get("telegram_file_id")?,
        telegram_file_unique_id: row.try_get("telegram_file_unique_id")?,
        media_kind: row.try_get("media_kind")?,
        mime_type: row.try_get("mime_type")?,
        original_file_name: row.try_get("original_file_name")?,
        file_size: row.try_get("file_size")?,
        status: TaskStatus::from_str(&status)?,
        output_dir: row.try_get("output_dir")?,
        output_file_name: row.try_get("output_file_name")?,
        output_path: row.try_get("output_path")?,
        downloaded_bytes: row.try_get("downloaded_bytes")?,
        retry_count: row.try_get("retry_count")?,
        next_retry_at: row.try_get("next_retry_at")?,
        created_at: row.try_get("created_at")?,
        started_at: row.try_get("started_at")?,
        completed_at: row.try_get("completed_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

const TASK_COLUMNS: &str = r#"
id, added_by_user_id, added_by_username, added_by_display_name, chat_id, message_id,
media_group_id, forward_origin_type, forward_origin_id, forward_origin_name,
telegram_file_id, telegram_file_unique_id, media_kind, mime_type, original_file_name,
file_size, status, output_dir, output_file_name, output_path, downloaded_bytes,
retry_count, next_retry_at, created_at, started_at, completed_at, updated_at
"#;
