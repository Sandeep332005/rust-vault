use std::path::{Path, PathBuf};
use crate::SlashPath;

use rayon::prelude::*;
use walkdir::WalkDir;

use crate::adapter::VaultAdapter;
use crate::config::VaultConfig;
use crate::error::{Result, VaultError};
use crate::links;
use crate::metadata::MetadataCache;
use crate::watcher::VaultEvent;

/// Top-level vault. Owns the adapter, config, and metadata cache.
/// Mirrors Rust Vault's Vault + MetadataCache + FileManager combined.
pub struct Vault {
    pub adapter: VaultAdapter,
    pub config: VaultConfig,
    pub metadata: MetadataCache,
    root: PathBuf,
}

impl Vault {
    /// Open an existing vault directory.
    pub fn open(root: PathBuf) -> Result<Self> {
        if !root.join(crate::config::CONFIG_DIR).exists() {
            let legacy = root.join(crate::config::LEGACY_CONFIG_DIR);
            if !legacy.is_dir() { return Err(VaultError::NotAVault(root)); }
            import_legacy_config(&legacy, &root.join(crate::config::CONFIG_DIR))?;
        }

        let config = VaultConfig::load(&root)?;
        let adapter = VaultAdapter::new(root.clone());
        let metadata = MetadataCache::new();

        let mut vault = Self { adapter, config, metadata, root };
        vault.index_all()?;
        Ok(vault)
    }

