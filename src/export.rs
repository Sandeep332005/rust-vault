use std::collections::HashMap;
use std::path::{Path, PathBuf};
use crate::SlashPath;

use regex::Regex;

use crate::links::FileLookup;
use crate::metadata::MetadataCache;

const CSS: &str = "body{max-width:48em;margin:2em auto;padding:0 1em;\
font-family:system-ui;line-height:1.6;color:#1a1a1a}\
a{color:#7c3aed;text-decoration:none}a:hover{text-decoration:underline}\
pre{background:#f5f5f5;padding:1em;overflow-x:auto;border-radius:4px}\
code{background:#f5f5f5;padding:0.2em 0.4em;border-radius:3px}\
.backlinks{border-top:1px solid #e5e5e5;margin-top:2em;padding-top:1em;color:#666}\
.backlinks a{color:#7c3aed}.tag{color:#059669;font-size:0.9em}\
nav{background:#fafafa;padding:1em;border-radius:4px;margin-bottom:2em}\
nav a{margin-right:1em}.embed{background:#fafafa;border-left:3px solid #7c3aed;\
padding:0.5em 1em;margin:1em 0}h1,h2,h3{margin-top:1.5em}\
.unresolved{color:#dc2626;text-decoration:underline dotted}\
.callout{border-left:4px solid #7c3aed;background:#faf5ff;padding:0.75em 1em;\
margin:1em 0;border-radius:4px}\
.callout-title{font-weight:600;margin-bottom:0.3em}\
.callout.warning{border-color:#f59e0b;background:#fffbeb}\
.callout.danger,.callout.bug{border-color:#dc2626;background:#fef2f2}\
.callout.tip,.callout.hint{border-color:#10b981;background:#ecfdf5}\
.callout.example{border-color:#6366f1;background:#eef2ff}\
.callout.quote{border-color:#6b7280;background:#f9fafb}";

pub struct ExportOptions {
    pub out_dir: PathBuf,
    pub vault_root: PathBuf,
}

pub fn export_vault(
    metadata: &MetadataCache,
    opts: &ExportOptions,
) -> crate::error::Result<u32> {
    std::fs::create_dir_all(&opts.out_dir)?;
    let mut exported = 0u32;

    for (rel_path, cached) in &metadata.file_cache {
        if rel_path.extension().is_some_and(|e| e == "canvas") {
            continue;
        }

        let md_content = std::fs::read_to_string(opts.vault_root.join(rel_path))
            .unwrap_or_default();

        let body = strip_frontmatter(&md_content);
        let body = crate::links::strip_comments(body);
        let converted = convert_wikilinks(&body, &metadata.file_lookup, metadata, &opts.vault_root);

        let with_callouts = convert_callouts(&converted);

        let parser = pulldown_cmark::Parser::new(&with_callouts);
        let mut html_body = String::new();
        pulldown_cmark::html::push_html(&mut html_body, parser);

        html_body = convert_tags_in_html(&html_body);

        let title = cached.frontmatter.as_ref()
            .and_then(|fm| fm.title.as_deref())
            .or_else(|| cached.headings.first().map(|h| h.text.as_str()))
            .unwrap_or_else(|| rel_path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled"));

        let backlinks_html = render_backlinks(metadata, rel_path);

        let tags_html = if !cached.tags.is_empty() {
            let tags: Vec<String> = cached.tags.iter()
                .map(|t| format!("<span class=\"tag\">{}</span>", t.tag))
                .collect();
            format!("<p>{}</p>", tags.join(" "))
        } else {
            String::new()
        };

        let page = format!(
            "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\">\
            <title>{title}</title><style>{CSS}</style></head><body>\
            <nav><a href=\"/index.html\">Index</a> <a href=\"/tags.html\">Tags</a></nav>\
            {html_body}{tags_html}{backlinks_html}</body></html>"
        );

        let html_path = opts.out_dir.join(rel_path.with_extension("html"));
        if let Some(parent) = html_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&html_path, page)?;
        exported += 1;
    }

    generate_index(metadata, &opts.out_dir)?;
    generate_tag_pages(metadata, &opts.out_dir)?;
    copy_attachments(&opts.vault_root, &opts.out_dir)?;

    Ok(exported)
}

