use crate::db::{
    get_user_task, latest_task_error, list_user_tasks, summarize_user_tasks, TaskErrorRecord,
    TaskRecord, TaskStatus, TaskSummary,
};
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
    #[command(description = "show this help")]
    Help,
}

#[derive(Debug, Clone)]
pub struct TaskDetail {
    pub task: TaskRecord,
    pub latest_error: Option<TaskErrorRecord>,
}

pub async fn load_status(pool: &SqlitePool, user_id: i64) -> anyhow::Result<TaskSummary> {
    summarize_user_tasks(pool, user_id).await
}

pub async fn load_task_page(
    pool: &SqlitePool,
    user_id: i64,
    page: u32,
) -> anyhow::Result<Vec<TaskRecord>> {
    let safe_page = page.max(1);
    let offset = i64::from((safe_page - 1) * 10);
    list_user_tasks(pool, user_id, 10, offset).await
}

pub async fn load_task_detail(
    pool: &SqlitePool,
    user_id: i64,
    task_id: i64,
) -> anyhow::Result<Option<TaskDetail>> {
    let Some(task) = get_user_task(pool, user_id, task_id).await? else {
        return Ok(None);
    };
    let latest_error = latest_task_error(pool, task.id).await?;
    Ok(Some(TaskDetail { task, latest_error }))
}

pub fn format_status(summary: &TaskSummary) -> String {
    format!(
        "Task status\nqueued: {}\ndownloading: {}\nretry_pending: {}\ncompleted: {}\nfailed: {}\nrecent errors: {}",
        summary.queued,
        summary.downloading,
        summary.retry_pending,
        summary.completed,
        summary.failed,
        summary.recent_errors
    )
}

pub fn format_task_list(tasks: &[TaskRecord], page: u32) -> String {
    if tasks.is_empty() {
        return format!("Tasks page {}\nNo tasks found.", page.max(1));
    }

    let mut lines = vec![format!("Tasks page {}", page.max(1))];
    for task in tasks {
        lines.push(format!(
            "#{} [{}] {} ({})",
            task.id,
            status_text(task.status),
            task.original_file_name.as_deref().unwrap_or("<unnamed>"),
            human_size(task.file_size)
        ));
    }
    lines.join("\n")
}

pub fn format_task_detail(detail: &TaskDetail) -> String {
    let task = &detail.task;
    let mut lines = vec![
        format!("Task #{}", task.id),
        format!("status: {}", status_text(task.status)),
        format!(
            "file: {}",
            task.original_file_name.as_deref().unwrap_or("<unnamed>")
        ),
        format!("size: {}", human_size(task.file_size)),
        format!("retry count: {}", task.retry_count),
    ];

    if let Some(output_path) = &task.output_path {
        lines.push(format!("output: {output_path}"));
    }

    if let Some(error) = &detail.latest_error {
        lines.push(format!(
            "latest error: {} - {}",
            error.error_kind, error.error_message
        ));
    }

    lines.join("\n")
}

pub fn help_text() -> String {
    Command::descriptions().to_string()
}

fn status_text(status: TaskStatus) -> &'static str {
    status.as_str()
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
