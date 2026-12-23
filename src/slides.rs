//! Slides: a note presented one part at a time. A line holding only `---` starts the next
//! slide (outside fenced code); front matter and `%%comments%%` are left out. Each slide is
//! rendered to HTML here, and the page adds links, embeds and images as in reading view.

use pulldown_cmark::{html, Options, Parser};

/// The Markdown of each slide, without empty ones.
pub fn split(content: &str) -> Vec<String> {
    let body = crate::export::strip_frontmatter_pub(content);
    let body = crate::links::strip_comments(body);
    let mut slides = Vec::new();
    let mut cur = String::new();
    let mut fence: Option<(char, usize)> = None;
    for raw in body.split('\n') {
        let line = raw.trim_end_matches('\r');
        let t = line.trim_start();
        if line.len() - t.len() < 4 {
            if let Some(c) = t.chars().next().filter(|c| *c == '`' || *c == '~') {
                let run = t.chars().take_while(|x| *x == c).count();
                if run >= 3 {
                    fence = match fence {
                        None => Some((c, run)),
                        Some((fc, flen)) if fc == c && run >= flen && t[run..].trim().is_empty() => None,
                        f => f,
                    };
                }
            }
        }
        if fence.is_none() && line.trim_end() == "---" {
            slides.push(std::mem::take(&mut cur));
            continue;
        }
        cur.push_str(line);
        cur.push('\n');
    }
    slides.push(cur);
    slides.into_iter().filter(|s| !s.trim().is_empty()).map(|s| s.trim_matches('\n').to_string() + "\n").collect()
}

/// Each slide as HTML.
pub fn render(content: &str) -> Vec<String> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    split(content)
        .iter()
        .map(|md| {
            let mut out = String::new();
            html::push_html(&mut out, Parser::new_ext(md, opts));
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_rule_lines_and_drops_empty_slides() {
        let s = split("---\ntitle: Deck\n---\n# One\n\n---\n\n## Two\ntext\n---\n---\n");
        assert_eq!(s, vec!["# One\n".to_string(), "## Two\ntext\n".to_string()]);
    }

    #[test]
    fn rules_inside_code_and_comments_do_not_split() {
        let s = split("# A\n```yaml\n---\nkey: v\n```\n%%\n---\n%%\n---\n# B\n");
        assert_eq!(s.len(), 2);
        assert!(s[0].contains("key: v"));
        assert_eq!(s[1], "# B\n");
    }

    #[test]
    fn renders_tables_and_tasks() {
        let h = render("| a | b |\n|---|---|\n| 1 | 2 |\n\n---\n- [x] done\n");
        assert_eq!(h.len(), 2);
        assert!(h[0].contains("<table>"));
        assert!(h[1].contains("checkbox"));
    }

    #[test]
    fn an_empty_note_has_no_slides() {
        assert!(render("---\na: 1\n---\n\n").is_empty());
    }
}
