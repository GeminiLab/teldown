use crate::commands::{
    format_status, format_task_detail, format_task_list, help_text, in_page_icon, load_status,
    load_task_detail, load_task_page, retry_failed_task, TaskDetail, TaskPage,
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

    let now = Utc::now().timestamp();
    for candidate in candidates {
        match insert_task(&pool, candidate_to_new_task(candidate, now)).await {
            Ok(task) => {
                tracing::info!(task_id = task.id, "added download task");
            }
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

    if should_reply_after_adding_tasks() {
        bot.send_message(msg.chat.id, "Added download task(s).")
            .await?;
    }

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
                    Some(task_detail_keyboard(&detail)),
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
        CallbackAction::TasksNav { page, mode } => match load_task_page(&pool, user_id, page).await
        {
            Ok(task_page) => {
                edit_or_send_callback(
                    &bot,
                    &query,
                    format_task_list(&task_page),
                    Some(task_page_keyboard_with_mode(&task_page, mode)),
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
                        Some(task_detail_keyboard(&detail)),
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
    TasksNav { page: u32, mode: TaskNavigationMode },
    Retry { id: i64 },
    Noop,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskNavigationMode {
    Main,
    BackwardMenu,
    ForwardMenu,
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

    if kind == "tasks_nav" {
        let mut parts = value.split(':');
        let Some(direction) = parts.next() else {
            return CallbackAction::Unknown;
        };
        let Some(page) = parts.next().and_then(|value| value.parse().ok()) else {
            return CallbackAction::Unknown;
        };
        if parts.next().is_some() {
            return CallbackAction::Unknown;
        }
        let mode = match direction {
            "back" => TaskNavigationMode::BackwardMenu,
            "fwd" => TaskNavigationMode::ForwardMenu,
            _ => return CallbackAction::Unknown,
        };
        return CallbackAction::TasksNav { page, mode };
    }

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
    bot.send_message(chat_id, format_task_detail(detail))
        .reply_markup(task_detail_keyboard(detail))
        .await?;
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

fn task_page_keyboard(page: &TaskPage) -> InlineKeyboardMarkup {
    task_page_keyboard_with_mode(page, TaskNavigationMode::Main)
}

fn task_page_keyboard_with_mode(page: &TaskPage, mode: TaskNavigationMode) -> InlineKeyboardMarkup {
    let mut rows = Vec::new();
    let task_buttons = page
        .tasks
        .iter()
        .enumerate()
        .filter_map(|(index, task)| Some(task_button(task.id, in_page_icon(index)?)))
        .collect::<Vec<_>>();
    if !task_buttons.is_empty() {
        rows.push(task_buttons);
    }

    rows.push(task_navigation_row(page, mode));
    InlineKeyboardMarkup::new(rows)
}

fn task_navigation_row(page: &TaskPage, mode: TaskNavigationMode) -> Vec<InlineKeyboardButton> {
    match mode {
        TaskNavigationMode::Main => vec![
            InlineKeyboardButton::callback("⏪", format!("tasks_nav:back:{}", page.page)),
            nav_button("🔟", page, -10),
            nav_button("◀️", page, -1),
            InlineKeyboardButton::callback(page.page.to_string(), format!("tasks:{}", page.page)),
            nav_button("▶️", page, 1),
            nav_button("🔟", page, 10),
            InlineKeyboardButton::callback("⏩", format!("tasks_nav:fwd:{}", page.page)),
        ],
        TaskNavigationMode::BackwardMenu => vec![
            InlineKeyboardButton::callback("⏮", "tasks:1"),
            nav_button("-10K", page, -10000),
            nav_button("-1K", page, -1000),
            nav_button("-100", page, -100),
            InlineKeyboardButton::callback(page.page.to_string(), format!("tasks:{}", page.page)),
        ],
        TaskNavigationMode::ForwardMenu => vec![
            InlineKeyboardButton::callback(page.page.to_string(), format!("tasks:{}", page.page)),
            nav_button("+100", page, 100),
            nav_button("+1K", page, 1000),
            nav_button("+10K", page, 10000),
            InlineKeyboardButton::callback("⏭", format!("tasks:{}", page.total_pages)),
        ],
    }
}

fn nav_button(text: &str, page: &TaskPage, delta: i32) -> InlineKeyboardButton {
    InlineKeyboardButton::callback(text, format!("tasks:{}", page_delta(page, delta)))
}

fn page_delta(page: &TaskPage, delta: i32) -> u32 {
    let target = i64::from(page.page) + i64::from(delta);
    target.clamp(1, i64::from(page.total_pages)) as u32
}

fn task_detail_keyboard(detail: &TaskDetail) -> InlineKeyboardMarkup {
    let mut buttons = vec![
        InlineKeyboardButton::callback("🔄", format!("task:{}", detail.task.id)),
        InlineKeyboardButton::callback("📋", format!("tasks:{}", detail.page)),
    ];

    if detail.task.status == crate::db::TaskStatus::Failed {
        buttons.push(InlineKeyboardButton::callback(
            "🔁",
            format!("retry:{}", detail.task.id),
        ));
    }

    InlineKeyboardMarkup::new(vec![buttons])
}

fn task_button(task_id: i64, text: &str) -> InlineKeyboardButton {
    InlineKeyboardButton::callback(text, format!("task:{task_id}"))
}

fn should_reply_after_adding_tasks() -> bool {
    false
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
    use super::{
        parse_callback_data, should_reply_after_adding_tasks, should_reply_to_unsupported,
        task_detail_keyboard, task_page_keyboard, task_page_keyboard_with_mode, CallbackAction,
        TaskNavigationMode,
    };
    use crate::commands::{TaskDetail, TaskPage};
    use crate::db::{TaskRecord, TaskStatus, TaskSummary};
    use teloxide::types::InlineKeyboardButtonKind;

    #[test]
    fn private_unsupported_message_gets_reply() {
        assert!(should_reply_to_unsupported(true));
    }

    #[test]
    fn group_unsupported_message_stays_silent() {
        assert!(!should_reply_to_unsupported(false));
    }

    #[test]
    fn added_tasks_do_not_get_acknowledgement_replies() {
        assert!(!should_reply_after_adding_tasks());
    }

    #[test]
    fn task_page_keyboard_has_task_row_then_navigation_row() {
        let page = TaskPage {
            tasks: vec![
                task(11, TaskStatus::Queued),
                task(12, TaskStatus::Completed),
            ],
            summary: TaskSummary {
                queued: 1,
                completed: 1,
                ..TaskSummary::default()
            },
            page: 1,
            total_pages: 3,
        };

        let keyboard = task_page_keyboard(&page);

        assert_eq!(keyboard.inline_keyboard.len(), 2);
        assert_eq!(keyboard.inline_keyboard[0].len(), 2);
        assert_eq!(keyboard.inline_keyboard[0][0].text, "❶");
        assert_eq!(keyboard.inline_keyboard[0][1].text, "❷");
        assert_callback_data(&keyboard.inline_keyboard[0][0].kind, "task:11");
        assert_callback_data(&keyboard.inline_keyboard[0][1].kind, "task:12");
        assert_eq!(keyboard.inline_keyboard[1].len(), 7);
        assert_eq!(
            keyboard.inline_keyboard[1]
                .iter()
                .map(|button| button.text.as_str())
                .collect::<Vec<_>>(),
            vec!["⏪", "🔟", "◀️", "1", "▶️", "🔟", "⏩"]
        );
        assert_callback_data(&keyboard.inline_keyboard[1][0].kind, "tasks_nav:back:1");
        assert_callback_data(&keyboard.inline_keyboard[1][1].kind, "tasks:1");
        assert_callback_data(&keyboard.inline_keyboard[1][2].kind, "tasks:1");
        assert_callback_data(&keyboard.inline_keyboard[1][3].kind, "tasks:1");
        assert_callback_data(&keyboard.inline_keyboard[1][4].kind, "tasks:2");
        assert_callback_data(&keyboard.inline_keyboard[1][5].kind, "tasks:3");
        assert_callback_data(&keyboard.inline_keyboard[1][6].kind, "tasks_nav:fwd:1");
    }

    #[test]
    fn task_page_backward_menu_replaces_navigation_row() {
        let page = TaskPage {
            tasks: vec![task(11, TaskStatus::Queued)],
            summary: TaskSummary {
                queued: 1,
                ..TaskSummary::default()
            },
            page: 2345,
            total_pages: 5000,
        };

        let keyboard = task_page_keyboard_with_mode(&page, TaskNavigationMode::BackwardMenu);

        assert_eq!(keyboard.inline_keyboard.len(), 2);
        assert_eq!(keyboard.inline_keyboard[0][0].text, "❶");
        assert_eq!(
            keyboard.inline_keyboard[1]
                .iter()
                .map(|button| button.text.as_str())
                .collect::<Vec<_>>(),
            vec!["⏮", "-10K", "-1K", "-100", "2345"]
        );
        assert_callback_data(&keyboard.inline_keyboard[1][0].kind, "tasks:1");
        assert_callback_data(&keyboard.inline_keyboard[1][1].kind, "tasks:1");
        assert_callback_data(&keyboard.inline_keyboard[1][2].kind, "tasks:1345");
        assert_callback_data(&keyboard.inline_keyboard[1][3].kind, "tasks:2245");
        assert_callback_data(&keyboard.inline_keyboard[1][4].kind, "tasks:2345");
    }

    #[test]
    fn task_page_forward_menu_replaces_navigation_row() {
        let page = TaskPage {
            tasks: vec![task(11, TaskStatus::Queued)],
            summary: TaskSummary {
                queued: 1,
                ..TaskSummary::default()
            },
            page: 2345,
            total_pages: 5000,
        };

        let keyboard = task_page_keyboard_with_mode(&page, TaskNavigationMode::ForwardMenu);

        assert_eq!(keyboard.inline_keyboard.len(), 2);
        assert_eq!(keyboard.inline_keyboard[0][0].text, "❶");
        assert_eq!(
            keyboard.inline_keyboard[1]
                .iter()
                .map(|button| button.text.as_str())
                .collect::<Vec<_>>(),
            vec!["2345", "+100", "+1K", "+10K", "⏭"]
        );
        assert_callback_data(&keyboard.inline_keyboard[1][0].kind, "tasks:2345");
        assert_callback_data(&keyboard.inline_keyboard[1][1].kind, "tasks:2445");
        assert_callback_data(&keyboard.inline_keyboard[1][2].kind, "tasks:3345");
        assert_callback_data(&keyboard.inline_keyboard[1][3].kind, "tasks:5000");
        assert_callback_data(&keyboard.inline_keyboard[1][4].kind, "tasks:5000");
    }

    #[test]
    fn parses_tasks_navigation_menu_callbacks() {
        assert_eq!(
            parse_callback_data("tasks_nav:back:12"),
            CallbackAction::TasksNav {
                page: 12,
                mode: TaskNavigationMode::BackwardMenu,
            }
        );
        assert_eq!(
            parse_callback_data("tasks_nav:fwd:12"),
            CallbackAction::TasksNav {
                page: 12,
                mode: TaskNavigationMode::ForwardMenu,
            }
        );
    }

    #[test]
    fn task_detail_keyboard_has_refresh_and_list_buttons() {
        let detail = TaskDetail {
            task: task(11, TaskStatus::Queued),
            latest_error: None,
            page: 2,
        };

        let keyboard = task_detail_keyboard(&detail);

        assert_eq!(keyboard.inline_keyboard.len(), 1);
        assert_eq!(keyboard.inline_keyboard[0].len(), 2);
        assert_eq!(keyboard.inline_keyboard[0][0].text, "🔄");
        assert_eq!(keyboard.inline_keyboard[0][1].text, "📋");
        assert_callback_data(&keyboard.inline_keyboard[0][0].kind, "task:11");
        assert_callback_data(&keyboard.inline_keyboard[0][1].kind, "tasks:2");
    }

    #[test]
    fn failed_task_detail_keyboard_adds_retry_button() {
        let detail = TaskDetail {
            task: task(11, TaskStatus::Failed),
            latest_error: None,
            page: 2,
        };

        let keyboard = task_detail_keyboard(&detail);

        assert_eq!(keyboard.inline_keyboard[0].len(), 3);
        assert_eq!(keyboard.inline_keyboard[0][2].text, "🔁");
        assert_callback_data(&keyboard.inline_keyboard[0][2].kind, "retry:11");
    }

    fn assert_callback_data(kind: &InlineKeyboardButtonKind, expected: &str) {
        match kind {
            InlineKeyboardButtonKind::CallbackData(actual) => assert_eq!(actual, expected),
            other => panic!("expected callback data, got {other:?}"),
        }
    }

    fn task(id: i64, status: TaskStatus) -> TaskRecord {
        TaskRecord {
            id,
            added_by_user_id: 100,
            added_by_username: Some("alice".to_string()),
            added_by_display_name: "Alice".to_string(),
            chat_id: 100,
            message_id: id,
            media_group_id: None,
            forward_origin_type: None,
            forward_origin_id: None,
            forward_origin_name: None,
            telegram_file_id: format!("file-{id}"),
            telegram_file_unique_id: format!("unique-{id}"),
            media_kind: "video".to_string(),
            mime_type: Some("video/mp4".to_string()),
            original_file_name: Some(format!("clip-{id}.mp4")),
            file_size: Some(1024),
            status,
            output_dir: None,
            output_file_name: None,
            output_path: None,
            downloaded_bytes: 0,
            retry_count: 0,
            next_retry_at: None,
            created_at: id,
            started_at: None,
            completed_at: None,
            updated_at: id,
        }
    }
}
