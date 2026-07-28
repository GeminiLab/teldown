use crate::config::ShutdownBotApiAction;
use anyhow::Context;
use teloxide::prelude::*;

pub fn bot_api_shutdown_method(action: ShutdownBotApiAction) -> Option<&'static str> {
    match action {
        ShutdownBotApiAction::None => None,
        ShutdownBotApiAction::Close => Some("close"),
        ShutdownBotApiAction::Logout => Some("logOut"),
    }
}

pub async fn wait_for_shutdown_signal() -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};

        let mut sigterm = signal(SignalKind::terminate()).context("install SIGTERM handler")?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result.context("listen for Ctrl-C")?,
            _ = sigterm.recv() => {}
        }
    }

    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await.context("listen for Ctrl-C")?;
    }

    Ok(())
}

pub async fn run_bot_api_shutdown_action(
    bot: &Bot,
    action: ShutdownBotApiAction,
) -> anyhow::Result<()> {
    match action {
        ShutdownBotApiAction::None => {
            tracing::info!("bot API shutdown action skipped");
            Ok(())
        }
        ShutdownBotApiAction::Close => {
            tracing::info!(method = "close", "calling Bot API shutdown method");
            bot.close().await.context("Bot API close failed")?;
            tracing::info!(method = "close", "Bot API shutdown method completed");
            Ok(())
        }
        ShutdownBotApiAction::Logout => {
            tracing::warn!(
                method = "logOut",
                "calling Bot API logout; local Bot API server may remove bot state"
            );
            bot.log_out().await.context("Bot API logOut failed")?;
            tracing::info!(method = "logOut", "Bot API shutdown method completed");
            Ok(())
        }
    }
}
