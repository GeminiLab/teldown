use clap::Parser;
use std::process::Command;
use teldown::config::AppConfigArgs;

#[cfg(unix)]
#[tokio::test]
async fn output_ownership_options_are_optional_and_independent() {
    for (args, uid, gid) in [
        (vec![], None, None),
        (vec!["--output-uid", "1001"], Some(1001), None),
        (vec!["--output-gid", "1002"], None, Some(1002)),
        (
            vec!["--output-uid", "0", "--output-gid", "0"],
            Some(0),
            Some(0),
        ),
    ] {
        let config = AppConfigArgs::try_parse_from(
            ["teldown", "--bot-token", "123:test"]
                .into_iter()
                .chain(args),
        )
        .expect("valid ownership arguments")
        .finalize()
        .await
        .unwrap();
        assert_eq!(config.output_uid, uid);
        assert_eq!(config.output_gid, gid);
    }
}

#[test]
fn rejects_invalid_output_owner_ids() {
    for flag in ["--output-uid", "--output-gid"] {
        for value in ["", "-1", "alice", "4294967295", "4294967296"] {
            assert!(
                AppConfigArgs::try_parse_from(["teldown", "--bot-token", "123:test", flag, value,])
                    .is_err(),
                "{flag} should reject {value:?}"
            );
        }
    }
}

#[test]
fn output_ownership_environment_and_cli_precedence() {
    const CHILD: &str = "TELDOWN_TEST_OUTPUT_OWNER_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let from_env = AppConfigArgs::try_parse_from(["teldown"]).unwrap();
        assert_eq!(from_env.output_uid, Some(1001));
        assert_eq!(from_env.output_gid, Some(1002));

        let overridden = AppConfigArgs::try_parse_from([
            "teldown",
            "--output-uid",
            "2001",
            "--output-gid",
            "2002",
        ])
        .unwrap();
        assert_eq!(overridden.output_uid, Some(2001));
        assert_eq!(overridden.output_gid, Some(2002));
        return;
    }

    // Isolate environment changes from other tests, without starting the bot.
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "output_ownership_environment_and_cli_precedence"])
        .env(CHILD, "1")
        .env("TELDOWN_OUTPUT_UID", "1001")
        .env("TELDOWN_OUTPUT_GID", "1002")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}