pub fn publish_site(
    metadata: &MetadataCache,
    opts: &ExportOptions,
    site_title: &str,
) -> crate::error::Result<u32> {
    let count = export_vault(metadata, opts)?;

    let page_404 = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
        <title>Not Found – {site_title}</title><style>{CSS}</style></head><body>\
        <h1>404 — Page Not Found</h1>\
        <p><a href=\"/index.html\">Back to {site_title}</a></p></body></html>"
    );
    std::fs::write(opts.out_dir.join("404.html"), page_404)?;

    let mut urls = Vec::new();
    for rel_path in metadata.file_cache.keys() {
        if rel_path.extension().is_some_and(|e| e == "md") {
            urls.push(format!("  <url><loc>/{}</loc></url>",
                rel_path.with_extension("html").to_slash_lossy()));
        }
    }
    let sitemap = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n\
        {}\n</urlset>",
        urls.join("\n")
    );
    std::fs::write(opts.out_dir.join("sitemap.xml"), sitemap)?;

    std::fs::write(
        opts.out_dir.join("robots.txt"),
        "User-agent: *\nAllow: /\nSitemap: /sitemap.xml\n",
    )?;

    Ok(count)
}

pub fn strip_frontmatter_pub(content: &str) -> &str {
    strip_frontmatter(content)
}

fn strip_frontmatter(content: &str) -> &str {
    if !content.starts_with("---") {
        return content;
    }
    if let Some(end) = content[3..].find("\n---") {
        let skip = 3 + end + 4;
        if skip < content.len() {
            return &content[skip..];
        }
    }
    content
}

fn convert_wikilinks(
    content: &str,
    lookup: &FileLookup,
    _metadata: &MetadataCache,
    vault_root: &Path,
) -> String {
    let re = Regex::new(r"!\[\[([^\]]+?)\]\]|\[\[([^\]]+?)\]\]").unwrap();

    re.replace_all(content, |caps: &regex::Captures| {
        if let Some(inner) = caps.get(1) {
            let inner = inner.as_str();
            let (path_part, _, _) = crate::links::parse_linktext(inner);

            let lower = path_part.to_lowercase();
            if lower.ends_with(".png") || lower.ends_with(".jpg") || lower.ends_with(".jpeg")
                || lower.ends_with(".gif") || lower.ends_with(".svg") || lower.ends_with(".webp") {
                return format!("![{inner}]({path_part})");
            }

            if let Some(dest) = lookup.resolve_first(&path_part) {
                let abs = vault_root.join(&dest);
                if let Ok(embedded) = std::fs::read_to_string(&abs) {
                    let body = strip_frontmatter(&embedded);
                    return format!("\n<div class=\"embed\">\n\n{body}\n\n</div>\n");
                }
            }
            format!("*[embed: {inner}]*")
        } else if let Some(inner) = caps.get(2) {
            let inner = inner.as_str();
            let (path_part, subpath, display) = crate::links::parse_linktext(inner);
            let display_text = display.unwrap_or_else(|| path_part.clone());

            if let Some(dest) = lookup.resolve_first(&path_part) {
                let mut href = dest.with_extension("html").to_slash_lossy().to_string();
                if let Some(heading) = &subpath {
                    let anchor = heading.to_lowercase().replace(' ', "-");
                    href = format!("{href}#{anchor}");
                }
                format!("[{display_text}]({href})")
            } else {
                format!("<span class=\"unresolved\" title=\"unresolved\">{display_text}</span>")
            }
        } else {
            caps[0].to_string()
        }
    }).to_string()
}

