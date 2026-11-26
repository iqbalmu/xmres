use std::io::Write;
use std::process::{Command, Stdio};

/// Copies `text` to the user's clipboard using OSC 52 (works over SSH/tmux/modern terminals)
/// and best-effort local system clipboard utilities (`wl-copy`, `xclip`, `xsel`, `pbcopy`).
pub fn copy_to_clipboard(text: &str) -> Result<&'static str, String> {
    if text.is_empty() {
        return Err("nothing to copy".to_string());
    }

    // 1. Try native OS clipboard command first for immediate local desktop integration.
    let system_copied = try_system_clipboard(text);

    // 2. Always emit OSC 52 as well so SSH / remote / kitty / Ghostty / WezTerm / Alacritty users get clipboard sync.
    let osc_ok = emit_osc52(text).is_ok();

    if system_copied {
        Ok("system clipboard")
    } else if osc_ok {
        Ok("terminal clipboard (OSC 52)")
    } else {
        Err("clipboard unavailable".to_string())
    }
}

fn try_system_clipboard(text: &str) -> bool {
    let candidates: &[(&str, &[&str])] = &[
        ("pbcopy", &[]),
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];

    for (bin, args) in candidates {
        let Ok(mut child) = Command::new(bin)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };

        if let Some(mut stdin) = child.stdin.take()
            && stdin.write_all(text.as_bytes()).is_ok()
        {
            drop(stdin);
            if let Ok(status) = child.wait()
                && status.success()
            {
                return true;
            }
        }
    }
    false
}

fn emit_osc52(text: &str) -> std::io::Result<()> {
    let b64 = base64_encode(text.as_bytes());
    let mut stdout = std::io::stdout();
    // OSC 52 ; c ; <base64> BEL
    write!(stdout, "\x1b]52;c;{b64}\x07")?;
    stdout.flush()
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
