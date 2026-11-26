use std::path::PathBuf;

use anyhow::Result;

const CLI_SUBCOMMANDS: [&str; 10] = [
    "init", "request", "test", "run", "workflow", "import", "history", "secret", "env", "help",
];

#[derive(Debug, PartialEq, Eq)]
enum DispatchMode {
    Tui {
        project: Option<PathBuf>,
        no_color: bool,
    },
    Cli,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();

    match classify_args(&args[1..]) {
        DispatchMode::Tui { project, no_color } => {
            if no_color {
                // SAFETY: called before spawning any worker tasks inside TUI.
                unsafe { std::env::set_var("NO_COLOR", "1") };
            }
            xmres_tui::run(project).await?;
        }
        DispatchMode::Cli => {
            let code = xmres_cli::run().await?;
            if code != 0 {
                std::process::exit(code);
            }
        }
    }
    Ok(())
}

fn classify_args(args: &[String]) -> DispatchMode {
    let mut no_color = false;
    let mut project_flag: Option<PathBuf> = None;
    let mut positional: Vec<&str> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--no-color" => {
                no_color = true;
                i += 1;
            }
            "--project" => {
                if let Some(val) = args.get(i + 1) {
                    project_flag = Some(PathBuf::from(val));
                    i += 2;
                } else {
                    return DispatchMode::Cli;
                }
            }
            s if s.starts_with("--project=") => {
                project_flag = Some(PathBuf::from(&s["--project=".len()..]));
                i += 1;
            }
            "-h" | "--help" | "-V" | "--version" => return DispatchMode::Cli,
            s if s.starts_with('-') => return DispatchMode::Cli,
            _ => {
                positional.push(arg);
                i += 1;
            }
        }
    }

    if positional.is_empty() {
        return DispatchMode::Tui {
            project: project_flag,
            no_color,
        };
    }

    let first = positional[0];

    // Known CLI subcommands ALWAYS win over matching directory names in CWD.
    if CLI_SUBCOMMANDS.contains(&first) {
        return DispatchMode::Cli;
    }

    if first == "open" {
        let target = positional
            .get(1)
            .map(PathBuf::from)
            .or(project_flag);
        return DispatchMode::Tui {
            project: target,
            no_color,
        };
    }

    if positional.len() == 1 && std::path::Path::new(first).is_dir() {
        return DispatchMode::Tui {
            project: Some(PathBuf::from(first)),
            no_color,
        };
    }

    DispatchMode::Cli
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_strings(slice: &[&str]) -> Vec<String> {
        slice.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn cli_subcommands_never_collide_with_cwd_directories() {
        assert_eq!(classify_args(&to_strings(&["test"])), DispatchMode::Cli);
        assert_eq!(classify_args(&to_strings(&["env", "list"])), DispatchMode::Cli);
        assert_eq!(classify_args(&to_strings(&["--help"])), DispatchMode::Cli);
    }

    #[test]
    fn supports_tui_open_project_flag_and_no_color() {
        assert_eq!(
            classify_args(&to_strings(&[])),
            DispatchMode::Tui {
                project: None,
                no_color: false,
            }
        );
        assert_eq!(
            classify_args(&to_strings(&["--no-color", "--project", "/tmp/demo"])),
            DispatchMode::Tui {
                project: Some(PathBuf::from("/tmp/demo")),
                no_color: true,
            }
        );
        assert_eq!(
            classify_args(&to_strings(&["open", "/tmp/demo"])),
            DispatchMode::Tui {
                project: Some(PathBuf::from("/tmp/demo")),
                no_color: false,
            }
        );
    }
}