fn convert_callouts(content: &str) -> String {
    let re = Regex::new(r"(?m)^> \[!(\w+)\][-+]? ?([^\n]*)\n((?:>.*\n?)*)").unwrap();
    re.replace_all(content, |caps: &regex::Captures| {
        let callout_type = caps[1].to_lowercase();
        let title = if caps[2].is_empty() {
            capitalize(&callout_type)
        } else {
            caps[2].to_string()
        };
        let body_lines: String = caps[3].lines()
            .map(|l| l.strip_prefix("> ").or_else(|| l.strip_prefix(">")).unwrap_or(l))
            .collect::<Vec<_>>()
            .join("\n");

        let css_class = match callout_type.as_str() {
            "warning" | "caution" | "attention" => "callout warning",
            "danger" | "error" | "bug" | "fail" | "failure" | "missing" => "callout danger",
            "tip" | "hint" | "important" => "callout tip",
            "example" => "callout example",
            "quote" | "cite" => "callout quote",
            _ => "callout",
        };

        format!("<div class=\"{css_class}\">\n<div class=\"callout-title\">{title}</div>\n\n{body_lines}\n</div>\n")
    }).to_string()
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        None => String::new(),
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
    }
}

fn convert_tags_in_html(html: &str) -> String {
    let re = Regex::new(r"(^|[\s>])#([a-zA-Z][\w/-]*)").unwrap();
    re.replace_all(html, |caps: &regex::Captures| {
        let prefix = &caps[1];
        let tag = &caps[2];
        format!("{prefix}<a class=\"tag\" href=\"/tags.html#{tag}\">#{tag}</a>")
    }).to_string()
}

fn render_backlinks(metadata: &MetadataCache, target: &Path) -> String {
    let backlinks = metadata.get_backlinks(target);
    if backlinks.is_empty() {
        return String::new();
    }

    let mut html = String::from("<div class=\"backlinks\"><h3>Backlinks</h3><ul>");
    let mut bl: Vec<_> = backlinks.keys().collect();
    bl.sort();
    for src in bl {
        let href = src.with_extension("html").to_slash_lossy().to_string();
        let name = src.file_stem()
            .map(|s| s.to_slash_lossy().to_string())
            .unwrap_or_default();
        html.push_str(&format!("<li><a href=\"{href}\">{name}</a></li>"));
    }
    html.push_str("</ul></div>");
    html
}

fn generate_index(metadata: &MetadataCache, out_dir: &Path) -> crate::error::Result<()> {
    let mut paths: Vec<_> = metadata.file_cache.keys()
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .collect();
    paths.sort();

    let mut list = String::new();
    for path in &paths {
        let href = path.with_extension("html").to_slash_lossy().to_string();
        let name = path.file_stem()
            .map(|s| s.to_slash_lossy().to_string())
            .unwrap_or_default();
        let folder = path.parent()
            .filter(|p| p != &Path::new(""))
            .map(|p| format!(" <small style=\"color:#999\">{}/</small>", p.display()))
            .unwrap_or_default();
        list.push_str(&format!("<li><a href=\"{href}\">{name}</a>{folder}</li>\n"));
    }

    let total = paths.len();
    let total_links: u32 = metadata.resolved_links.values()
        .flat_map(|m| m.values()).sum();
    let tags = metadata.get_all_tags();

    let page = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\">\
        <title>Vault Index</title><style>{CSS}</style></head><body>\
        <h1>Vault Index</h1>\
        <p>{total} notes &middot; {total_links} links &middot; {} tags</p>\
        <ul>{list}</ul></body></html>",
        tags.len()
    );
    std::fs::write(out_dir.join("index.html"), page)?;
    Ok(())
}

fn generate_tag_pages(metadata: &MetadataCache, out_dir: &Path) -> crate::error::Result<()> {
    let all_tags = metadata.get_all_tags();
    let mut sorted: Vec<_> = all_tags.iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(a.1));

    let mut tag_files: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for (path, cached) in &metadata.file_cache {
        for t in &cached.tags {
            tag_files.entry(t.tag.clone()).or_default().push(path.clone());
        }
        if let Some(fm) = &cached.frontmatter {
            for t in &fm.tags {
                let tag = if t.starts_with('#') { t.clone() } else { format!("#{t}") };
                tag_files.entry(tag).or_default().push(path.clone());
            }
        }
    }

    let mut list = String::new();
    for (tag, count) in &sorted {
        let anchor = tag.trim_start_matches('#');
        list.push_str(&format!("<h3 id=\"{anchor}\">{tag} ({count})</h3><ul>"));
        if let Some(files) = tag_files.get(*tag) {
            let mut files = files.clone();
            files.sort();
            files.dedup();
            for f in &files {
                let href = f.with_extension("html").to_slash_lossy().to_string();
                let name = f.file_stem()
                    .map(|s| s.to_slash_lossy().to_string())
                    .unwrap_or_default();
                list.push_str(&format!("<li><a href=\"{href}\">{name}</a></li>"));
            }
        }
        list.push_str("</ul>");
    }

    let page = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\">\
        <title>Tags</title><style>{CSS}</style></head><body>\
        <nav><a href=\"index.html\">Index</a></nav>\
        <h1>Tags ({} unique)</h1>{list}</body></html>",
        sorted.len()
    );
    std::fs::write(out_dir.join("tags.html"), page)?;
    Ok(())
}