    /// Initialize a new vault at the given path.
    pub fn init(root: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(root.join(crate::config::CONFIG_DIR))?;
        let config = VaultConfig::default();
        config.save(&root)?;

        let adapter = VaultAdapter::new(root.clone());
        let metadata = MetadataCache::new();
        Ok(Self { adapter, config, metadata, root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Index all markdown files in the vault. Uses rayon for parallel parsing.
    /// Mirrors Rust Vault's initial MetadataCache build with WebWorker.
    pub fn index_all(&mut self) -> Result<()> {
        let ignore_patterns: Vec<regex::Regex> = self.config.user_ignore_filters
            .as_ref()
            .map(|filters| filters.iter()
                .filter_map(|f| glob_to_regex(f))
                .collect())
            .unwrap_or_default();

        let files: Vec<PathBuf> = WalkDir::new(&self.root)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| {
                let path = e.path();
                let ext_ok = path.extension().is_some_and(|ext| ext == "md" || ext == "canvas");
                let not_hidden = !is_hidden_path(path.strip_prefix(&self.root).unwrap_or(path));

                if !ext_ok || !not_hidden { return false; }

                let rel = path.strip_prefix(&self.root)
                    .unwrap_or(path)
                    .to_slash_lossy();
                !ignore_patterns.iter().any(|re| re.is_match(&rel))
            })
            .map(|e| e.into_path())
            .collect();

        // Build file lookup index
        for f in &files {
            let relative = f.strip_prefix(&self.root).unwrap_or(f);
            self.metadata.file_lookup.add(relative.to_path_buf());
        }

        // Parallel parse: read + compute metadata
        let parsed: Vec<(PathBuf, String)> = files.par_iter()
            .filter_map(|f| {
                let relative = f.strip_prefix(&self.root).unwrap_or(f).to_path_buf();
                std::fs::read_to_string(f).ok().map(|content| (relative, content))
            })
            .collect();

        for (path, content) in &parsed {
            self.metadata.compute_metadata(path, content);
        }

        // Resolve links after all files parsed
        let paths: Vec<PathBuf> = self.metadata.file_cache.keys().cloned().collect();
        for path in paths {
            self.metadata.resolve_links(&path);
        }

        Ok(())
    }

    /// Read a markdown file's content.
    pub fn read_note(&mut self, path: &Path) -> Result<String> {
        self.adapter.cached_read(path)
    }

    /// Create a new note. Mirrors createNewMarkdownFile with conflict resolution.
    pub fn create_note(&mut self, path: &Path, content: &str) -> Result<PathBuf> {
        let actual_path = if self.adapter.exists(path) {
            self.get_available_path(path)
        } else {
            path.to_path_buf()
        };

        self.adapter.write(&actual_path, content)?;
        self.metadata.file_lookup.add(actual_path.clone());
        self.metadata.compute_metadata(&actual_path, content);
        self.metadata.resolve_links(&actual_path);
        Ok(actual_path)
    }

    /// Modify an existing note's content.
    pub fn modify_note(&mut self, path: &Path, content: &str) -> Result<()> {
        self.adapter.write(path, content)?;
        self.metadata.compute_metadata(path, content);
        self.metadata.resolve_links(path);
        Ok(())
    }

    /// Rename a note and update all links pointing to it.
    /// This is the hardest operation — O(n) over vault size.
    /// Mirrors Rust Vault's renameFile + link rewriting.
    ///
    /// Link spans are found *before* the metadata moves (so they still resolve
    /// to `old_path`), then rewritten after it moves (so the new link text is
    /// computed against the updated name lookup). Only the link path is
    /// replaced: `#heading`, `^block`, `|alias` and embeds `!` are kept, and
    /// plain text that happens to contain the old name is never touched.
    pub fn rename_note(&mut self, old_path: &Path, new_path: &Path) -> Result<()> {
        use once_cell::sync::Lazy;
        use regex::Regex;
        static WIKI: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[\[([^\]\|#\^\n]+)([#\^][^\]\|\n]*)?(\|[^\]\n]*)?\]\]").unwrap());
        static MDLINK: Lazy<Regex> = Lazy::new(|| Regex::new(r"\]\(([^)\s#]+)(#[^)\s]*)?\)").unwrap());

        let old_stem = old_path.file_stem().map(|s| s.to_slash_lossy().to_lowercase()).unwrap_or_default();
        let points_to_old = |lookup: &links::FileLookup, raw: &str| -> bool {
            let link = raw.replace("%20", " ");
            let link = link.trim();
            let stem = Path::new(link).file_stem().map(|s| s.to_slash_lossy().to_lowercase()).unwrap_or_default();
            stem == old_stem && lookup.resolve_first(link).as_deref() == Some(old_path)
        };

        // Phase 1: find (source, content, spans) while links still resolve to old_path.
        let sources: Vec<PathBuf> = self.metadata.resolved_links.iter()
            .filter(|(_, dests)| dests.contains_key(old_path))
            .map(|(src, _)| src.clone())
            .collect();
        let mut pending: Vec<(PathBuf, String, Vec<(usize, usize, bool)>)> = Vec::new();
        for src in sources {
            let Ok(content) = self.adapter.cached_read(&src) else { continue };
            let mut spans = Vec::new();
            for c in WIKI.captures_iter(&content) {
                let m = c.get(1).unwrap();
                if points_to_old(&self.metadata.file_lookup, m.as_str()) { spans.push((m.start(), m.end(), false)); }
            }
            for c in MDLINK.captures_iter(&content) {
                let m = c.get(1).unwrap();
                if m.as_str().contains("://") { continue; }
                if points_to_old(&self.metadata.file_lookup, m.as_str()) { spans.push((m.start(), m.end(), true)); }
            }
            if !spans.is_empty() {
                spans.sort_by_key(|s| s.0);
                pending.push((src, content, spans));
            }
        }

        // Move the file and the metadata.
        self.adapter.rename(old_path, new_path)?;
        self.metadata.rename_path(old_path, new_path);

        // Phase 2: rewrite spans with link text computed against the new lookup.
        for (src, content, spans) in pending {
            let src_now = if src == old_path { new_path.to_path_buf() } else { src };
            let wiki = links::file_to_linktext(new_path, &src_now, &self.metadata.file_lookup, &self.config.new_link_format, false);
            let inner = wiki.trim_start_matches("[[").trim_end_matches("]]").to_string();
            let md_target = if new_path.extension().is_some_and(|e| e == "md") && !inner.ends_with(".md") {
                format!("{inner}.md")
            } else { inner.clone() }.replace(' ', "%20");
            let mut updated = content.clone();
            for (start, end, is_md) in spans.into_iter().rev() {
                updated.replace_range(start..end, if is_md { &md_target } else { &inner });
            }
            if updated != content {
                self.adapter.write(&src_now, &updated)?;
                self.metadata.compute_metadata(&src_now, &updated);
                self.metadata.resolve_links(&src_now);
            }
        }

        Ok(())
    }

    /// Delete a note — moves to .trash/ (Rust Vault behavior). Use force_delete for hard delete.
    pub fn delete_note(&mut self, path: &Path) -> Result<()> {
        self.adapter.trash(path)?;
        self.metadata.delete_path(path);
        Ok(())
    }

    pub fn force_delete_note(&mut self, path: &Path) -> Result<()> {
        self.adapter.delete(path)?;
        self.metadata.delete_path(path);
        Ok(())
    }

    /// Get all markdown files in the vault.
    pub fn get_markdown_files(&self) -> Vec<PathBuf> {
        self.metadata.file_cache.keys().cloned().collect()
    }

    /// Process a single FS event: reindex the affected file.
    /// Mirrors Rust Vault's event flow: FS change → recompute → resolveLinks.
    pub fn handle_event(&mut self, event: VaultEvent) -> Result<()> {
        match event {
            VaultEvent::Created(abs_path) | VaultEvent::Modified(abs_path) => {
                let rel = match abs_path.strip_prefix(&self.root) {
                    Ok(r) => r.to_path_buf(),
                    Err(_) => return Ok(()),
                };
                if !Self::is_vault_file(&rel) { return Ok(()); }

                if matches!(std::fs::read_to_string(&abs_path), Ok(content) if !content.is_empty() || true) {
                    let content = std::fs::read_to_string(&abs_path).unwrap_or_default();
                    self.metadata.file_lookup.add(rel.clone());
                    self.metadata.compute_metadata(&rel, &content);
                    self.metadata.resolve_links(&rel);
                    self.adapter.invalidate_cache(&rel);
                }
            }
            VaultEvent::Deleted(abs_path) => {
                let rel = match abs_path.strip_prefix(&self.root) {
                    Ok(r) => r.to_path_buf(),
                    Err(_) => return Ok(()),
                };
                self.metadata.delete_path(&rel);
                self.adapter.invalidate_cache(&rel);
            }
            VaultEvent::Renamed { from, to } => {
                let old_rel = from.strip_prefix(&self.root)
                    .map(|r| r.to_path_buf()).unwrap_or(from);
                let new_rel = to.strip_prefix(&self.root)
                    .map(|r| r.to_path_buf()).unwrap_or(to.clone());

                self.metadata.rename_path(&old_rel, &new_rel);
                self.adapter.invalidate_cache(&old_rel);

                if let Ok(content) = std::fs::read_to_string(&to) {
                    self.metadata.compute_metadata(&new_rel, &content);
                    self.metadata.resolve_links(&new_rel);
                }
            }
        }
        Ok(())
    }

    fn is_vault_file(rel: &Path) -> bool {
        let ext_ok = rel.extension().is_some_and(|e| e == "md" || e == "canvas");
        ext_ok && !is_hidden_path(rel)
    }

    /// Conflict resolution: append " N" to stem until unique.
    /// Mirrors Rust Vault's getAvailablePath.
    fn get_available_path(&self, path: &Path) -> PathBuf {
        let stem = path.file_stem()
            .map(|s| s.to_slash_lossy().to_string())
            .unwrap_or_default();
        let ext = path.extension()
            .map(|e| e.to_slash_lossy().to_string())
            .unwrap_or("md".into());
        let parent = path.parent().unwrap_or(Path::new(""));

        let mut n = 1u32;
        loop {
            let candidate = parent.join(format!("{stem} {n}.{ext}"));
            if !self.adapter.exists(&candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    /// Merge another note's content into this note (Note Composer: merge).
    pub fn merge_notes(&mut self, source: &Path, target: &Path) -> Result<()> {
        let source_content = self.adapter.cached_read(source)?;
        let target_content = self.adapter.cached_read(target)?;
        let merged = format!("{target_content}\n\n---\n\n{source_content}");
        self.modify_note(target, &merged)?;
        self.delete_note(source)?;
        Ok(())
    }

    /// Split a note at a heading (Note Composer: extract).
    pub fn split_note(&mut self, source: &Path, heading: &str) -> Result<PathBuf> {
        let content = self.adapter.cached_read(source)?;
        let lines: Vec<&str> = content.lines().collect();

        let mut split_line = None;
        for (i, line) in lines.iter().enumerate() {
            let trimmed = line.trim_start_matches('#').trim();
            if trimmed.eq_ignore_ascii_case(heading) {
                split_line = Some(i);
                break;
            }
        }

        let split_at = split_line.ok_or_else(|| VaultError::Config(
            format!("heading '{heading}' not found in {}", source.display())
        ))?;

        let remaining: String = lines[..split_at].join("\n");
        let extracted: String = lines[split_at..].join("\n");

        self.modify_note(source, &remaining)?;

        let new_name = heading.to_lowercase().replace(' ', "-");
        let new_path = source.parent()
            .unwrap_or(Path::new(""))
            .join(format!("{new_name}.md"));
        self.create_note(&new_path, &extracted)?;

        Ok(new_path)
    }

    /// Get a random note path.
    pub fn random_note(&self) -> Option<PathBuf> {
        let files: Vec<_> = self.metadata.file_cache.keys()
            .filter(|p| p.extension().is_some_and(|e| e == "md"))
            .collect();
        if files.is_empty() { return None; }
        let idx = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos() as usize % files.len();
        Some(files[idx].clone())
    }

    /// Total word count across all notes.
    pub fn total_word_count(&self) -> usize {
        self.metadata.file_cache.values().map(|c| c.word_count).sum()
    }

    /// List attachment files (non-md, non-canvas).
    pub fn get_attachments(&self) -> Vec<PathBuf> {
        let mut attachments = Vec::new();
        for entry in WalkDir::new(&self.root)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
        {
            let path = entry.path();
            if is_hidden_path(path.strip_prefix(&self.root).unwrap_or(path)) {
                continue;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if ext != "md" && ext != "canvas" {
                let rel = path.strip_prefix(&self.root).unwrap_or(path);
                attachments.push(rel.to_path_buf());
            }
        }
        attachments
    }
}

/// Convert a simple glob pattern to a regex.
fn glob_to_regex(glob: &str) -> Option<regex::Regex> {
    let mut re = String::from("^");
    for c in glob.chars() {
        match c {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            '.' => re.push_str(r"\."),
            '/' => re.push('/'),
            c => re.push(c),
        }
    }
    re.push('$');
    regex::Regex::new(&re).ok()
}

/// Copies an older vault's settings folder into the new one, keeping the original.
fn import_legacy_config(from: &Path, to: &Path) -> Result<()> {
    for entry in WalkDir::new(from).into_iter().filter_map(|e| e.ok()) {
        let rel = entry.path().strip_prefix(from).unwrap_or(entry.path());
        let dest = to.join(rel);
        if entry.file_type().is_dir() { std::fs::create_dir_all(&dest)?; }
        else if entry.file_type().is_file() { std::fs::copy(entry.path(), &dest)?; }
    }
    std::fs::create_dir_all(to)?;
    Ok(())
}

/// True for anything inside a dot-folder of the vault (or a dot-file): settings (.rust-vault,
/// .obsidian), .trash, .vault-history snapshots, .git and the like are never notes.
pub fn is_hidden_path(rel: &Path) -> bool {
    rel.components().any(|c| matches!(c, std::path::Component::Normal(n) if n.to_slash_lossy().starts_with('.')))
}

#[cfg(test)]
mod hidden_path_tests {
    use super::is_hidden_path;
    use std::path::Path;
    #[test]
    fn dot_folders_and_files_are_hidden() {
        for p in [".rust-vault/app.json", ".obsidian/x.md", ".trash/a.md", ".vault-history/Ideas.md/1.md", "notes/.git/HEAD", ".hidden.md"] {
            assert!(is_hidden_path(Path::new(p)), "{p}");
        }
        for p in ["Ideas.md", "daily/2024-12-16.md", "projects/Rust Vault.md", "a.b/c.md"] {
            assert!(!is_hidden_path(Path::new(p)), "{p}");
        }
    }
}
