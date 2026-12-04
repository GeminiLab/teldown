use crate::db::{
    count_user_tasks_before_or_at_task, get_user_task, latest_task_error, list_user_tasks,
    reset_failed_task_for_retry, summarize_user_tasks, TaskErrorRecord, TaskRecord, TaskStatus,
    TaskSummary,
};
use chrono::{DateTime, Utc};
use sqlx::SqlitePool;
use teloxide::utils::command::BotCommands;

#[derive(Debug, Clone, BotCommands)]
#[command(rename_rule = "lowercase", description = "Available commands:")]
pub enum Command {
    #[command(description = "show task statistics")]
    Status,
    #[command(description = "show recent tasks; optional page number")]
    Tasks,
    #[command(description = "show one task by id")]
    Task(i64),
    #[command(description = "retry a failed task by id")]
    Retry(i64),
    #[command(description = "show this help")]
    Help,
}

#[derive(Debug, Clone)]
pub struct TaskDetail {
    pub task: TaskRecord,
    pub latest_error: Option<TaskErrorRecord>,
    pub page: u32,
}

#[derive(Debug, Clone)]
pub struct TaskPage {
    pub tasks: Vec<TaskRecord>,
    pub summary: TaskSummary,
    pub page: u32,
    pub total_pages: u32,
}

pub const TASKS_PAGE_SIZE: i64 = 8;

pub async fn load_status(pool: &SqlitePool, user_id: i64) -> anyhow::Result<TaskSummary> {
    summarize_user_tasks(pool, user_id).await
}

pub async fn load_task_page(
    pool: &SqlitePool,
    user_id: i64,
    page: u32,
) -> anyhow::Result<TaskPage> {
    let safe_page = page.max(1);
    let summary = summarize_user_tasks(pool, user_id).await?;
    let total_pages = total_pages(summary_total(&summary), TASKS_PAGE_SIZE);
    let safe_page = safe_page.min(total_pages);
    let offset = i64::from(safe_page - 1) * TASKS_PAGE_SIZE;
    let tasks = list_user_tasks(pool, user_id, TASKS_PAGE_SIZE, offset).await?;
    Ok(TaskPage {
        tasks,
        summary,
        page: safe_page,
        total_pages,
    })
}

pub async fn load_task_detail(
    pool: &SqlitePool,
    user_id: i64,
    task_id: i64,
) -> anyhow::Result<Option<TaskDetail>> {
    let Some(task) = get_user_task(pool, user_id, task_id).await? else {
        return Ok(None);
    };
    let page = page_containing_task(pool, user_id, &task).await?;
    let latest_error = latest_task_error(pool, task.id).await?;
    Ok(Some(TaskDetail {
        task,
        latest_error,
        page,
    }))
}

pub async fn retry_failed_task(
    pool: &SqlitePool,
    user_id: i64,
    task_id: i64,
    now_ts: i64,
) -> anyhow::Result<Option<TaskDetail>> {
    let Some(task) = reset_failed_task_for_retry(pool, user_id, task_id, now_ts).await? else {
        return Ok(None);
    };
    let page = page_containing_task(pool, user_id, &task).await?;
    let latest_error = latest_task_error(pool, task.id).await?;
    Ok(Some(TaskDetail {
        task,
        latest_error,
        page,
    }))
}

pub fn format_status(summary: &TaskSummary) -> String {
    format!(
        "Task status\nqueued: {} {}\ndownloading: {} {}\nretry_pending: {} {}\ncompleted: {} {}\nfailed: {} {}\nrecent errors: {}",
        status_icon(TaskStatus::Queued),
        summary.queued,
        status_icon(TaskStatus::Downloading),
        summary.downloading,
        status_icon(TaskStatus::RetryPending),
        summary.retry_pending,
        status_icon(TaskStatus::Completed),
        summary.completed,
        status_icon(TaskStatus::Failed),
        summary.failed,
        summary.recent_errors
    )
}

