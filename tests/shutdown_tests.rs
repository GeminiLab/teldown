use teldown::config::ShutdownBotApiAction;
use teldown::shutdown::bot_api_shutdown_method;

#[test]
fn maps_shutdown_actions_to_bot_api_methods() {
    assert_eq!(bot_api_shutdown_method(ShutdownBotApiAction::None), None);
    assert_eq!(
        bot_api_shutdown_method(ShutdownBotApiAction::Close),
        Some("close")
    );
    assert_eq!(
        bot_api_shutdown_method(ShutdownBotApiAction::Logout),
        Some("logOut")
    );
}
