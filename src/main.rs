use clap::Parser;
use teldown::config::AppConfig;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _config = AppConfig::parse();
    Ok(())
}
