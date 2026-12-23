use std::collections::HashMap;
use std::path::{Path, PathBuf};
use crate::SlashPath;

use crate::frontmatter::{self, Frontmatter};
use crate::links::{self, FileLookup, WikiLink, InlineTag, MarkdownLink};

/// Per-file cached metadata. Mirrors Rust Vault's CachedMetadata.
#[derive(Debug, Clone, Default)]
pub struct CachedMetadata {
    pub frontmatter: Option<Frontmatter>,
    pub tags: Vec<InlineTag>,
    pub links: Vec<WikiLink>,
    pub embeds: Vec<WikiLink>,
    pub headings: Vec<Heading>,
    pub list_items: Vec<ListItem>,
    pub md_links: Vec<MarkdownLink>,
    pub block_ids: Vec<(String, usize)>,
    pub word_count: usize,
    pub char_count: usize,
}

#[derive(Debug, Clone)]
pub struct Heading {
    pub text: String,
    pub level: u8,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct ListItem {
    pub line: usize,
    pub task: Option<char>,
}

/// Central metadata index. Mirrors Rust Vault's MetadataCache.
/// resolvedLinks[src][dest] = count — the forward link graph.
/// unresolvedLinks[src][linktext] = count — broken links.
/// uniqueFileLookup — case-insensitive name→file index.
pub struct MetadataCache {
    pub file_cache: HashMap<PathBuf, CachedMetadata>,
    pub resolved_links: HashMap<PathBuf, HashMap<PathBuf, u32>>,
    pub unresolved_links: HashMap<PathBuf, HashMap<String, u32>>,
    pub file_lookup: FileLookup,
}

impl MetadataCache {
    pub fn new() -> Self {
        Self {
            file_cache: HashMap::new(),
            resolved_links: HashMap::new(),
            unresolved_links: HashMap::new(),
            file_lookup: FileLookup::new(),
        }
    }

    /// Parse and cache metadata for a single file.
    pub fn compute_metadata(&mut self, path: &Path, content: &str) {
        let fm_block = frontmatter::parse_frontmatter(content);
        let body = &content[fm_block.content_start..];

        let all_wikilinks = links::extract_wikilinks(body);
        let mut file_links = Vec::new();
        let mut embeds = Vec::new();
        for link in all_wikilinks {
            if link.is_embed {
                embeds.push(link);
            } else {
                file_links.push(link);
            }
        }

        let md_links = links::extract_md_links(body);
        let tags = links::extract_tags(body);
        let headings = extract_headings(body);
        let list_items = extract_list_items(body);
        let block_ids = links::extract_block_ids(body);

        let word_count = links::word_count(body);
        let char_count = body.chars().count();

        let cached = CachedMetadata {
            frontmatter: fm_block.frontmatter,
            tags,
            links: file_links,
            embeds,
            md_links,
            headings,
            list_items,
            block_ids,
            word_count,
            char_count,
        };

        // Register frontmatter aliases in file lookup
        if let Some(fm) = &cached.frontmatter {
            if !fm.aliases.is_empty() {
                self.file_lookup.add_aliases(path, &fm.aliases);
            }
        }

        self.file_cache.insert(path.to_path_buf(), cached);
    }

