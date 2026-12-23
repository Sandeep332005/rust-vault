//! Format converter: rewrites Markdown written in other note apps into the forms Rust Vault
//! reads. Each rule can be turned on or off; front matter, fenced code and inline code are
//! never changed. Notes are snapshotted to `.vault-history` before they are rewritten, so
//! File recovery can undo a conversion.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use once_cell::sync::Lazy;
use regex::{Captures, Regex};
use serde::Serialize;

use crate::SlashPath;

pub struct Rule {
    pub id: &'static str,
    pub label: &'static str,
    pub example: &'static str,
}

pub const RULES: &[Rule] = &[
    Rule { id: "md-links", label: "Markdown links to notes become wikilinks", example: "[text](Some%20Note.md) → [[Some Note|text]]" },
    Rule { id: "roam-highlights", label: "Roam highlights", example: "^^text^^ → ==text==" },
    Rule { id: "bear-highlights", label: "Bear highlights", example: "::text:: → ==text==" },
    Rule { id: "html-marks", label: "HTML highlights", example: "<mark>text</mark> → ==text==" },
    Rule { id: "roam-todos", label: "Roam tasks", example: "{{[[TODO]]}} Call → - [ ] Call" },
    Rule { id: "roam-tags", label: "Roam page tags", example: "#[[Big Idea]] → #Big-Idea" },
    Rule { id: "bear-tags", label: "Bear multi-word tags", example: "#reading list# → #reading-list" },
];

/// Every note in the vault (vault-relative, `/` separated, without `.md`), for the md-links
/// rule: by lower-cased path, and how many notes share each lower-cased name.
#[derive(Default)]
pub struct Index {
    by_name: HashMap<String, usize>,
    by_path: HashMap<String, String>,
}

impl Index {
    pub fn new(notes: &[String]) -> Self {
        let mut ix = Index::default();
        for n in notes {
            let base = n.rsplit('/').next().unwrap_or(n).to_lowercase();
            *ix.by_name.entry(base).or_insert(0) += 1;
            ix.by_path.insert(n.to_lowercase(), n.clone());
        }
        ix
    }
}

/// The note being converted: its folder, and the vault's notes.
pub struct Ctx<'a> {
    pub dir: String,
    pub index: &'a Index,
}

impl<'a> Ctx<'a> {
    pub fn for_file(index: &'a Index, rel: &str) -> Self {
        let dir = rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        Ctx { dir: dir.to_string(), index }
    }
}

static SCHEME: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[A-Za-z][\w+.-]*:").unwrap());
static MD_LINK: Lazy<Regex> = Lazy::new(|| Regex::new(r"(!?)\[([^\]\n]*)\]\((<[^>\n]+>|[^)\s]+)\)").unwrap());
static ROAM_HL: Lazy<Regex> = Lazy::new(|| Regex::new(r"\^\^([^\^\n]+?)\^\^").unwrap());
static BEAR_HL: Lazy<Regex> = Lazy::new(|| Regex::new(r"(^|[^\w:])::([^\s:](?:[^:\n]*[^\s:])?)::($|[^\w:])").unwrap());
static HTML_MARK: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)<mark>([^<\n]*?)</mark>").unwrap());
static ROAM_TODO: Lazy<Regex> = Lazy::new(|| Regex::new(r"\{\{\[\[(TODO|DONE)\]\]\}\}|\{\{(TODO|DONE)\}\}").unwrap());
static ROAM_TAG: Lazy<Regex> = Lazy::new(|| Regex::new(r"#\[\[([^\[\]\n]+)\]\]").unwrap());
static BEAR_TAG: Lazy<Regex> = Lazy::new(|| Regex::new(r"(^|\s)#([^\s#][^#\n]*?\s[^#\n]*?[^\s#])#($|\s|[.,;:!?)])").unwrap());

