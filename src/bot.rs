use crate::commands::{
    format_status, format_task_detail, format_task_list, help_text, load_status, load_task_detail,
    load_task_page,
};
use crate::db::{insert_task, NewTask};
use crate::media::{extract_media_candidates, MediaCandidate};
use anyhow::Context;
use chrono::Utc;
use sqlx::SqlitePool;
use teloxide::prelude::*;
use teloxide::types::{ChatKind, Message};

pub async fn run_bot(bot: Bot, pool: SqlitePool) {
    let handler = Update::filter_message().endpoint(handle_message);
    Dispatcher::builder(bot, handler)
        .dependencies(dptree::deps![pool])
        .enable_ctrlc_handler()
        .build()
        .dispatch()
        .await;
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

    let reply = match parse_command_text(text) {
        ParsedCommand::Status => match load_status(&pool, user_id).await {
            Ok(summary) => format_status(&summary),
            Err(error) => error_reply(error),
        },
        ParsedCommand::Tasks { page } => match load_task_page(&pool, user_id, page).await {
            Ok(tasks) => format_task_list(&tasks, page),
            Err(error) => error_reply(error),
        },
        ParsedCommand::Task { id } => match load_task_detail(&pool, user_id, id).await {
            Ok(Some(detail)) => format_task_detail(&detail),
            Ok(None) => format!("Task #{id} not found."),
            Err(error) => error_reply(error),
        },
        ParsedCommand::Help => help_text(),
        ParsedCommand::Unknown => help_text(),
    };

    bot.send_message(msg.chat.id, reply).await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParsedCommand {
    Status,
    Tasks { page: u32 },
    Task { id: i64 },
    Help,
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
        "/help" | "/start" => ParsedCommand::Help,
        _ => ParsedCommand::Unknown,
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