    /// Rebuild resolved/unresolved link maps for one file.
    /// Mirrors Rust Vault's resolveLinks(filepath).
    pub fn resolve_links(&mut self, path: &Path) {
        let Some(cached) = self.file_cache.get(path) else { return };

        let mut resolved: HashMap<PathBuf, u32> = HashMap::new();
        let mut unresolved: HashMap<String, u32> = HashMap::new();

        // Wikilinks + embeds
        let all_wiki: Vec<(&str, Option<&str>)> = cached.links.iter()
            .chain(cached.embeds.iter())
            .map(|l| (l.path.as_str(), l.subpath.as_deref()))
            .collect();

        // Markdown links [text](path)
        let md_paths: Vec<String> = cached.md_links.iter()
            .map(|l| l.path.clone())
            .collect();

        for (linkpath, subpath) in &all_wiki {
            let clean = links::extract_linkpath(linkpath);
            if let Some(dest) = self.file_lookup.resolve_first(&clean) {
                // Validate heading/block subpath if present
                if let Some(sub) = subpath {
                    if sub.starts_with('^') {
                        let block_id = &sub[1..];
                        if let Some(target_cache) = self.file_cache.get(&dest) {
                            if !target_cache.block_ids.iter().any(|(id, _)| id == block_id) {
                                let key = format!("{}^{}", clean.to_lowercase(), block_id);
                                *unresolved.entry(key).or_insert(0) += 1;
                                continue;
                            }
                        }
                    } else {
                        let heading_lower = sub.to_lowercase();
                        if let Some(target_cache) = self.file_cache.get(&dest) {
                            if !target_cache.headings.iter().any(|h| h.text.to_lowercase() == heading_lower) {
                                let key = format!("{}#{}", clean.to_lowercase(), heading_lower);
                                *unresolved.entry(key).or_insert(0) += 1;
                                continue;
                            }
                        }
                    }
                }
                *resolved.entry(dest).or_insert(0) += 1;
            } else {
                let normalized = clean.to_lowercase();
                *unresolved.entry(normalized).or_insert(0) += 1;
            }
        }

        // Resolve markdown-style links
        for url in &md_paths {
            if url.starts_with("http://") || url.starts_with("https://") || url.starts_with('#') {
                continue;
            }
            let clean = url.replace("%20", " ");
            let clean = clean.trim_end_matches(".md");
            if let Some(dest) = self.file_lookup.resolve_first(clean) {
                *resolved.entry(dest).or_insert(0) += 1;
            } else if let Some(dest) = self.file_lookup.resolve_first(&clean.replace('/', "")) {
                *resolved.entry(dest).or_insert(0) += 1;
            }
        }

        self.resolved_links.insert(path.to_path_buf(), resolved);
        self.unresolved_links.insert(path.to_path_buf(), unresolved);
    }

    /// Get cached metadata for a file.
    pub fn get_file_cache(&self, path: &Path) -> Option<&CachedMetadata> {
        self.file_cache.get(path)
    }

    /// Get backlinks for a file (inverse of resolvedLinks).
    /// Mirrors getBacklinksForFile: iterate all resolved links, collect those pointing here.
    pub fn get_backlinks(&self, target: &Path) -> HashMap<PathBuf, u32> {
        let mut backlinks = HashMap::new();
        for (source, dests) in &self.resolved_links {
            if let Some(&count) = dests.get(target) {
                backlinks.insert(source.clone(), count);
            }
        }
        backlinks
    }

    pub fn get_display_name(&self, path: &Path) -> String {
        if let Some(cached) = self.file_cache.get(path) {
            if let Some(fm) = &cached.frontmatter {
                if let Some(title) = &fm.title {
                    return title.clone();
                }
                if let Some(alias) = fm.aliases.first() {
                    return alias.clone();
                }
            }
        }
        path.file_stem()
            .map(|s| s.to_slash_lossy().to_string())
            .unwrap_or_default()
    }

    /// Get all tags across the vault with counts.
    /// Mirrors getTags(): inline tags + frontmatter tags merged.
    pub fn get_all_tags(&self) -> HashMap<String, u32> {
        let mut tag_counts: HashMap<String, u32> = HashMap::new();
        for cached in self.file_cache.values() {
            for tag in &cached.tags {
                *tag_counts.entry(tag.tag.clone()).or_insert(0) += 1;
            }
            if let Some(fm) = &cached.frontmatter {
                for tag in frontmatter::get_frontmatter_tags(fm) {
                    *tag_counts.entry(tag).or_insert(0) += 1;
                }
            }
        }
        tag_counts
    }

