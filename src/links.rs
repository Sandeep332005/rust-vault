use std::collections::HashMap;
use std::path::{Path, PathBuf};
use crate::SlashPath;

use once_cell::sync::Lazy;
use regex::Regex;

use crate::config::LinkFormat;

/// Wikilink regex: [[path#heading|display]] or ![[embed]]
/// Matches Rust Vault's link parsing from app.js
static WIKILINK_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"!?\[\[([^\]]+?)\]\]").unwrap()
});

/// Markdown link regex: [text](path)
static MD_LINK_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\[([^\]]*)\]\(([^)]+)\)").unwrap()
});

/// Inline tag regex: #tag or #parent/child (not inside code blocks)
static TAG_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:^|[\s,;])#([a-zA-Z][\w/-]*)").unwrap()
});

/// Block reference regex: ^block-id
static BLOCK_ID_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\^([a-zA-Z0-9-]+)\s*$").unwrap()
});

/// Rust Vault comment regex: %%...%%
static COMMENT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?s)%%.*?%%").unwrap()
});

#[derive(Debug, Clone, PartialEq)]
pub struct WikiLink {
    pub raw: String,
    pub path: String,
    pub subpath: Option<String>,
    pub display: Option<String>,
    pub is_embed: bool,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone)]
pub struct MarkdownLink {
    pub text: String,
    pub path: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone)]
pub struct InlineTag {
    pub tag: String,
    pub start: usize,
    pub end: usize,
}

/// Parse wikilink text into components.
/// Mirrors Rust Vault's parseLinktext: splits on # for subpath, | for display.
pub fn parse_linktext(linktext: &str) -> (String, Option<String>, Option<String>) {
    let (path_and_sub, display) = match linktext.split_once('|') {
        Some((left, right)) => (left, Some(right.to_string())),
        None => (linktext, None),
    };

    let (path, subpath) = match path_and_sub.split_once('#') {
        Some((p, s)) => (p.to_string(), Some(s.to_string())),
        None => (path_and_sub.to_string(), None),
    };

    (path, subpath, display)
}

/// Extract path component from link, stripping display and subpath.
/// Mirrors Rust Vault's pi() function.
pub fn extract_linkpath(link: &str) -> String {
    let (path, _, _) = parse_linktext(link);
    path
}

/// Extract all wikilinks from content.
pub fn extract_wikilinks(content: &str) -> Vec<WikiLink> {
    let mut links = Vec::new();
    for cap in WIKILINK_RE.captures_iter(content) {
        let full_match = cap.get(0).unwrap();
        let inner = &cap[1];
        let is_embed = full_match.as_str().starts_with('!');
        let (path, subpath, display) = parse_linktext(inner);

        links.push(WikiLink {
            raw: inner.to_string(),
            path,
            subpath,
            display,
            is_embed,
            start: full_match.start(),
            end: full_match.end(),
        });
    }
    links
}

/// Extract all markdown-style links from content.
pub fn extract_md_links(content: &str) -> Vec<MarkdownLink> {
    let mut links = Vec::new();
    for cap in MD_LINK_RE.captures_iter(content) {
        let full_match = cap.get(0).unwrap();
        links.push(MarkdownLink {
            text: cap[1].to_string(),
            path: cap[2].to_string(),
            start: full_match.start(),
            end: full_match.end(),
        });
    }
    links
}

/// Extract all inline tags from content.
pub fn extract_tags(content: &str) -> Vec<InlineTag> {
    let mut tags = Vec::new();
    for cap in TAG_RE.captures_iter(content) {
        let tag_match = cap.get(1).unwrap();
        tags.push(InlineTag {
            tag: format!("#{}", &cap[1]),
            start: tag_match.start() - 1,
            end: tag_match.end(),
        });
    }
    tags
}

/// Extract block IDs (^block-id at end of lines).
pub fn extract_block_ids(content: &str) -> Vec<(String, usize)> {
    let mut ids = Vec::new();
    for (line_num, line) in content.lines().enumerate() {
        if let Some(cap) = BLOCK_ID_RE.captures(line) {
            ids.push((cap[1].to_string(), line_num));
        }
    }
    ids
}

/// Strip Rust Vault %%comments%% from content.
pub fn strip_comments(content: &str) -> String {
    COMMENT_RE.replace_all(content, "").to_string()
}

/// Count words in content (excluding frontmatter and comments).
pub fn word_count(content: &str) -> usize {
    let stripped = strip_comments(content);
    stripped.split_whitespace().count()
}

/// Mirrors Rust Vault's uniqueFileLookup — case-insensitive filename to file paths.
/// Also resolves frontmatter aliases to paths.
#[derive(Debug, Default)]
pub struct FileLookup {
    map: HashMap<String, Vec<PathBuf>>,
    alias_map: HashMap<String, PathBuf>,
}

impl FileLookup {
    pub fn new() -> Self {
        Self { map: HashMap::new(), alias_map: HashMap::new() }
    }

    pub fn add_aliases(&mut self, path: &Path, aliases: &[String]) {
        for alias in aliases {
            self.alias_map.insert(alias.to_lowercase(), path.to_path_buf());
        }
    }

    pub fn remove_aliases(&mut self, path: &Path) {
        self.alias_map.retain(|_, v| v != path);
    }

    pub fn add(&mut self, path: PathBuf) {
        let name = path.file_name()
            .map(|n| n.to_slash_lossy().to_lowercase())
            .unwrap_or_default();
        self.map.entry(name).or_default().push(path);
    }

