use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use thiserror::Error;
use xmres_core::{AssertionResult, ExecutionResult, SecretRef, SecretSource};

pub type Result<T> = std::result::Result<T, SecretError>;

#[derive(Debug, Error)]
pub enum SecretError {
    #[error("keyring error: {0}")]
    Keyring(String),

    #[error("secret file I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("secret serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

pub trait SecretStore: Send + Sync {
    fn resolve(&self, env_name: &str, name: &str, secret_ref: &SecretRef)
    -> Result<Option<String>>;
    fn set_local(&self, env_name: &str, name: &str, value: &str) -> Result<()>;
    fn set_keyring(&self, env_name: &str, name: &str, value: &str) -> Result<()>;
    fn rename_env(&self, old_env: &str, new_env: &str) -> Result<()>;
    fn delete_env(&self, env_name: &str) -> Result<()>;
    fn remove_local(&self, env_name: &str, name: &str) -> Result<()>;
}

#[derive(Debug, Clone)]
pub struct CompositeSecretStore {
    local_file: PathBuf,
}

impl CompositeSecretStore {
    pub fn new(xmres_dir: impl Into<PathBuf>) -> Self {
        Self {
            local_file: xmres_dir.into().join(".secrets.local"),
        }
    }

    fn env_lookup(lookup_key: &str) -> Option<String> {
        let prefixed = format!(
            "XMRES_SECRET_{}",
            lookup_key.to_ascii_uppercase().replace(['-', '.'], "_")
        );
        std::env::var(&prefixed)
            .ok()
            .or_else(|| std::env::var(lookup_key).ok())
            .filter(|v| !v.is_empty())
    }

    fn keyring_lookup(env_name: &str, lookup_key: &str) -> Result<Option<String>> {
        let account = format!("{env_name}:{lookup_key}");
        let entry = keyring::Entry::new("xmres", &account)
            .map_err(|e| SecretError::Keyring(e.to_string()))?;
        match entry.get_password() {
            Ok(pw) if !pw.is_empty() => Ok(Some(pw)),
            Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(SecretError::Keyring(e.to_string())),
        }
    }

    fn read_local_map(&self) -> Result<BTreeMap<String, BTreeMap<String, String>>> {
        if !self.local_file.exists() {
            return Ok(BTreeMap::new());
        }
        let raw = fs::read_to_string(&self.local_file)?;
        if raw.trim().is_empty() {
            return Ok(BTreeMap::new());
        }
        Ok(serde_json::from_str(&raw)?)
    }

    fn write_local_map(&self, map: &BTreeMap<String, BTreeMap<String, String>>) -> Result<()> {
        let content = serde_json::to_string_pretty(map)?;
        write_private_atomic(&self.local_file, content.as_bytes())
    }

    fn file_lookup(&self, env_name: &str, lookup_key: &str) -> Result<Option<String>> {
        let map = self.read_local_map()?;
        Ok(map
            .get(env_name)
            .and_then(|vars| vars.get(lookup_key))
            .cloned())
    }
}

impl SecretStore for CompositeSecretStore {
    fn resolve(
        &self,
        env_name: &str,
        name: &str,
        secret_ref: &SecretRef,
    ) -> Result<Option<String>> {
        let lookup_key = secret_ref.key.as_deref().unwrap_or(name);
        match secret_ref.source {
            SecretSource::Env => Ok(Self::env_lookup(lookup_key)),
            SecretSource::Keyring => Self::keyring_lookup(env_name, lookup_key),
            SecretSource::File => self.file_lookup(env_name, lookup_key),
            SecretSource::Auto => {
                if let Some(v) = Self::env_lookup(lookup_key) {
                    return Ok(Some(v));
                }
                if let Ok(Some(v)) = Self::keyring_lookup(env_name, lookup_key) {
                    return Ok(Some(v));
                }
                self.file_lookup(env_name, lookup_key)
            }
        }
    }

