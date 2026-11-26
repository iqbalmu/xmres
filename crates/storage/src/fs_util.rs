use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::Result;

/// Returns the per-user configuration directory for `xmres`.
pub fn config_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("xmres");
    }

    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
        .unwrap_or_else(|| std::env::temp_dir().join(format!("xmres-{}", std::process::id())));
    base.join("xmres")
}

/// Atomically writes `bytes` to `path` via a temp file in the same directory and `fs::rename`.
/// When `private_0600` is true on Unix, the file is created with mode `0600` before writing.
pub fn atomic_write(path: &Path, bytes: &[u8], private_0600: bool) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("xmres");
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{pid}.{nanos}"));

    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        if private_0600 {
            opts.mode(0o600);
        }
        opts.open(&tmp_path)?
    };
    #[cfg(not(unix))]
    let mut file = {
        let _ = private_0600;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?
    };

    if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e.into());
    }
    drop(file);

    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e.into());
    }
    Ok(())
}
