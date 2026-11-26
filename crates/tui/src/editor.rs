use std::io::Write;
use std::process::Command;

use anyhow::{Context, Result};

/// Opens `initial_content` in the user's `$VISUAL` or `$EDITOR` (falling back to `vi`)
/// and returns the edited text.
pub fn edit_in_external_editor(initial_content: &str, extension: &str) -> Result<String> {
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".to_string());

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
    let _ = std::fs::remove_file(&path);
    Ok(updated)
}