    fn set_local(&self, env_name: &str, name: &str, value: &str) -> Result<()> {
        let mut map = self.read_local_map()?;
        map.entry(env_name.to_string())
            .or_default()
            .insert(name.to_string(), value.to_string());
        self.write_local_map(&map)
    }

    fn set_keyring(&self, env_name: &str, name: &str, value: &str) -> Result<()> {
        let account = format!("{env_name}:{name}");
        let entry = keyring::Entry::new("xmres", &account)
            .map_err(|e| SecretError::Keyring(e.to_string()))?;
        entry
            .set_password(value)
            .map_err(|e| SecretError::Keyring(e.to_string()))
    }

    fn rename_env(&self, old_env: &str, new_env: &str) -> Result<()> {
        if old_env == new_env {
            return Ok(());
        }
        let mut map = self.read_local_map()?;
        if let Some(old_entries) = map.remove(old_env) {
            let target = map.entry(new_env.to_string()).or_default();
            for (k, v) in old_entries {
                target.entry(k).or_insert(v);
            }
            self.write_local_map(&map)?;
        }
        Ok(())
    }

    fn delete_env(&self, env_name: &str) -> Result<()> {
        let mut map = self.read_local_map()?;
        if map.remove(env_name).is_some() {
            self.write_local_map(&map)?;
        }
        Ok(())
    }

    fn remove_local(&self, env_name: &str, name: &str) -> Result<()> {
        let mut map = self.read_local_map()?;
        if let Some(vars) = map.get_mut(env_name)
            && vars.remove(name).is_some()
        {
            if vars.is_empty() {
                map.remove(env_name);
            }
            self.write_local_map(&map)?;
        }
        Ok(())
    }
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("secrets");
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{pid}.{nanos}"));

    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp_path)?
    };
    #[cfg(not(unix))]
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)?;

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

/// Replaces known secret values (including URL-encoded and Base64 variants) in arbitrary text with `***`.
pub fn mask_secrets(input: &str, secret_values: &[&str]) -> String {
    if input.is_empty() || secret_values.is_empty() {
        return input.to_string();
    }

    let mut needles: Vec<String> = Vec::new();
    for secret in secret_values {
        if secret.is_empty() {
            continue;
        }
        needles.push((*secret).to_string());

        let url_enc = url_percent_encode(secret);
        if url_enc != *secret {
            needles.push(url_enc);
        }
        let form_enc = form_url_encode(secret);
        if form_enc != *secret {
            needles.push(form_enc);
        }
        // Only mask base64 for secrets >= 4 bytes to avoid accidental short-token collisions.
        if secret.len() >= 4 {
            needles.push(base64_encode(secret.as_bytes()));
        }
    }

    // Longest first so shorter secrets cannot partially corrupt longer ones.
    needles.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    needles.dedup();

    let mut masked = input.to_string();
    for needle in &needles {
        if !needle.is_empty() {
            masked = masked.replace(needle, "***");
        }
    }
    masked
}

const SENSITIVE_HEADERS: [&str; 5] = [
    "authorization",
    "proxy-authorization",
    "x-api-key",
    "cookie",
    "set-cookie",
];

pub fn is_sensitive_header(name: &str) -> bool {
    SENSITIVE_HEADERS
        .iter()
        .any(|h| name.eq_ignore_ascii_case(h))
}

/// Masks sensitive headers and any explicit secret values in header pairs.
pub fn mask_headers(headers: &[(String, String)], secret_values: &[&str]) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(k, v)| {
            if is_sensitive_header(k) {
                (k.clone(), "***".to_string())
            } else {
                (k.clone(), mask_secrets(v, secret_values))
            }
        })
        .collect()
}

/// Masks secret values in assertion expressions and messages.
pub fn mask_assertions(
    assertions: &[AssertionResult],
    secret_values: &[&str],
) -> Vec<AssertionResult> {
    assertions
        .iter()
        .map(|a| AssertionResult {
            expression: mask_secrets(&a.expression, secret_values),
            passed: a.passed,
            message: mask_secrets(&a.message, secret_values),
        })
        .collect()
}

