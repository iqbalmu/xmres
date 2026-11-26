pub mod fs_util;
pub mod history;
pub mod recent;
pub mod session;

use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;
use xmres_core::{Collection, Environment, ProjectConfig, Workflow};

use crate::fs_util::atomic_write;

pub type Result<T> = std::result::Result<T, StorageError>;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("project not initialized at {0}")]
    NotInitialized(PathBuf),

    #[error("item not found: {0}")]
    NotFound(String),

    #[error("{0}")]
    InvalidOperation(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("YAML error: {0}")]
    Yaml(#[from] serde_yaml_ng::Error),

    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

#[derive(Debug, Clone)]
pub struct ProjectStore {
    root: PathBuf,
}

impl ProjectStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn xmres_dir(&self) -> PathBuf {
        self.root.join(".xmres")
    }

    pub fn project_file(&self) -> PathBuf {
        self.xmres_dir().join("project.yaml")
    }

    pub fn environments_dir(&self) -> PathBuf {
        self.xmres_dir().join("environments")
    }

    pub fn collections_dir(&self) -> PathBuf {
        self.xmres_dir().join("collections")
    }

    pub fn contracts_dir(&self) -> PathBuf {
        self.xmres_dir().join("contracts")
    }

    pub fn workflows_dir(&self) -> PathBuf {
        self.xmres_dir().join("workflows")
    }

    pub fn history_db_path(&self) -> PathBuf {
        self.xmres_dir().join("history.db")
    }

    pub fn is_initialized(&self) -> bool {
        self.project_file().exists()
    }

    pub fn init_project(&self, name: &str) -> Result<ProjectConfig> {
        let base = self.xmres_dir();
        fs::create_dir_all(self.environments_dir())?;
        fs::create_dir_all(self.collections_dir())?;
        fs::create_dir_all(self.contracts_dir())?;
        fs::create_dir_all(self.workflows_dir())?;

        // Ensure sensitive/ephemeral files inside .xmres/ are ignored by Git.
        let gitignore_path = base.join(".gitignore");
        if !gitignore_path.exists() {
            atomic_write(
                &gitignore_path,
                b".secrets.local\nhistory.db\nhistory.db-*\nhistory/\n",
                false,
            )?;
        }

        let cfg = ProjectConfig {
            name: name.to_string(),
            ..Default::default()
        };
        self.save_project(&cfg)?;

        let local_env_path = self.environments_dir().join("local.yaml");
        if !local_env_path.exists() {
            let mut env = Environment {
                name: "local".to_string(),
                ..Default::default()
            };
            env.variables
                .insert("base_url".to_string(), "http://localhost:8080".to_string());
            self.save_environment(&env)?;
        }

        Ok(cfg)
    }

    pub fn load_project(&self) -> Result<ProjectConfig> {
        let path = self.project_file();
        if !path.exists() {
            return Err(StorageError::NotInitialized(self.root.clone()));
        }
        let raw = fs::read_to_string(path)?;
        Ok(serde_yaml_ng::from_str(&raw)?)
    }

    pub fn save_project(&self, cfg: &ProjectConfig) -> Result<()> {
        let raw = serde_yaml_ng::to_string(cfg)?;
        atomic_write(&self.project_file(), raw.as_bytes(), false)?;
        Ok(())
    }

    pub fn list_environments(&self) -> Result<Vec<Environment>> {
        let dir = self.environments_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut envs: Vec<Environment> = Vec::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if is_yaml(&path) {
                let raw = fs::read_to_string(&path)?;
                envs.push(serde_yaml_ng::from_str(&raw)?);
            }
        }
        envs.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(envs)
    }

    pub fn load_environment(&self, name: &str) -> Result<Environment> {
        let trimmed = name.trim();
        validate_safe_name(trimmed, "environment")?;
        let path = self
            .environment_file_path(trimmed)
            .ok_or_else(|| StorageError::NotFound(format!("environment `{trimmed}`")))?;
        let raw = fs::read_to_string(path)?;
        Ok(serde_yaml_ng::from_str(&raw)?)
    }

    pub fn save_environment(&self, env: &Environment) -> Result<()> {
        let trimmed = env.name.trim();
        validate_safe_name(trimmed, "environment")?;
        let mut clean = env.clone();
        clean.name = trimmed.to_string();
        let path = self.environments_dir().join(format!("{trimmed}.yaml"));
        atomic_write(&path, serde_yaml_ng::to_string(&clean)?.as_bytes(), false)?;
        Ok(())
    }

    /// Deletes an environment YAML file, refusing to delete the last remaining environment.
    pub fn delete_environment(&self, name: &str) -> Result<()> {
        let trimmed = name.trim();
        validate_safe_name(trimmed, "environment")?;
        let envs = self.list_environments()?;
        if envs.len() <= 1 {
            return Err(StorageError::InvalidOperation(
                "cannot delete the last remaining environment".into(),
            ));
        }
        let path = self
            .environment_file_path(trimmed)
            .ok_or_else(|| StorageError::NotFound(format!("environment `{trimmed}`")))?;
        fs::remove_file(path)?;

        if let Ok(mut cfg) = self.load_project()
            && cfg.default_environment.as_deref() == Some(trimmed)
        {
            let remaining = self.list_environments()?;
            cfg.default_environment = remaining.into_iter().next().map(|e| e.name);
            self.save_project(&cfg)?;
        }
        Ok(())
    }

    /// Renames an environment file and updates `default_environment` in `project.yaml` if needed.
    pub fn rename_environment(&self, old_name: &str, new_name: &str) -> Result<Environment> {
        let old_name = old_name.trim();
        let new_name = new_name.trim();
        validate_safe_name(old_name, "environment")?;
        validate_safe_name(new_name, "environment")?;
        if old_name == new_name {
            return self.load_environment(old_name);
        }
        if self.environment_file_path(new_name).is_some() {
            return Err(StorageError::InvalidOperation(format!(
                "environment `{new_name}` already exists"
            )));
        }
        let old_path = self
            .environment_file_path(old_name)
            .ok_or_else(|| StorageError::NotFound(format!("environment `{old_name}`")))?;
        let raw = fs::read_to_string(&old_path)?;
        let mut env: Environment = serde_yaml_ng::from_str(&raw)?;
        env.name = new_name.to_string();
        self.save_environment(&env)?;
        if old_path != self.environments_dir().join(format!("{new_name}.yaml")) {
            fs::remove_file(old_path)?;
        }

        if let Ok(mut cfg) = self.load_project()
            && cfg.default_environment.as_deref() == Some(old_name)
        {
            cfg.default_environment = Some(new_name.to_string());
            self.save_project(&cfg)?;
        }
        Ok(env)
    }

    /// Sets `default_environment` in `project.yaml` after verifying the environment exists.
    pub fn set_default_environment(&self, name: &str) -> Result<ProjectConfig> {
        let trimmed = name.trim();
        validate_safe_name(trimmed, "environment")?;
        if self.environment_file_path(trimmed).is_none() {
            return Err(StorageError::NotFound(format!("environment `{trimmed}`")));
        }
        let mut cfg = self.load_project()?;
        cfg.default_environment = Some(trimmed.to_string());
        self.save_project(&cfg)?;
        Ok(cfg)
    }

    fn environment_file_path(&self, name: &str) -> Option<PathBuf> {
        let yaml = self.environments_dir().join(format!("{name}.yaml"));
        if yaml.exists() {
            return Some(yaml);
        }
        let yml = self.environments_dir().join(format!("{name}.yml"));
        if yml.exists() {
            return Some(yml);
        }
        None
    }

    pub fn list_collections(&self) -> Result<Vec<Collection>> {
        let dir = self.collections_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut cols: Vec<Collection> = Vec::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if is_yaml(&path) {
                let raw = fs::read_to_string(&path)?;
                cols.push(serde_yaml_ng::from_str(&raw)?);
            }
        }
        cols.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(cols)
    }

    pub fn load_collection(&self, id: &str) -> Result<Collection> {
        let trimmed = id.trim();
        validate_safe_name(trimmed, "collection")?;
        let yaml = self.collections_dir().join(format!("{trimmed}.yaml"));
        let yml = self.collections_dir().join(format!("{trimmed}.yml"));
        let path = if yaml.exists() {
            yaml
        } else if yml.exists() {
            yml
        } else {
            return Err(StorageError::NotFound(format!("collection `{trimmed}`")));
        };
        let raw = fs::read_to_string(path)?;
        Ok(serde_yaml_ng::from_str(&raw)?)
    }

    pub fn save_collection(&self, col: &Collection) -> Result<()> {
        let trimmed = col.id.trim();
        validate_safe_name(trimmed, "collection")?;
        let mut clean = col.clone();
        clean.id = trimmed.to_string();
        let path = self.collections_dir().join(format!("{trimmed}.yaml"));
        atomic_write(&path, serde_yaml_ng::to_string(&clean)?.as_bytes(), false)?;
        Ok(())
    }

    pub fn list_workflows(&self) -> Result<Vec<Workflow>> {
        let dir = self.workflows_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut workflows: Vec<Workflow> = Vec::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if is_yaml(&path) {
                let raw = fs::read_to_string(&path)?;
                workflows.push(serde_yaml_ng::from_str(&raw)?);
            }
        }
        workflows.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(workflows)
    }

    pub fn load_workflow(&self, id: &str) -> Result<Workflow> {
        let trimmed = id.trim();
        validate_safe_name(trimmed, "workflow")?;
        let yaml = self.workflows_dir().join(format!("{trimmed}.yaml"));
        let yml = self.workflows_dir().join(format!("{trimmed}.yml"));
        let path = if yaml.exists() {
            yaml
        } else if yml.exists() {
            yml
        } else {
            return Err(StorageError::NotFound(format!("workflow `{trimmed}`")));
        };
        let raw = fs::read_to_string(path)?;
        Ok(serde_yaml_ng::from_str(&raw)?)
    }

    pub fn save_workflow(&self, wf: &Workflow) -> Result<()> {
        let trimmed = wf.id.trim();
        validate_safe_name(trimmed, "workflow")?;
        let mut clean = wf.clone();
        clean.id = trimmed.to_string();
        let path = self.workflows_dir().join(format!("{trimmed}.yaml"));
        atomic_write(&path, serde_yaml_ng::to_string(&clean)?.as_bytes(), false)?;
        Ok(())
    }
}