fn tag_name(raw: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in raw.trim().chars() {
        if c.is_whitespace() { gap = true; continue; }
        if gap && !out.is_empty() { out.push('-'); }
        gap = false;
        if c.is_alphanumeric() || c == '_' || c == '-' || c == '/' { out.push(c); }
    }
    out
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) { out.push(h * 16 + l); i += 3; continue; }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// `[text](dest)` to `[[target|text]]` when `dest` is a note of this vault.
fn md_link(c: &Captures, ctx: &Ctx) -> Option<String> {
    if !c[1].is_empty() { return None; } // images and embeds stay as they are
    let text = &c[2];
    let mut dest = c[3].to_string();
    if dest.starts_with('<') { dest = dest[1..dest.len() - 1].to_string(); }
    if SCHEME.is_match(&dest) || dest.starts_with('#') { return None; }
    let (file, anchor) = match dest.split_once('#') { Some((f, a)) => (f.to_string(), Some(decode(a))), None => (dest.clone(), None) };
    let file = decode(&file);
    let lower = file.to_lowercase();
    if !lower.ends_with(".md") { return None; }
    let stem = &file[..file.len() - 3];
    // Resolve against the note's folder; a leading / means the vault root.
    let mut parts: Vec<&str> = if stem.starts_with('/') || ctx.dir.is_empty() { Vec::new() } else { ctx.dir.split('/').collect() };
    for seg in stem.trim_start_matches('/').split('/') {
        match seg {
            "" | "." => {}
            ".." => { parts.pop()?; }
            s => parts.push(s),
        }
    }
    let full = parts.join("/");
    let real = ctx.index.by_path.get(&full.to_lowercase())?.clone();
    let base = real.rsplit('/').next().unwrap_or(&real).to_string();
    let target = if ctx.index.by_name.get(&base.to_lowercase()).copied().unwrap_or(0) > 1 { real.clone() } else { base.clone() };
    if text.contains('|') || text.contains('[') { return None; }
    let mut out = String::from("[[");
    out.push_str(&target);
    if let Some(a) = anchor.filter(|a| !a.is_empty()) { out.push('#'); out.push_str(&a); }
    if !text.is_empty() && text != base && text != target { out.push('|'); out.push_str(text); }
    out.push_str("]]");
    Some(out)
}

fn apply_inline(seg: &str, rules: &[&str], ctx: &Ctx, counts: &mut HashMap<&'static str, usize>) -> String {
    let on = |id: &str| rules.contains(&id);
    let mut s = seg.to_string();
    let mut bump = |id: &'static str, n: usize| { if n > 0 { *counts.entry(id).or_insert(0) += n; } };
    if on("md-links") {
        let mut n = 0;
        s = MD_LINK.replace_all(&s, |c: &Captures| match md_link(c, ctx) { Some(w) => { n += 1; w } None => c[0].to_string() }).into_owned();
        bump("md-links", n);
    }
    if on("roam-highlights") {
        let mut n = 0;
        s = ROAM_HL.replace_all(&s, |c: &Captures| { n += 1; format!("=={}==", &c[1]) }).into_owned();
        bump("roam-highlights", n);
    }
    if on("bear-highlights") {
        let mut n = 0;
        // Neighbouring matches share a boundary character, so repeat until nothing changes.
        for _ in 0..8 {
            let before = n;
            s = BEAR_HL.replace_all(&s, |c: &Captures| { n += 1; format!("{}=={}=={}", &c[1], &c[2], &c[3]) }).into_owned();
            if n == before { break; }
        }
        bump("bear-highlights", n);
    }
    if on("html-marks") {
        let mut n = 0;
        s = HTML_MARK.replace_all(&s, |c: &Captures| { n += 1; format!("=={}==", &c[1]) }).into_owned();
        bump("html-marks", n);
    }
    if on("roam-todos") {
        let mut n = 0;
        s = ROAM_TODO.replace_all(&s, |c: &Captures| {
            n += 1;
            let w = c.get(1).or_else(|| c.get(2)).map(|m| m.as_str()).unwrap_or("TODO");
            if w == "DONE" { "[x]".to_string() } else { "[ ]".to_string() }
        }).into_owned();
        bump("roam-todos", n);
    }
    if on("roam-tags") {
        let mut n = 0;
        s = ROAM_TAG.replace_all(&s, |c: &Captures| {
            n += 1;
            let t = tag_name(&c[1]);
            if t.is_empty() || t.chars().all(|ch| ch.is_ascii_digit() || ch == '-' || ch == '/') { format!("[[{}]]", c[1].trim()) } else { format!("#{t}") }
        }).into_owned();
        bump("roam-tags", n);
    }
    if on("bear-tags") {
        let mut n = 0;
        for _ in 0..8 {
            let before = n;
            s = BEAR_TAG.replace_all(&s, |c: &Captures| {
                let t = tag_name(&c[2]);
                if t.is_empty() { return c[0].to_string(); }
                n += 1;
                format!("{}#{}{}", &c[1], t, &c[3])
            }).into_owned();
            if n == before { break; }
        }
        bump("bear-tags", n);
    }
    s
}

