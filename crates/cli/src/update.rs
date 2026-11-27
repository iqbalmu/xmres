//! Self-update command (`xmres update`) via GitHub Releases with Cargo fallback.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

const REPO: &str = "iqbalmu/xmres";
const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

pub async fn run_update(target_version: Option<String>, check_only: bool) -> Result<i32> {
    let client = reqwest::Client::builder()
        .user_agent(format!("xmres/{CURRENT_VERSION}"))
        .build()?;

    let release_url = match &target_version {
        Some(tag) => {
            let normalized = if tag.starts_with('v') {
                tag.clone()
            } else {
                format!("v{tag}")
            };
            format!("https://api.github.com/repos/{REPO}/releases/tags/{normalized}")
        }
        None => format!("https://api.github.com/repos/{REPO}/releases/latest"),
    };

    let resp = client
        .get(&release_url)
        .send()
        .await
        .context("failed querying GitHub releases")?;
    if !resp.status().is_success() {
        bail!(
            "GitHub API returned {} for {}",
            resp.status(),
            release_url
        );
    }

    let release: GithubRelease = resp
        .json()
        .await
        .context("failed parsing GitHub release JSON")?;
    let latest_ver = release.tag_name.trim_start_matches('v');

    if target_version.is_none() && !is_newer_version(CURRENT_VERSION, latest_ver) {
        println!("xmres is already up to date (v{CURRENT_VERSION})");
        return Ok(0);
    }

    println!(
        "Update available: v{CURRENT_VERSION} -> {}",
        release.tag_name
    );
    if check_only {
        return Ok(0);
    }

    if let Some(target_triple) = current_target_triple() {
        let expected_asset = format!("xmres-{target_triple}.tar.gz");
        if let Some(asset) = release.assets.iter().find(|a| a.name == expected_asset) {
            return download_and_replace(&client, &asset.browser_download_url, &release.tag_name)
                .await;
        }
    }

    // Fallback to cargo install if no prebuilt asset exists for this release/platform.
    println!(
        "No prebuilt binary asset found for this platform in {}; falling back to `cargo install`...",
        release.tag_name
    );
    let status = Command::new("cargo")
        .args([
            "install",
            "--git",
            &format!("https://github.com/{REPO}.git"),
            "--tag",
            &release.tag_name,
            "--force",
        ])
        .status()
        .context("failed running `cargo install` (is Rust/Cargo installed?)")?;
    if !status.success() {
        bail!("`cargo install` failed with status {status}");
    }
    println!("Updated xmres to {}", release.tag_name);
    Ok(0)
}

async fn download_and_replace(
    client: &reqwest::Client,
    url: &str,
    tag_name: &str,
) -> Result<i32> {
    println!("Downloading {url}...");
    let bytes = client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;

    let tmp = tempfile::tempdir()?;
    let archive_path = tmp.path().join("xmres.tar.gz");
    std::fs::write(&archive_path, &bytes)?;

    let extract_status = Command::new("tar")
        .args(["-xzf"])
        .arg(&archive_path)
        .arg("-C")
        .arg(tmp.path())
        .status()
        .context("failed invoking `tar` to extract release archive")?;
    if !extract_status.success() {
        bail!("`tar` extraction failed with status {extract_status}");
    }

    let extracted_bin = tmp.path().join("xmres");
    if !extracted_bin.exists() {
        bail!("release archive did not contain `xmres` binary");
    }

    let current_exe = std::env::current_exe().context("failed locating current executable")?;
    replace_executable(&extracted_bin, &current_exe)?;
    println!("Updated xmres to {tag_name} at {}", current_exe.display());
    Ok(0)
}

fn replace_executable(src: &Path, dst: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(src)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(src, perms)?;
    }

    let parent = dst.parent().context("executable has no parent directory")?;
    let staged = parent.join(format!(".xmres-update-{}.tmp", std::process::id()));
    std::fs::copy(src, &staged).with_context(|| {
        format!(
            "failed staging update binary to {} (check write permissions)",
            staged.display()
        )
    })?;
    if let Err(e) = std::fs::rename(&staged, dst) {
        let _ = std::fs::remove_file(&staged);
        return Err(e).with_context(|| format!("failed replacing {}", dst.display()));
    }
    Ok(())
}

fn current_target_triple() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-gnu"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        _ => None,
    }
}

/// Compares semantic versions (`MAJOR.MINOR.PATCH`), ignoring any `-prerelease` suffix.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let parse = |s: &str| -> (u64, u64, u64) {
        let core = s.trim().trim_start_matches('v').split('-').next().unwrap_or("");
        let mut parts = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
        (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        )
    };
    parse(candidate) > parse(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions_correctly() {
        assert!(is_newer_version("0.2.0", "0.2.1"));
        assert!(is_newer_version("0.2.0", "v0.3.0"));
        assert!(is_newer_version("0.2.0", "1.0.0"));
        assert!(!is_newer_version("0.2.0", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
    }
}
