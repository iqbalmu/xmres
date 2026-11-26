use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use thiserror::Error;
use xmres_core::{SecretRef, SecretSource};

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

    fn keyring_lookup(env_name: &str, lookup_key: &str) -> Option<String> {
        let account = format!("{env_name}:{lookup_key}");
        let entry = keyring::Entry::new("xmres", &account).ok()?;
        match entry.get_password() {
            Ok(pw) if !pw.is_empty() => Some(pw),
            _ => None,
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
        if let Some(parent) = self.local_file.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = serde_json::to_string_pretty(map)?;
        fs::write(&self.local_file, content)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = fs::Permissions::from_mode(0o600);
            let _ = fs::set_permissions(&self.local_file, perms);
        }
        Ok(())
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
            SecretSource::Keyring => Ok(Self::keyring_lookup(env_name, lookup_key)),
            SecretSource::File => self.file_lookup(env_name, lookup_key),
            SecretSource::Auto => {
                if let Some(v) = Self::env_lookup(lookup_key) {
                    return Ok(Some(v));
                }
                if let Some(v) = Self::keyring_lookup(env_name, lookup_key) {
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
}

/// Replaces known secret values in arbitrary text with `***`.
pub fn mask_secrets(input: &str, secret_values: &[&str]) -> String {
    let mut masked = input.to_string();
    for secret in secret_values {
        if !secret.is_empty() {
            masked = masked.replace(secret, "***");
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

/// Masks sensitive headers and any explicit secret values in header pairs.
pub fn mask_headers(headers: &[(String, String)], secret_values: &[&str]) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(k, v)| {
            let is_sensitive = SENSITIVE_HEADERS.iter().any(|h| k.eq_ignore_ascii_case(h));
            if is_sensitive {
                (k.clone(), "***".to_string())
            } else {
                (k.clone(), mask_secrets(v, secret_values))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn resolves_local_file_secret_and_masks_values() {
        let dir = tempdir().unwrap();
        let store = CompositeSecretStore::new(dir.path());
        store
            .set_local("local", "api_token", "super-secret-99")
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
        assert_eq!(val.as_deref(), Some("super-secret-99"));

        let masked = mask_secrets("Bearer super-secret-99 ok", &["super-secret-99"]);
        assert_eq!(masked, "Bearer *** ok");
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
}