/// The converted text and how many changes each rule made.
pub fn convert_text(text: &str, rules: &[&str], ctx: &Ctx) -> (String, Vec<(&'static str, usize)>) {
    let mut counts: HashMap<&'static str, usize> = HashMap::new();
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<(char, usize)> = None;
    let mut in_fm = text.starts_with("---\n") || text.starts_with("---\r\n");
    let mut first = true;
    for (i, raw) in text.split('\n').enumerate() {
        if i > 0 { out.push('\n'); }
        let (line, cr) = match raw.strip_suffix('\r') { Some(l) => (l, "\r"), None => (raw, "") };
        if in_fm {
            out.push_str(raw);
            if !first && (line == "---" || line == "...") { in_fm = false; }
            first = false;
            continue;
        }
        let t = line.trim_start();
        if line.len() - t.len() < 4 {
            if let Some(c) = t.chars().next().filter(|c| *c == '`' || *c == '~') {
                let run = t.chars().take_while(|x| *x == c).count();
                if run >= 3 {
                    match fence {
                        None => { fence = Some((c, run)); out.push_str(raw); continue; }
                        Some((fc, flen)) if fc == c && run >= flen && t[run..].trim().is_empty() => { fence = None; out.push_str(raw); continue; }
                        _ => {}
                    }
                }
            }
        }
        if fence.is_some() { out.push_str(raw); continue; }

        let mut new_line = String::with_capacity(line.len());
        let mut last = 0;
        for (start, seg) in crate::footnotes::outside_code(line) {
            new_line.push_str(&line[last..start]);
            new_line.push_str(&apply_inline(seg, rules, ctx, &mut counts));
            last = start + seg.len();
        }
        new_line.push_str(&line[last..]);
        // A Roam task at the start of a line becomes a list item.
        if rules.contains(&"roam-todos") && t.starts_with("{{") {
            let nt = new_line.trim_start();
            if nt.starts_with("[ ]") || nt.starts_with("[x]") {
                let indent = &new_line[..new_line.len() - nt.len()];
                new_line = format!("{indent}- {nt}");
            }
        }
        out.push_str(&new_line);
        out.push_str(cr);
    }
    let mut list: Vec<(&'static str, usize)> = RULES.iter().filter_map(|r| counts.get(r.id).map(|n| (r.id, *n))).collect();
    list.retain(|(_, n)| *n > 0);
    (out, list)
}

#[derive(Debug, Serialize)]
pub struct FileChange {
    pub path: String,
    pub changes: usize,
    pub rules: HashMap<&'static str, usize>,
}

/// Converts every note (or just `only`), returning what changed. With `apply`, each changed
/// note is snapshotted and rewritten.
pub fn convert_vault(vault: &mut crate::vault::Vault, rules: &[&str], only: Option<&str>, apply: bool) -> anyhow::Result<Vec<FileChange>> {
    let root = vault.root().to_path_buf();
    let mut files: Vec<PathBuf> = vault.get_markdown_files();
    files.sort();
    let notes: Vec<String> = files.iter().map(|p| { let s = p.to_slash_lossy(); s.strip_suffix(".md").unwrap_or(&s).to_string() }).collect();
    let index = Index::new(&notes);
    let mut out = Vec::new();
    for p in files {
        let rel = p.to_slash_lossy().to_string();
        if let Some(o) = only { if o != rel { continue; } }
        let Ok(content) = std::fs::read_to_string(root.join(&p)) else { continue };
        let (new, counts) = convert_text(&content, rules, &Ctx::for_file(&index, &rel));
        if new == content || counts.is_empty() { continue; }
        if apply {
            snapshot(&root, &rel, &content)?;
            vault.modify_note(&p, &new)?;
        }
        out.push(FileChange { path: rel, changes: counts.iter().map(|(_, n)| n).sum(), rules: counts.into_iter().collect() });
    }
    Ok(out)
}

/// Saves `content` as a File recovery snapshot of `rel`, keeping an existing one from the same second.
pub fn snapshot(root: &Path, rel: &str, content: &str) -> std::io::Result<()> {
    let dir = root.join(".vault-history").join(rel);
    std::fs::create_dir_all(&dir)?;
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    let f = dir.join(format!("{ts}.md"));
    if !f.exists() { std::fs::write(f, content)?; }
    Ok(())
}

/// Rule ids from a comma-separated list; unknown ones are dropped. Empty means every rule.
pub fn parse_rules(list: &str) -> Vec<&'static str> {
    let want: Vec<&str> = list.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    RULES.iter().map(|r| r.id).filter(|id| want.is_empty() || want.contains(id)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    static IX: Lazy<Index> = Lazy::new(|| Index::new(&["Some Note".into(), "projects/Plan".into(), "a/Dup".into(), "b/Dup".into()]));
    fn ctx() -> Ctx<'static> { Ctx::for_file(&IX, "Root.md") }
    fn all() -> Vec<&'static str> { RULES.iter().map(|r| r.id).collect() }

    #[test]
    fn highlights_from_three_apps() {
        let (s, c) = convert_text("^^roam^^ and ::bear:: and <mark>html</mark>\n", &all(), &ctx());
        assert_eq!(s, "==roam== and ==bear== and ==html==\n");
        assert_eq!(c.iter().map(|(_, n)| n).sum::<usize>(), 3);
    }

    #[test]
    fn rust_paths_are_not_bear_highlights() {
        let (s, c) = convert_text("use std::fs::read and a::b and ::x:: ::y::\n", &["bear-highlights"], &ctx());
        assert_eq!(s, "use std::fs::read and a::b and ==x== ==y==\n");
        assert_eq!(c, vec![("bear-highlights", 2)]);
    }

    #[test]
    fn markdown_links_to_notes_only() {
        let c = ctx();
        let (s, _) = convert_text("[Some Note](Some%20Note.md) [plan](projects/Plan.md#Goals) [x](https://e.com/a.md) ![i](pic.png) [d](a/Dup.md) [m](Missing.md)\n", &["md-links"], &c);
        assert_eq!(s, "[[Some Note]] [[Plan#Goals|plan]] [x](https://e.com/a.md) ![i](pic.png) [[a/Dup|d]] [m](Missing.md)\n");
        let inner = Ctx::for_file(&IX, "projects/Plan.md");
        let (s2, _) = convert_text("[up](../Some%20Note.md) [<sp>](<../Some Note.md>)\n", &["md-links"], &inner);
        assert_eq!(s2, "[[Some Note|up]] [[Some Note|<sp>]]\n");
    }

    #[test]
    fn roam_tasks_and_tags() {
        let (s, _) = convert_text("{{[[TODO]]}} Call Sam\n  - {{[[DONE]]}} Ship\n#[[Big Idea]] and #[[2024]]\n", &all(), &ctx());
        assert_eq!(s, "- [ ] Call Sam\n  - [x] Ship\n#Big-Idea and [[2024]]\n");
    }

    #[test]
    fn bear_tags_need_two_words_and_skip_headings() {
        let (s, c) = convert_text("# Heading #\nSee #reading list# and #to do#.\n", &["bear-tags"], &ctx());
        assert_eq!(s, "# Heading #\nSee #reading-list and #to-do.\n");
        assert_eq!(c, vec![("bear-tags", 2)]);
    }

    #[test]
    fn front_matter_and_code_are_left_alone() {
        let doc = "---\nnote: ^^keep^^\n---\n`^^code^^` ^^yes^^\n```\n^^fenced^^\n```\r\n";
        let (s, _) = convert_text(doc, &all(), &ctx());
        assert_eq!(s, "---\nnote: ^^keep^^\n---\n`^^code^^` ==yes==\n```\n^^fenced^^\n```\r\n");
    }

    #[test]
    fn rule_lists() {
        assert_eq!(parse_rules("bear-tags, nope ,roam-todos"), vec!["roam-todos", "bear-tags"]);
        assert_eq!(parse_rules("").len(), RULES.len());
    }
}
