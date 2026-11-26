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
    std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file())
}

/// Splits a shell-like command string respecting single and double quotes.
fn split_editor_args(cmd: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in cmd.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
        } else if ch == '\\' && quote != Some('\'') {
            escaped = true;
        } else if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

/// Opens `initial_content` in the user's `$VISUAL` or `$EDITOR` using a secure temporary file
/// and returns the edited text.
pub fn edit_in_external_editor(initial_content: &str, extension: &str) -> Result<String> {
    let editor = resolve_editor_command();
    let mut tmp = tempfile::Builder::new()
        .prefix("xmres-edit-")
        .suffix(&format!(".{extension}"))
        .tempfile()
        .context("failed to create secure temporary editor file")?;

    tmp.write_all(initial_content.as_bytes())?;
    tmp.flush()?;
    let path = tmp.into_temp_path();

    let parts = split_editor_args(&editor);
    let bin = parts.first().map(String::as_str).unwrap_or("vi");
    let args = if parts.len() > 1 { &parts[1..] } else { &[] };

    let status = Command::new(bin)
        .args(args)
        .arg(&path)
        .status()
        .with_context(|| format!("failed to launch editor `{editor}`"))?;

    if !status.success() {
        anyhow::bail!("editor `{editor}` exited with status {status}");
    }

    let updated = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read edited file {}", path.display()))?;
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_quoted_editor_commands() {
        assert_eq!(
            split_editor_args(r#""/Applications/My Editor/bin/ed" --wait -n"#),
            vec!["/Applications/My Editor/bin/ed", "--wait", "-n"]
        );
    }
}
