use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::fs_util::{atomic_write, config_dir};

const MAX_RECENT_PROJECTS: usize = 15;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentProject {
    pub name: String,
    pub path: PathBuf,
    pub last_opened: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct RecentProjectsStore {
    file_path: PathBuf,
}

impl RecentProjectsStore {
    pub fn default_location() -> Self {
        Self {
            file_path: config_dir().join("recent.json"),
        }
    }

    pub fn with_path(file_path: impl Into<PathBuf>) -> Self {
        Self {
            file_path: file_path.into(),
        }
    }

    pub fn list(&self) -> Vec<RecentProject> {
        let Ok(raw) = fs::read_to_string(&self.file_path) else {
            return Vec::new();
        };
        let mut items: Vec<RecentProject> = serde_json::from_str(&raw).unwrap_or_default();
        items.retain(|p| p.path.join(".xmres").join("project.yaml").exists());
        items
    }

    pub fn record(&self, name: &str, project_root: &Path) -> Result<()> {
        let canonical =
            fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
        let mut items = self.list();
        items.retain(|p| p.path != canonical);
        items.insert(
            0,
            RecentProject {
                name: name.to_string(),
                path: canonical,
                last_opened: Utc::now(),
            },
        );
        items.truncate(MAX_RECENT_PROJECTS);

        let json = serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string());
        atomic_write(&self.file_path, json.as_bytes(), false)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectStore;
    use tempfile::tempdir;

    #[test]
    fn records_and_deduplicates_recent_projects() {
        let dir = tempdir().unwrap();
        let proj_dir = dir.path().join("my-api");
        let pstore = ProjectStore::new(&proj_dir);
        pstore.init_project("my-api").unwrap();

        let recent_store = RecentProjectsStore::with_path(dir.path().join("recent.json"));
        recent_store.record("my-api", &proj_dir).unwrap();
        recent_store.record("my-api", &proj_dir).unwrap();

        let list = recent_store.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "my-api");
    }
}