/// Produces a copy of an `ExecutionResult` with all secret values and sensitive headers redacted.
pub fn mask_execution_result(
    result: &ExecutionResult,
    secret_values: &[&str],
) -> ExecutionResult {
    let mut masked = result.clone();
    masked.resolved_url = mask_secrets(&result.resolved_url, secret_values);
    masked.error = result
        .error
        .as_deref()
        .map(|e| mask_secrets(e, secret_values));
    masked.assertions = mask_assertions(&result.assertions, secret_values);
    if let Some(resp) = &mut masked.response {
        resp.headers = mask_headers(&resp.headers, secret_values);
        resp.cookies = resp
            .cookies
            .iter()
            .map(|_| "***".to_string())
            .collect();
        if !secret_values.is_empty()
            && let Ok(text) = std::str::from_utf8(&resp.body)
        {
            let m = mask_secrets(text, secret_values);
            resp.body = m.into_bytes();
        }
    }
    masked
}

fn url_percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn form_url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b == b' ' {
            out.push('+');
        } else if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'*') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn resolves_local_file_secret_and_masks_values_and_variants() {
        let dir = tempdir().unwrap();
        let store = CompositeSecretStore::new(dir.path());
        store
            .set_local("local", "api_token", "super secret+99")
            .unwrap();

        let val = store
            .resolve(
                "local",
                "api_token",
                &SecretRef {
                    source: SecretSource::File,
                    key: None,
                },
            )
            .unwrap();
        assert_eq!(val.as_deref(), Some("super secret+99"));

        let raw_masked = mask_secrets("Bearer super secret+99 ok", &["super secret+99"]);
        assert_eq!(raw_masked, "Bearer *** ok");

        let enc_masked = mask_secrets(
            "https://example.com/?k=super%20secret%2B99&f=super+secret%2B99",
            &["super secret+99"],
        );
        assert_eq!(enc_masked, "https://example.com/?k=***&f=***");

        let b64 = base64_encode(b"super secret+99");
        let b64_masked = mask_secrets(&format!("Basic {b64}"), &["super secret+99"]);
        assert_eq!(b64_masked, "Basic ***");
    }

    #[test]
    fn masks_longest_secret_first() {
        let out = mask_secrets("token=abc12345", &["abc", "abc12345"]);
        assert_eq!(out, "token=***");
    }

    #[test]
    fn masks_sensitive_headers() {
        let headers = vec![
            ("Authorization".into(), "Bearer xyz".into()),
            ("Content-Type".into(), "application/json".into()),
        ];
        let masked = mask_headers(&headers, &[]);
        assert_eq!(masked[0].1, "***");
        assert_eq!(masked[1].1, "application/json");
    }

    #[test]
    fn renames_and_deletes_local_env_secrets() {
        let dir = tempdir().unwrap();
        let store = CompositeSecretStore::new(dir.path());
        store.set_local("staging", "token", "abc").unwrap();
        store.rename_env("staging", "prod").unwrap();

        let sref = SecretRef {
            source: SecretSource::File,
            key: None,
        };
        assert_eq!(store.resolve("staging", "token", &sref).unwrap(), None);
        assert_eq!(
            store.resolve("prod", "token", &sref).unwrap().as_deref(),
            Some("abc")
        );

        store.remove_local("prod", "token").unwrap();
        assert_eq!(store.resolve("prod", "token", &sref).unwrap(), None);

        store.set_local("prod", "k2", "v2").unwrap();
        store.delete_env("prod").unwrap();
        assert_eq!(store.resolve("prod", "k2", &sref).unwrap(), None);
    }

    #[cfg(unix)]
    #[test]
    fn creates_local_secrets_file_with_0600_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        let store = CompositeSecretStore::new(dir.path());
        store.set_local("local", "k", "v").unwrap();
        let mode = fs::metadata(dir.path().join(".secrets.local"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}
