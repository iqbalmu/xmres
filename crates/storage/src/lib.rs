pub mod history;
pub mod recent;
pub mod session;

use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;
use xmres_core::{Collection, Environment, ProjectConfig};

pub type Result<T> = std::result::Result<T, StorageError>;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("project not initialized at {0}")]
    NotInitialized(PathBuf),

    #[error("item not found: {0}")]
    NotFound(String),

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
            fs::write(
                &gitignore_path,
                ".secrets.local\nhistory.db\nhistory.db-*\nhistory/\n",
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
        fs::create_dir_all(self.xmres_dir())?;
        let raw = serde_yaml_ng::to_string(cfg)?;
        fs::write(self.project_file(), raw)?;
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
        let path = self.environments_dir().join(format!("{name}.yaml"));
        if !path.exists() {
            return Err(StorageError::NotFound(format!("environment `{name}`")));
        }
        let raw = fs::read_to_string(path)?;
        Ok(serde_yaml_ng::from_str(&raw)?)
    }

    pub fn save_environment(&self, env: &Environment) -> Result<()> {
        fs::create_dir_all(self.environments_dir())?;
        let path = self.environments_dir().join(format!("{}.yaml", env.name));
        fs::write(path, serde_yaml_ng::to_string(env)?)?;
        Ok(())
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
        let path = self.collections_dir().join(format!("{id}.yaml"));
        if !path.exists() {
            return Err(StorageError::NotFound(format!("collection `{id}`")));
        }
        let raw = fs::read_to_string(path)?;
        Ok(serde_yaml_ng::from_str(&raw)?)
    }

    pub fn save_collection(&self, col: &Collection) -> Result<()> {
        fs::create_dir_all(self.collections_dir())?;
        let path = self.collections_dir().join(format!("{}.yaml", col.id));
        fs::write(path, serde_yaml_ng::to_string(col)?)?;
        Ok(())
    }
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
}
