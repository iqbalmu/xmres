use anyhow::Result;

#[tokio::main]
async fn main() -> Result<()> {
    // Launch TUI when invoked with no arguments; otherwise run CLI.
    if std::env::args_os().len() <= 1 {
        xmres_tui::run().await?;
    } else {
        let code = xmres_cli::run().await?;
        if code != 0 {
            std::process::exit(code);
        }
    }
    Ok(())
}
