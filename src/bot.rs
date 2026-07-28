use crate::commands::{
    format_status, format_task_detail, format_task_list, help_text, load_status, load_task_detail,
    load_task_page, retry_failed_task, TaskDetail, TaskPage,
};
use crate::db::{insert_task, NewTask};
use crate::media::{extract_media_candidates, MediaCandidate};
use anyhow::Context;
use chrono::Utc;
use sqlx::SqlitePool;
use teloxide::prelude::*;
use teloxide::types::{
    CallbackQuery, ChatId, ChatKind, InlineKeyboardButton, InlineKeyboardMarkup, Message,
};
use tokio_util::sync::CancellationToken;

pub async fn run_bot(bot: Bot, pool: SqlitePool, shutdown: CancellationToken) {
    let handler = dptree::entry()
        .branch(Update::filter_message().endpoint(handle_message))
        .branch(Update::filter_callback_query().endpoint(handle_callback_query));
    let mut dispatcher = Dispatcher::builder(bot, handler)
        .dependencies(dptree::deps![pool])
        .build();
    let dispatcher_shutdown = dispatcher.shutdown_token();

    tokio::spawn(async move {
        shutdown.cancelled().await;
        if let Ok(wait_for_shutdown) = dispatcher_shutdown.shutdown() {
            wait_for_shutdown.await;
        }
    });

    dispatcher.dispatch().await;
}

pub async fn handle_message(bot: Bot, msg: Message, pool: SqlitePool) -> ResponseResult<()> {
    if let Some(text) = msg.text().map(ToString::to_string) {
        if text.starts_with('/') {
            return handle_command(bot, msg, pool, &text).await;
        }
    }

    let candidates = extract_media_candidates(&msg);
    if candidates.is_empty() {
        if should_reply_to_unsupported(is_private_chat(&msg)) {
            bot.send_message(msg.chat.id, "Unsupported message type. Send or forward a photo, video, or image/video document.")
                .await?;
        }
        return Ok(());
    }

    let mut inserted = Vec::new();
    let now = Utc::now().timestamp();
    for candidate in candidates {
        match insert_task(&pool, candidate_to_new_task(candidate, now)).await {
            Ok(task) => inserted.push(task),
            Err(error) => {
                tracing::error!(error = %error, "failed to insert media task");
                bot.send_message(
                    msg.chat.id,
                    "Failed to add download task. Check server logs.",
                )
                .await?;
                return Ok(());
            }
        }
    }

    bot.send_message(msg.chat.id, format_added_summary(&inserted))
        .reply_markup(added_tasks_keyboard(&inserted))
        .await?;
    Ok(())
}

async fn handle_command(
    bot: Bot,
    msg: Message,
    pool: SqlitePool,
    text: &str,
) -> ResponseResult<()> {
    let Some(user_id) = msg.from.as_ref().map(|user| user.id.0 as i64) else {
        return Ok(());
    };

    match parse_command_text(text) {
        ParsedCommand::Status => match load_status(&pool, user_id).await {
            Ok(summary) => {
                bot.send_message(msg.chat.id, format_status(&summary))
                    .await?;
            }
            Err(error) => {
                bot.send_message(msg.chat.id, error_reply(error)).await?;
            }
        },
        ParsedCommand::Tasks { page } => match load_task_page(&pool, user_id, page).await {
            Ok(task_page) => {
                bot.send_message(msg.chat.id, format_task_list(&task_page))
                    .reply_markup(task_page_keyboard(&task_page))
                    .await?;
            }
            Err(error) => {
                bot.send_message(msg.chat.id, error_reply(error)).await?;
            }
        },
        ParsedCommand::Task { id } => match load_task_detail(&pool, user_id, id).await {
            Ok(Some(detail)) => {
                send_task_detail(&bot, msg.chat.id, &detail).await?;
            }
            Ok(None) => {
                bot.send_message(msg.chat.id, format!("Task #{id} not found."))
                    .await?;
            }
            Err(error) => {
                bot.send_message(msg.chat.id, error_reply(error)).await?;
            }
        },
        ParsedCommand::Retry { id } => {
            let now = Utc::now().timestamp();
            match retry_failed_task(&pool, user_id, id, now).await {
                Ok(Some(detail)) => {
                    send_task_detail(&bot, msg.chat.id, &detail).await?;
                }
                Ok(None) => {
                    bot.send_message(
                        msg.chat.id,
                        format!("Task #{id} is not failed or not found."),
                    )
                    .await?;
                }
                Err(error) => {
                    bot.send_message(msg.chat.id, error_reply(error)).await?;
                }
            }
        }
        ParsedCommand::Help => {
            bot.send_message(msg.chat.id, help_text()).await?;
        }
        ParsedCommand::Unknown => {
            bot.send_message(msg.chat.id, help_text()).await?;
        }
    }

    Ok(())
}

