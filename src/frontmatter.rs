use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Rust Vault frontmatter: YAML between --- delimiters.
/// parseFrontMatter / parseFrontMatterTags / parseFrontMatterAliases from app.js.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Frontmatter {
    #[serde(default)]
    pub tags: Vec<String>,

    #[serde(default)]
    pub aliases: Vec<String>,

    #[serde(default)]
    pub title: Option<String>,

    #[serde(default)]
    pub date: Option<String>,

    #[serde(default, flatten)]
    pub properties: HashMap<String, serde_yaml::Value>,
}

#[derive(Debug, Clone)]
pub struct FrontmatterBlock {
    pub frontmatter: Option<Frontmatter>,
    pub content_start: usize,
    pub raw_yaml: Option<String>,
}

/// Parse frontmatter from markdown content.
/// Matches Rust Vault's behavior: starts with ---, ends with --- or ..., on their own lines.
pub fn parse_frontmatter(content: &str) -> FrontmatterBlock {
    if !content.starts_with("---") {
        return FrontmatterBlock {
            frontmatter: None,
            content_start: 0,
            raw_yaml: None,
        };
    }

    let after_first = &content[3..];
    let newline_pos = after_first.find('\n');
    let Some(nl) = newline_pos else {
        return FrontmatterBlock {
            frontmatter: None,
            content_start: 0,
            raw_yaml: None,
        };
    };

    // Only whitespace allowed after opening ---
    if after_first[..nl].trim().is_empty() {
        let yaml_start = 3 + nl + 1;
        let rest = &content[yaml_start..];

        // Find closing --- or ...
        for (i, line) in rest.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed == "---" || trimmed == "..." {
                let yaml_end = yaml_start + rest.lines()
                    .take(i)
                    .map(|l| l.len() + 1)
                    .sum::<usize>();
                let raw_yaml = &content[yaml_start..yaml_end];
                let content_start = yaml_end + line.len() + 1;

                let fm: Option<Frontmatter> = serde_yaml::from_str(raw_yaml).ok();
                return FrontmatterBlock {
                    frontmatter: fm,
                    content_start: content_start.min(content.len()),
                    raw_yaml: Some(raw_yaml.to_string()),
                };
            }
        }
    }

    FrontmatterBlock {
        frontmatter: None,
        content_start: 0,
        raw_yaml: None,
    }
}

/// Get all tags: frontmatter tags + normalize (add # prefix if missing).
/// Mirrors parseFrontMatterTags from Rust Vault.
pub fn get_frontmatter_tags(fm: &Frontmatter) -> Vec<String> {
    fm.tags.iter()
        .map(|t| {
            if t.starts_with('#') {
                t.clone()
            } else {
                format!("#{t}")
            }
        })
        .collect()
}

/// Serialize frontmatter back to YAML string with --- delimiters.
/// Used by processFrontMatter equivalent.
pub fn serialize_frontmatter(fm: &Frontmatter) -> String {
    let yaml = serde_yaml::to_string(fm).unwrap_or_default();
    format!("---\n{yaml}---\n")
}

/// Replace frontmatter in content, preserving body.
pub fn replace_frontmatter(content: &str, new_fm: &Frontmatter) -> String {
    let block = parse_frontmatter(content);
    let body = &content[block.content_start..];
    format!("{}{}", serialize_frontmatter(new_fm), body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_basic_frontmatter() {
        let md = "---\ntags:\n  - rust\n  - vault\naliases:\n  - rv\n---\n# Hello\n";
        let block = parse_frontmatter(md);
        let fm = block.frontmatter.unwrap();
        assert_eq!(fm.tags, vec!["rust", "vault"]);
        assert_eq!(fm.aliases, vec!["rv"]);
        assert!(md[block.content_start..].starts_with("# Hello"));
    }

    #[test]
    fn no_frontmatter() {
        let md = "# Just a heading\n";
        let block = parse_frontmatter(md);
        assert!(block.frontmatter.is_none());
        assert_eq!(block.content_start, 0);
    }

    #[test]
    fn tags_get_hash_prefix() {
        let fm = Frontmatter {
            tags: vec!["rust".into(), "#already".into()],
            ..Default::default()
        };
        let tags = get_frontmatter_tags(&fm);
        assert_eq!(tags, vec!["#rust", "#already"]);
    }
}
