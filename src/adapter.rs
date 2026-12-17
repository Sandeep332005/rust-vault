use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::error::{Result, VaultError};

/// Mirrors Rust Vault's VaultAdapter — filesystem abstraction with read cache.
/// Rust Vault caches reads keyed by (path, mtime). Cache invalidated on FS events.
pub struct VaultAdapter {
    root: PathBuf,
    cache: HashMap<PathBuf, CachedFile>,
}

struct CachedFile {
    content: String,
    mtime: SystemTime,
}

#[derive(Debug, Clone)]
pub struct FileStat {
    pub mtime: SystemTime,
    pub ctime: SystemTime,
    pub size: u64,
}

#[derive(Debug)]
pub struct DirListing {
    pub files: Vec<PathBuf>,
    pub folders: Vec<PathBuf>,
}

impl VaultAdapter {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            cache: HashMap::new(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn full_path(&self, relative: &Path) -> PathBuf {
        self.root.join(relative)
    }

    /// Read UTF-8 text, strip BOM (matches Rust Vault's charCodeAt(0) === 65279 check)
    pub fn read(&self, path: &Path) -> Result<String> {
        let full = self.full_path(path);
        let content = fs::read_to_string(&full)
            .map_err(|_| VaultError::FileNotFound(path.to_path_buf()))?;
        Ok(strip_bom(&content))
    }

    /// Cached read: return cached content if mtime unchanged
    pub fn cached_read(&mut self, path: &Path) -> Result<String> {
        let full = self.full_path(path);
        let meta = fs::metadata(&full)
            .map_err(|_| VaultError::FileNotFound(path.to_path_buf()))?;
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);

        if let Some(cached) = self.cache.get(path) {
            if cached.mtime == mtime {
                return Ok(cached.content.clone());
            }
        }

        let content = fs::read_to_string(&full)
            .map_err(|_| VaultError::FileNotFound(path.to_path_buf()))?;
        let content = strip_bom(&content);

        self.cache.insert(path.to_path_buf(), CachedFile {
            content: content.clone(),
            mtime,
        });

        Ok(content)
    }

    pub fn write(&mut self, path: &Path, content: &str) -> Result<()> {
        let full = self.full_path(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&full, content)?;
        self.cache.remove(path);
        Ok(())
    }

    pub fn exists(&self, path: &Path) -> bool {
        self.full_path(path).exists()
    }

    pub fn stat(&self, path: &Path) -> Result<FileStat> {
        let meta = fs::metadata(self.full_path(path))
            .map_err(|_| VaultError::FileNotFound(path.to_path_buf()))?;
        Ok(FileStat {
            mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            ctime: meta.created().unwrap_or(SystemTime::UNIX_EPOCH),
            size: meta.len(),
        })
    }

    pub fn list(&self, path: &Path) -> Result<DirListing> {
        let full = self.full_path(path);
        let mut files = Vec::new();
        let mut folders = Vec::new();

        for entry in fs::read_dir(&full)? {
            let entry = entry?;
            let entry_path = entry.path();
            let relative = entry_path.strip_prefix(&self.root)
                .unwrap_or(&entry_path)
                .to_path_buf();

            if entry.file_type()?.is_dir() {
                folders.push(relative);
            } else {
                files.push(relative);
            }
        }

        Ok(DirListing { files, folders })
    }

    pub fn rename(&mut self, old: &Path, new: &Path) -> Result<()> {
        let old_full = self.full_path(old);
        let new_full = self.full_path(new);
        if let Some(parent) = new_full.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&old_full, &new_full)?;
        self.cache.remove(old);
        Ok(())
    }

    pub fn delete(&mut self, path: &Path) -> Result<()> {
        let full = self.full_path(path);
        if full.is_dir() {
            fs::remove_dir_all(&full)?;
        } else {
            fs::remove_file(&full)?;
        }
        self.cache.remove(path);
        Ok(())
    }

    pub fn trash(&mut self, path: &Path) -> Result<()> {
        let full = self.full_path(path);
        let trash_dir = self.root.join(".trash");
        fs::create_dir_all(&trash_dir)?;
        let dest = trash_dir.join(path.file_name().unwrap_or(path.as_ref()));
        fs::rename(&full, &dest)?;
        self.cache.remove(path);
        Ok(())
    }

    pub fn invalidate_cache(&mut self, path: &Path) {
        self.cache.remove(path);
    }

    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }
}

fn strip_bom(s: &str) -> String {
    if s.starts_with('\u{FEFF}') {
        s[3..].to_string()
    } else {
        s.to_string()
    }
}
