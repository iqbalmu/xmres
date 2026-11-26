use std::path::PathBuf;

use anyhow::Result;

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();

    if args.len() <= 1 {
        xmres_tui::run(None).await?;
    } else if args.len() == 2 && is_directory_arg(&args[1]) {
        xmres_tui::run(Some(PathBuf::from(&args[1]))).await?;
    } else if args[1] == "open" {
        let target = args.get(2).map(PathBuf::from);
        xmres_tui::run(target).await?;
    } else {
        let code = xmres_cli::run().await?;
        if code != 0 {
            std::process::exit(code);
        }
    }
    Ok(())
}

fn is_directory_arg(arg: &str) -> bool {
    !arg.starts_with('-') && std::path::Path::new(arg).is_dir()
}