    pub fn remove(&mut self, path: &Path) {
        let name = path.file_name()
            .map(|n| n.to_slash_lossy().to_lowercase())
            .unwrap_or_default();
        if let Some(entries) = self.map.get_mut(&name) {
            entries.retain(|p| p != path);
            if entries.is_empty() {
                self.map.remove(&name);
            }
        }
    }

    /// Resolve link to file path(s). Mirrors getLinkpathDest.
    /// 1. Try exact lowercase name lookup
    /// 2. If no extension, append .md and retry
    /// 3. If multiple matches, return all (caller picks shortest)
    pub fn resolve(&self, linktext: &str) -> Vec<PathBuf> {
        let lower = linktext.to_lowercase();
        let basename = Path::new(&lower)
            .file_name()
            .map(|n| n.to_slash_lossy().to_string())
            .unwrap_or(lower.clone());

        if let Some(files) = self.map.get(&basename) {
            if !files.is_empty() {
                return files.clone();
            }
        }

        // No extension? Try .md
        if !basename.contains('.') {
            let with_md = format!("{basename}.md");
            if let Some(files) = self.map.get(&with_md) {
                return files.clone();
            }
        }

        // Alias fallback
        if let Some(path) = self.alias_map.get(&lower) {
            return vec![path.clone()];
        }

        Vec::new()
    }

    /// Pick best match: shortest path wins (Rust Vault's "shortest" link format).
    pub fn resolve_first(&self, linktext: &str) -> Option<PathBuf> {
        let mut matches = self.resolve(linktext);
        if matches.is_empty() {
            return None;
        }
        matches.sort_by_key(|p| p.to_slash_lossy().len());
        Some(matches.remove(0))
    }
}

/// Generate link text for a file, respecting config.
/// Mirrors Rust Vault's fileToLinktext.
pub fn file_to_linktext(
    target: &Path,
    source: &Path,
    lookup: &FileLookup,
    format: &LinkFormat,
    use_markdown_links: bool,
) -> String {
    let is_md = target.extension().is_some_and(|e| e == "md");

    let linktext = match format {
        LinkFormat::Shortest => {
            let basename = if is_md {
                target.file_stem()
                    .map(|s| s.to_slash_lossy().to_string())
                    .unwrap_or_default()
            } else {
                target.file_name()
                    .map(|s| s.to_slash_lossy().to_string())
                    .unwrap_or_default()
            };
            let matches = lookup.resolve(&basename);
            if matches.len() <= 1 {
                basename
            } else if is_md {
                target.with_extension("").to_slash_lossy().to_string()
            } else {
                target.to_slash_lossy().to_string()
            }
        }
        LinkFormat::Relative => {
            pathdiff::diff_paths(target, source.parent().unwrap_or(Path::new("")))
                .unwrap_or_else(|| target.to_path_buf())
                .to_slash_lossy()
                .to_string()
        }
        LinkFormat::Absolute => {
            if is_md {
                target.with_extension("").to_slash_lossy().to_string()
            } else {
                target.to_slash_lossy().to_string()
            }
        }
    };

    if use_markdown_links {
        let display = target.file_stem()
            .map(|s| s.to_slash_lossy().to_string())
            .unwrap_or_default();
        let encoded = linktext.replace(' ', "%20");
        format!("[{display}]({encoded})")
    } else {
        format!("[[{linktext}]]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_wikilink_parts() {
        let (path, sub, disp) = parse_linktext("folder/note#heading|Display");
        assert_eq!(path, "folder/note");
        assert_eq!(sub.unwrap(), "heading");
        assert_eq!(disp.unwrap(), "Display");
    }

    #[test]
    fn extract_links_from_content() {
        let md = "See [[note-a]] and [[folder/note-b#section|alt text]]. Embed: ![[image.png]]";
        let links = extract_wikilinks(md);
        assert_eq!(links.len(), 3);
        assert!(!links[0].is_embed);
        assert_eq!(links[0].path, "note-a");
        assert_eq!(links[1].display.as_deref(), Some("alt text"));
        assert!(links[2].is_embed);
    }

    #[test]
    fn extract_inline_tags() {
        let md = "Some text #rust and #programming/systems here";
        let tags = extract_tags(md);
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].tag, "#rust");
        assert_eq!(tags[1].tag, "#programming/systems");
    }

    #[test]
    fn alias_resolution() {
        let mut lookup = FileLookup::new();
        lookup.add(PathBuf::from("inbox.md"));
        lookup.add_aliases(Path::new("inbox.md"), &["home".into(), "start".into()]);

        assert_eq!(lookup.resolve_first("home"), Some(PathBuf::from("inbox.md")));
        assert_eq!(lookup.resolve_first("start"), Some(PathBuf::from("inbox.md")));
        assert_eq!(lookup.resolve_first("inbox"), Some(PathBuf::from("inbox.md")));

        lookup.remove_aliases(Path::new("inbox.md"));
        assert_eq!(lookup.resolve_first("home"), None);
    }

    #[test]
    fn strip_vault_comments() {
        let input = "Hello %%hidden%% world %%also\nhidden%% end";
        assert_eq!(strip_comments(input), "Hello  world  end");
    }

    #[test]
    fn word_count_works() {
        let input = "Hello world %%comment%% three words";
        assert_eq!(word_count(input), 4); // "Hello", "world", "three", "words"
    }

    #[test]
    fn file_lookup_resolve() {
        let mut lookup = FileLookup::new();
        lookup.add(PathBuf::from("notes/my-note.md"));
        lookup.add(PathBuf::from("archive/my-note.md"));
        lookup.add(PathBuf::from("unique.md"));

        assert_eq!(lookup.resolve("unique").len(), 1);
        assert_eq!(lookup.resolve("my-note").len(), 2);
        assert!(lookup.resolve("nonexistent").is_empty());
    }
}