async fn handle_callback_query(
    bot: Bot,
    query: CallbackQuery,
    pool: SqlitePool,
) -> ResponseResult<()> {
    bot.answer_callback_query(query.id.clone()).await?;

    let Some(data) = query.data.as_deref() else {
        return Ok(());
    };
    let user_id = query.from.id.0 as i64;

    match parse_callback_data(data) {
        CallbackAction::Task { id } => match load_task_detail(&pool, user_id, id).await {
            Ok(Some(detail)) => {
                edit_or_send_callback(
                    &bot,
                    &query,
                    format_task_detail(&detail),
                    task_detail_keyboard(&detail),
                )
                .await?;
            }
            Ok(None) => {
                edit_or_send_callback(&bot, &query, format!("Task #{id} not found."), None).await?;
            }
            Err(error) => {
                edit_or_send_callback(&bot, &query, error_reply(error), None).await?;
            }
        },
        CallbackAction::Tasks { page } => match load_task_page(&pool, user_id, page).await {
            Ok(task_page) => {
                edit_or_send_callback(
                    &bot,
                    &query,
                    format_task_list(&task_page),
                    Some(task_page_keyboard(&task_page)),
                )
                .await?;
            }
            Err(error) => {
                edit_or_send_callback(&bot, &query, error_reply(error), None).await?;
            }
        },
        CallbackAction::Retry { id } => {
            let now = Utc::now().timestamp();
            match retry_failed_task(&pool, user_id, id, now).await {
                Ok(Some(detail)) => {
                    edit_or_send_callback(
                        &bot,
                        &query,
                        format_task_detail(&detail),
                        task_detail_keyboard(&detail),
                    )
                    .await?;
                }
                Ok(None) => {
                    edit_or_send_callback(
                        &bot,
                        &query,
                        format!("Task #{id} is not failed or not found."),
                        None,
                    )
                    .await?;
                }
                Err(error) => {
                    edit_or_send_callback(&bot, &query, error_reply(error), None).await?;
                }
            }
        }
        CallbackAction::Noop => {}
        CallbackAction::Unknown => {}
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParsedCommand {
    Status,
    Tasks { page: u32 },
    Task { id: i64 },
    Retry { id: i64 },
    Help,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallbackAction {
    Task { id: i64 },
    Tasks { page: u32 },
    Retry { id: i64 },
    Noop,
    Unknown,
}

fn parse_command_text(text: &str) -> ParsedCommand {
    let without_bot = text
        .split_whitespace()
        .next()
        .and_then(|cmd| cmd.split('@').next())
        .unwrap_or("");
    let args: Vec<&str> = text.split_whitespace().skip(1).collect();

    match without_bot {
        "/status" => ParsedCommand::Status,
        "/tasks" => ParsedCommand::Tasks {
            page: args
                .first()
                .and_then(|value| value.parse().ok())
                .unwrap_or(1),
        },
        "/task" => args
            .first()
            .and_then(|value| value.parse().ok())
            .map(|id| ParsedCommand::Task { id })
            .unwrap_or(ParsedCommand::Unknown),
        "/retry" => args
            .first()
            .and_then(|value| value.parse().ok())
            .map(|id| ParsedCommand::Retry { id })
            .unwrap_or(ParsedCommand::Unknown),
        "/help" | "/start" => ParsedCommand::Help,
        _ => ParsedCommand::Unknown,
    }
}

fn parse_callback_data(data: &str) -> CallbackAction {
    let Some((kind, value)) = data.split_once(':') else {
        return if data == "noop" {
            CallbackAction::Noop
        } else {
            CallbackAction::Unknown
        };
    };

    match kind {
        "task" => value
            .parse()
            .map(|id| CallbackAction::Task { id })
            .unwrap_or(CallbackAction::Unknown),
        "tasks" => value
            .parse()
            .map(|page| CallbackAction::Tasks { page })
            .unwrap_or(CallbackAction::Unknown),
        "retry" => value
            .parse()
            .map(|id| CallbackAction::Retry { id })
            .unwrap_or(CallbackAction::Unknown),
        _ => CallbackAction::Unknown,
    }
}

pub fn should_reply_to_unsupported(is_private_chat: bool) -> bool {
    is_private_chat
}

fn is_private_chat(msg: &Message) -> bool {
    matches!(msg.chat.kind, ChatKind::Private(_))
}

fn candidate_to_new_task(candidate: MediaCandidate, created_at: i64) -> NewTask {
    NewTask {
        added_by_user_id: candidate.added_by_user_id,
        added_by_username: candidate.added_by_username,
        added_by_display_name: candidate.added_by_display_name,
        chat_id: candidate.chat_id,
        message_id: candidate.message_id,
        media_group_id: candidate.media_group_id,
        forward_origin_type: candidate.forward_origin_type,
        forward_origin_id: candidate.forward_origin_id,
        forward_origin_name: candidate.forward_origin_name,
        telegram_file_id: candidate.telegram_file_id,
        telegram_file_unique_id: candidate.telegram_file_unique_id,
        media_kind: candidate.media_kind.as_str().to_string(),
        mime_type: candidate.mime_type,
        original_file_name: candidate.original_file_name,
        file_size: candidate.file_size,
        created_at,
    }
}

async fn send_task_detail(bot: &Bot, chat_id: ChatId, detail: &TaskDetail) -> ResponseResult<()> {
    let request = bot.send_message(chat_id, format_task_detail(detail));
    if let Some(markup) = task_detail_keyboard(detail) {
        request.reply_markup(markup).await?;
    } else {
        request.await?;
    }
    Ok(())
}

async fn edit_or_send_callback(
    bot: &Bot,
    query: &CallbackQuery,
    text: String,
    markup: Option<InlineKeyboardMarkup>,
) -> ResponseResult<()> {
    if let Some(message) = query.message.as_ref() {
        let request = bot.edit_message_text(message.chat().id, message.id(), text);
        if let Some(markup) = markup {
            request.reply_markup(markup).await?;
        } else {
            request.await?;
        }
        return Ok(());
    }

    let request = bot.send_message(ChatId(query.from.id.0 as i64), text);
    if let Some(markup) = markup {
        request.reply_markup(markup).await?;
    } else {
        request.await?;
    }
    Ok(())
}

fn added_tasks_keyboard(tasks: &[crate::db::TaskRecord]) -> InlineKeyboardMarkup {
    let rows = tasks
        .iter()
        .map(|task| vec![task_button(task.id)])
        .collect::<Vec<_>>();
    InlineKeyboardMarkup::new(rows)
}

fn task_page_keyboard(page: &TaskPage) -> InlineKeyboardMarkup {
    let mut rows = page
        .tasks
        .iter()
        .map(|task| vec![task_button(task.id)])
        .collect::<Vec<_>>();

    let previous = if page.page > 1 {
        InlineKeyboardButton::callback("Previous", format!("tasks:{}", page.page - 1))
    } else {
        InlineKeyboardButton::callback("Previous", "noop")
    };
    let current = InlineKeyboardButton::callback(
        format!("{}/{}", page.page, page.total_pages),
        format!("tasks:{}", page.page),
    );
    let next = if page.page < page.total_pages {
        InlineKeyboardButton::callback("Next", format!("tasks:{}", page.page + 1))
    } else {
        InlineKeyboardButton::callback("Next", "noop")
    };
    rows.push(vec![previous, current, next]);
    InlineKeyboardMarkup::new(rows)
}

fn task_detail_keyboard(detail: &TaskDetail) -> Option<InlineKeyboardMarkup> {
    if detail.task.status != crate::db::TaskStatus::Failed {
        return None;
    }

    Some(InlineKeyboardMarkup::new(vec![vec![
        InlineKeyboardButton::callback(
            format!("Retry #{}", detail.task.id),
            format!("retry:{}", detail.task.id),
        ),
    ]]))
}

fn task_button(task_id: i64) -> InlineKeyboardButton {
    InlineKeyboardButton::callback(format!("Task #{task_id}"), format!("task:{task_id}"))
}

fn format_added_summary(tasks: &[crate::db::TaskRecord]) -> String {
    let mut lines = vec![format!("Added {} download task(s)", tasks.len())];
    for task in tasks {
        lines.push(String::new());
        lines.push(format!("Task #{}", task.id));
        lines.push(format!("type: {}", task.media_kind));
        lines.push(format!(
            "file: {}",
            task.original_file_name.as_deref().unwrap_or("<unnamed>")
        ));
        lines.push(format!("status: {}", task.status.as_str()));
    }
    lines.join("\n")
}

fn error_reply(error: anyhow::Error) -> String {
    tracing::error!(error = %error, "command failed");
    "Command failed. Check server logs.".to_string()
}

pub fn build_bot(token: &str, api_base_url: &str) -> anyhow::Result<Bot> {
    let url = reqwest::Url::parse(api_base_url)
        .with_context(|| format!("invalid Telegram Bot API base URL: {api_base_url}"))?;
    Ok(Bot::new(token).set_api_url(url))
}

#[cfg(test)]
mod tests {
    use super::should_reply_to_unsupported;

    #[test]
    fn private_unsupported_message_gets_reply() {
        assert!(should_reply_to_unsupported(true));
    }

    #[test]
    fn group_unsupported_message_stays_silent() {
        assert!(!should_reply_to_unsupported(false));
    }
}
