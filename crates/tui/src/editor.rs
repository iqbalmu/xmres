use std::io::Write;
use std::process::Command;

use anyhow::{Context, Result};

/// Resolves the editor command from `$VISUAL`, `$EDITOR`, or common installed editors.
fn resolve_editor_command() -> String {
    for var in ["VISUAL", "EDITOR"] {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            return val;
        }
    }
    for candidate in ["nvim", "vim", "nano", "vi"] {
        if command_in_path(candidate) {
            return candidate.to_string();
        }
    }
    "vi".to_string()
}

fn command_in_path(bin: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| {
        let full = dir.join(bin);
        full.is_file()
    })
}

/// Opens `initial_content` in the user's `$VISUAL` or `$EDITOR` (falling back to installed editors)
/// and returns the edited text.
pub fn edit_in_external_editor(initial_content: &str, extension: &str) -> Result<String> {
    let editor = resolve_editor_command();

    let mut path = std::env::temp_dir();
    path.push(format!("xmres-edit-{}.{extension}", std::process::id()));

    {
        let mut file = std::fs::File::create(&path)
            .with_context(|| format!("failed to create temp file {}", path.display()))?;
        file.write_all(initial_content.as_bytes())?;
    }

    let mut parts = editor.split_whitespace();
    let bin = parts.next().unwrap_or("vi");
    let args: Vec<&str> = parts.collect();

    let status = Command::new(bin).args(args).arg(&path).status();
    let status = match status {
        Ok(s) => s,
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            return Err(e).with_context(|| format!("failed to launch editor `{editor}`"));
        }
    };

    if !status.success() {
        let _ = std::fs::remove_file(&path);
        anyhow::bail!("editor `{editor}` exited with status {status}");
    }

    let updated = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read edited file {}", path.display()))?;
    let _ = std::fs::remove_file(&path);
    Ok(updated)
}