pub fn format_task_list(page: &TaskPage) -> String {
    let mut lines = vec![
        format!("Tasks page {}/{}", page.page, page.total_pages),
        format!(
            "{} task(s) in total, {} task(s) completed, {} task(s) failed",
            summary_total(&page.summary),
            page.summary.completed,
            page.summary.failed
        ),
    ];

    if page.tasks.is_empty() {
        lines.push("No tasks found.".to_string());
        return lines.join("\n");
    }

    for (index, task) in page.tasks.iter().enumerate() {
        lines.push(format!(
            "{} {}:{} \"{}\" ({})",
            in_page_icon(index).unwrap_or("?"),
            task.id,
            status_icon(task.status),
            display_name(task),
            human_size(task.file_size)
        ));
    }
    lines.join("\n")
}

pub fn format_task_detail(detail: &TaskDetail) -> String {
    let task = &detail.task;
    let mut lines = vec![
        format!("Task #{}", task.id),
        format!(
            "status: {} {}",
            status_icon(task.status),
            status_text(task.status)
        ),
        format!(
            "file: {}",
            task.original_file_name.as_deref().unwrap_or("<unnamed>")
        ),
        format!("size: {}", human_size(task.file_size)),
        format!("retry count: {}", task.retry_count),
    ];

    if task.status == TaskStatus::RetryPending {
        if let Some(next_retry_at) = task.next_retry_at {
            lines.push(format!(
                "next attempt: {}",
                format_timestamp_utc(next_retry_at)
            ));
        }
    }

    if let Some(output_path) = &task.output_path {
        lines.push(format!("output: {output_path}"));
    }

    if let Some(error) = &detail.latest_error {
        lines.push(format!(
            "latest error: {} - {}",
            error.error_kind, error.error_message
        ));
    }

    if task.status == TaskStatus::Failed {
        lines.push(format!("retry: /retry {}", task.id));
    }

    lines.join("\n")
}

pub fn help_text() -> String {
    Command::descriptions().to_string()
}

fn status_text(status: TaskStatus) -> &'static str {
    status.as_str()
}

pub fn status_icon(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Queued => "⏳",
        TaskStatus::Downloading => "⬇️",
        TaskStatus::Completed => "✅",
        TaskStatus::RetryPending => "🔁",
        TaskStatus::Failed => "❌",
    }
}

pub fn in_page_icon(index: usize) -> Option<&'static str> {
    ["❶", "❷", "❸", "❹", "❺", "❻", "❼", "❽"].get(index).copied()
}

fn display_name(task: &TaskRecord) -> String {
    task.original_file_name
        .as_deref()
        .unwrap_or("<unnamed>")
        .replace('"', "\\\"")
}

fn human_size(size: Option<i64>) -> String {
    let Some(size) = size else {
        return "unknown".to_string();
    };
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let size = size as f64;
    if size >= GB {
        format!("{:.1} GB", size / GB)
    } else if size >= MB {
        format!("{:.1} MB", size / MB)
    } else if size >= KB {
        format!("{:.1} KB", size / KB)
    } else {
        format!("{} B", size as i64)
    }
}

fn summary_total(summary: &TaskSummary) -> i64 {
    summary.queued
        + summary.downloading
        + summary.completed
        + summary.retry_pending
        + summary.failed
}

fn total_pages(total: i64, page_size: i64) -> u32 {
    ((total.max(0) + page_size - 1) / page_size).max(1) as u32
}

async fn page_containing_task(
    pool: &SqlitePool,
    user_id: i64,
    task: &TaskRecord,
) -> anyhow::Result<u32> {
    let position = count_user_tasks_before_or_at_task(pool, user_id, task).await?;
    Ok(total_pages(position, TASKS_PAGE_SIZE))
}

fn format_timestamp_utc(timestamp: i64) -> String {
    DateTime::<Utc>::from_timestamp(timestamp, 0)
        .map(|value| value.format("%Y-%m-%d %H:%M:%S UTC").to_string())
        .unwrap_or_else(|| timestamp.to_string())
}