pub fn validate_safe_name(name: &str, kind: &str) -> Result<()> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed == "."
        || trimmed.chars().any(|c| c.is_control() || c == '\0')
    {
        return Err(StorageError::InvalidOperation(format!(
            "invalid {kind} name `{name}`"
        )));
    }
    Ok(())
}

fn is_yaml(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("yaml" | "yml")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use xmres_core::{HttpMethod, RequestSpec};

    #[test]
    fn initializes_and_roundtrips_project_env_and_collection() {
        let dir = tempdir().unwrap();
        let store = ProjectStore::new(dir.path());
        assert!(!store.is_initialized());

        let cfg = store.init_project("demo").unwrap();
        assert_eq!(cfg.name, "demo");
        assert!(store.is_initialized());

        let loaded = store.load_project().unwrap();
        assert_eq!(loaded.name, "demo");

        let envs = store.list_environments().unwrap();
        assert_eq!(envs.len(), 1);
        assert_eq!(envs[0].name, "local");

        let col = Collection {
            id: "users".into(),
            name: "Users".into(),
            description: None,
            requests: vec![RequestSpec {
                id: "users.list".into(),
                name: "List Users".into(),
                method: HttpMethod::Get,
                url: "{{base_url}}/users".into(),
                ..Default::default()
            }],
        };
        store.save_collection(&col).unwrap();
        let loaded_col = store.load_collection("users").unwrap();
        assert_eq!(loaded_col.requests.len(), 1);
        assert_eq!(loaded_col.requests[0].id, "users.list");
    }

    #[test]
    fn rejects_path_traversal_in_collection_and_env_names() {
        let dir = tempdir().unwrap();
        let store = ProjectStore::new(dir.path());
        store.init_project("demo").unwrap();

        let bad_col = Collection {
            id: "../../escape".into(),
            name: "Evil".into(),
            description: None,
            requests: vec![],
        };
        assert!(matches!(
            store.save_collection(&bad_col),
            Err(StorageError::InvalidOperation(_))
        ));
        assert!(matches!(
            store.load_collection("../project"),
            Err(StorageError::InvalidOperation(_))
        ));
        assert!(matches!(
            store.load_environment("../../etc/passwd"),
            Err(StorageError::InvalidOperation(_))
        ));
    }

    #[test]
    fn manages_environments_rename_default_and_delete_guard() {
        let dir = tempdir().unwrap();
        let store = ProjectStore::new(dir.path());
        store.init_project("demo").unwrap();

        let err = store.delete_environment("local").unwrap_err();
        assert!(matches!(err, StorageError::InvalidOperation(_)));

        let staging = Environment {
            name: "staging".into(),
            ..Default::default()
        };
        store.save_environment(&staging).unwrap();
        store.set_default_environment("staging").unwrap();
        assert_eq!(
            store.load_project().unwrap().default_environment.as_deref(),
            Some("staging")
        );

        let renamed = store.rename_environment("staging", "prod").unwrap();
        assert_eq!(renamed.name, "prod");
        assert_eq!(
            store.load_project().unwrap().default_environment.as_deref(),
            Some("prod")
        );

        store.delete_environment("prod").unwrap();
        assert_eq!(store.list_environments().unwrap().len(), 1);
        assert_eq!(
            store.load_project().unwrap().default_environment.as_deref(),
            Some("local")
        );
    }
}
