use std::path::{Path, PathBuf};
use crate::SlashPath;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookmarkStore {
    #[serde(default)]
    pub items: Vec<BookmarkItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum BookmarkItem {
    #[serde(rename = "file")]
    File {
        #[serde(default)]
        ctime: u64,
        path: String,
        #[serde(default)]
        subpath: Option<String>,
        #[serde(default)]
        title: Option<String>,
    },
    #[serde(rename = "group")]
    Group {
        #[serde(default)]
        ctime: u64,
        title: Option<String>,
        #[serde(default)]
        items: Vec<BookmarkItem>,
    },
    #[serde(rename = "search")]
    Search {
        #[serde(default)]
        ctime: u64,
        query: String,
        #[serde(default)]
        title: Option<String>,
    },
    #[serde(rename = "graph")]
    Graph {
        #[serde(default)]
        ctime: u64,
        #[serde(default)]
        title: Option<String>,
    },
}

impl BookmarkStore {
    pub fn load(vault_root: &Path) -> crate::error::Result<Self> {
        let path = vault_root.join(crate::config::CONFIG_DIR).join("bookmarks.json");
        if path.exists() {
            let data = std::fs::read_to_string(&path)?;
            serde_json::from_str(&data).map_err(|e| crate::error::VaultError::Config(e.to_string()))
        } else {
            Ok(Self { items: Vec::new() })
        }
    }

    pub fn save(&self, vault_root: &Path) -> crate::error::Result<()> {
        let dir = vault_root.join(crate::config::CONFIG_DIR);
        std::fs::create_dir_all(&dir)?;
        let data = serde_json::to_string_pretty(self)
            .map_err(|e| crate::error::VaultError::Config(e.to_string()))?;
        std::fs::write(dir.join("bookmarks.json"), data)?;
        Ok(())
    }

    pub fn file_paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        collect_file_paths(&self.items, &mut paths);
        paths
    }

    pub fn flat_items(&self) -> Vec<&BookmarkItem> {
        let mut out = Vec::new();
        flatten(&self.items, &mut out);
        out
    }

    pub fn add_file(&mut self, path: &str) {
        if self.file_paths().iter().any(|p| p.to_slash_lossy() == path) {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.items.push(BookmarkItem::File {
            ctime: now,
            path: path.to_string(),
            subpath: None,
            title: None,
        });
    }

    pub fn remove_file(&mut self, path: &str) {
        remove_file_recursive(&mut self.items, path);
    }

    pub fn add_search(&mut self, query: &str) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.items.push(BookmarkItem::Search {
            ctime: now,
            query: query.to_string(),
            title: None,
        });
    }
}

fn remove_file_recursive(items: &mut Vec<BookmarkItem>, path: &str) {
    items.retain_mut(|item| {
        match item {
            BookmarkItem::File { path: p, .. } => p.as_str() != path,
            BookmarkItem::Group { items: children, .. } => {
                remove_file_recursive(children, path);
                true
            }
            _ => true,
        }
    });
}

fn collect_file_paths(items: &[BookmarkItem], out: &mut Vec<PathBuf>) {
    for item in items {
        match item {
            BookmarkItem::File { path, .. } => out.push(PathBuf::from(path)),
            BookmarkItem::Group { items, .. } => collect_file_paths(items, out),
            _ => {}
        }
    }
}

fn flatten<'a>(items: &'a [BookmarkItem], out: &mut Vec<&'a BookmarkItem>) {
    for item in items {
        out.push(item);
        if let BookmarkItem::Group { items, .. } = item {
            flatten(items, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_bookmarks_json() {
        let json = r#"{
            "items": [
                {"type": "file", "ctime": 1700000000, "path": "inbox.md"},
                {"type": "group", "ctime": 1700000001, "title": "Projects", "items": [
                    {"type": "file", "ctime": 1700000002, "path": "notes/rust-vault.md"}
                ]},
                {"type": "search", "ctime": 1700000003, "query": "tag:#todo"}
            ]
        }"#;
        let store: BookmarkStore = serde_json::from_str(json).unwrap();
        assert_eq!(store.items.len(), 3);
        assert_eq!(store.file_paths().len(), 2);
        assert_eq!(store.flat_items().len(), 4);
    }

    #[test]
    fn empty_bookmarks() {
        let json = r#"{"items": []}"#;
        let store: BookmarkStore = serde_json::from_str(json).unwrap();
        assert!(store.file_paths().is_empty());
    }
}