    /// Find orphan files (no incoming links).
    pub fn get_orphans(&self) -> Vec<PathBuf> {
        let mut linked: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
        for dests in self.resolved_links.values() {
            for dest in dests.keys() {
                linked.insert(dest.clone());
            }
        }
        self.file_cache.keys()
            .filter(|p| !linked.contains(*p))
            .cloned()
            .collect()
    }

    /// Find dead-end files (no outgoing links).
    pub fn get_dead_ends(&self) -> Vec<PathBuf> {
        self.file_cache.keys()
            .filter(|p| {
                self.resolved_links.get(*p)
                    .map(|m| m.is_empty())
                    .unwrap_or(true)
            })
            .cloned()
            .collect()
    }

    /// Remove a file from all caches.
    pub fn delete_path(&mut self, path: &Path) {
        self.file_cache.remove(path);
        self.resolved_links.remove(path);
        self.unresolved_links.remove(path);
        self.file_lookup.remove_aliases(path);
        self.file_lookup.remove(path);
    }

    /// Handle file rename: update lookup + link maps.
    pub fn rename_path(&mut self, old: &Path, new: &Path) {
        if let Some(cached) = self.file_cache.remove(old) {
            self.file_cache.insert(new.to_path_buf(), cached);
        }
        if let Some(links) = self.resolved_links.remove(old) {
            self.resolved_links.insert(new.to_path_buf(), links);
        }
        if let Some(links) = self.unresolved_links.remove(old) {
            self.unresolved_links.insert(new.to_path_buf(), links);
        }
        self.file_lookup.remove(old);
        self.file_lookup.add(new.to_path_buf());

        // Update resolved links pointing to old path
        for dests in self.resolved_links.values_mut() {
            if let Some(count) = dests.remove(old) {
                dests.insert(new.to_path_buf(), count);
            }
        }
    }
}

fn extract_headings(content: &str) -> Vec<Heading> {
    let mut headings = Vec::new();
    for (line_num, line) in content.lines().enumerate() {
        if let Some(stripped) = line.strip_prefix('#') {
            let level = 1 + stripped.chars().take_while(|&c| c == '#').count() as u8;
            let text_start = level as usize;
            if text_start <= line.len() {
                let text = line[text_start..].trim().to_string();
                if !text.is_empty() {
                    headings.push(Heading { text, level, line: line_num });
                }
            }
        }
    }
    headings
}

fn extract_list_items(content: &str) -> Vec<ListItem> {
    let mut items = Vec::new();
    for (line_num, line) in content.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("- [") && trimmed.len() >= 5 {
            let task_char = trimmed.chars().nth(3);
            if trimmed.chars().nth(4) == Some(']') {
                items.push(ListItem {
                    line: line_num,
                    task: task_char,
                });
            }
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_extracted() {
        let hs = extract_headings("# Title\n\nSome text\n## Section\n### Sub");
        assert_eq!(hs.len(), 3);
        assert_eq!(hs[0].level, 1);
        assert_eq!(hs[0].text, "Title");
        assert_eq!(hs[1].level, 2);
        assert_eq!(hs[2].level, 3);
    }

    #[test]
    fn list_items_with_tasks() {
        let items = extract_list_items("- [ ] todo\n- [x] done\n- plain list");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].task, Some(' '));
        assert_eq!(items[1].task, Some('x'));
    }

    #[test]
    fn backlinks_computed() {
        let mut cache = MetadataCache::new();
        cache.file_lookup.add(PathBuf::from("a.md"));
        cache.file_lookup.add(PathBuf::from("b.md"));

        cache.compute_metadata(Path::new("a.md"), "---\n---\nLink to [[b]]");
        cache.resolve_links(Path::new("a.md"));

        let backlinks = cache.get_backlinks(Path::new("b.md"));
        assert_eq!(backlinks.get(Path::new("a.md")), Some(&1));
    }
}