fn copy_attachments(vault_root: &Path, out_dir: &Path) -> crate::error::Result<()> {
    let extensions = ["png", "jpg", "jpeg", "gif", "svg", "webp", "pdf", "mp3", "mp4", "wav"];

    for entry in walkdir::WalkDir::new(vault_root)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
    {
        let path = entry.path();
        if path.starts_with(vault_root.join(crate::config::CONFIG_DIR))
            || path.starts_with(vault_root.join(crate::config::LEGACY_CONFIG_DIR))
            || path.starts_with(vault_root.join(".trash"))
            || path.starts_with(vault_root.join("_site"))
        {
            continue;
        }

        let ext = path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        if extensions.contains(&ext.as_str()) {
            let rel = path.strip_prefix(vault_root).unwrap_or(path);
            let dest = out_dir.join(rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(path, dest)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_frontmatter_works() {
        let with_fm = "---\ntitle: Test\n---\n# Content";
        assert_eq!(strip_frontmatter(with_fm), "\n# Content");

        let without = "# No frontmatter";
        assert_eq!(strip_frontmatter(without), without);
    }

    #[test]
    fn wikilink_to_html_link() {
        let mut lookup = FileLookup::new();
        lookup.add(PathBuf::from("notes/target.md"));
        let metadata = MetadataCache::new();
        let root = PathBuf::from("/tmp/fake");

        let input = "See [[target]] and [[missing]] here.";
        let result = convert_wikilinks(input, &lookup, &metadata, &root);
        assert!(result.contains("[target](notes/target.html)"));
        assert!(result.contains("class=\"unresolved\""));
    }

    #[test]
    fn wikilink_with_display_text() {
        let mut lookup = FileLookup::new();
        lookup.add(PathBuf::from("my-note.md"));
        let metadata = MetadataCache::new();
        let root = PathBuf::from("/tmp/fake");

        let input = "[[my-note|Custom Display]]";
        let result = convert_wikilinks(input, &lookup, &metadata, &root);
        assert!(result.contains("[Custom Display](my-note.html)"));
    }

    #[test]
    fn wikilink_heading_anchor() {
        let mut lookup = FileLookup::new();
        lookup.add(PathBuf::from("doc.md"));
        let metadata = MetadataCache::new();
        let root = PathBuf::from("/tmp/fake");

        let input = "[[doc#My Section]]";
        let result = convert_wikilinks(input, &lookup, &metadata, &root);
        assert!(result.contains("doc.html#my-section"));
    }

    #[test]
    fn image_embed_to_markdown() {
        let lookup = FileLookup::new();
        let metadata = MetadataCache::new();
        let root = PathBuf::from("/tmp/fake");

        let input = "![[photo.png]]";
        let result = convert_wikilinks(input, &lookup, &metadata, &root);
        assert!(result.contains("![photo.png](photo.png)"));
    }

    #[test]
    fn callout_conversion() {
        let input = "> [!warning] Be careful\n> This is dangerous\n> Very dangerous\n";
        let result = convert_callouts(input);
        assert!(result.contains("class=\"callout warning\""));
        assert!(result.contains("Be careful"));
        assert!(result.contains("This is dangerous"));
    }

    #[test]
    fn callout_default_title() {
        let input = "> [!tip]\n> A helpful tip\n";
        let result = convert_callouts(input);
        assert!(result.contains("Tip"));
        assert!(result.contains("class=\"callout tip\""));
    }
}
