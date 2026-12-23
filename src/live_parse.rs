//! Shared Live Preview Markdown parser core.
//!
//! Used by the native Rust crate (tests, CLI, backend) and compiled to WASM
//! (`#[cfg(target_arch = "wasm32")]`) as the single source of truth for the
//! CodeMirror 6 Live Preview editor — eliminating JS↔Rust parsing drift.

use once_cell::sync::Lazy;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use regex::Regex;
use serde::{Deserialize, Serialize};

static IMG_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\.(png|jpe?g|gif|svg|webp|avif|bmp)$").unwrap());
static PDF_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\.pdf$").unwrap());
static AUDIO_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\.(mp3|wav|m4a|ogg|flac|webm)$").unwrap());
static VIDEO_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\.(mp4|mov|mkv|ogv)$").unwrap());
static CALLOUT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\s*>\s*\[!([\w-]+)\]([+-]?)\s*(.*)$").unwrap());
static WIKILINK_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(!?)\[\[([^\]\n|#]+)(#[^\]\n|]*)?(?:\|([^\]\n]+))?\]\]").unwrap());
static WIKILINK_SIMPLE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\[\[[^\]\n]+\]\]").unwrap());
static TAG_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(^|[\s(])(#[\p{L}\p{N}_/-]*[\p{L}_/-][\p{L}\p{N}_/-]*)").unwrap());
static HIGHLIGHT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"==([^=\n]+)==").unwrap());
static IMG_ALT_WIDTH_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(.*?)\|(\d+)(?:x\d+)?$").unwrap());
static ALIAS_WIDTH_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(\d+)(?:x\d+)?$").unwrap());
static SEP_CELL_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^:?-+:?$").unwrap());
static FM_KV_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^([\w.-]+):\s*(.*)$").unwrap());
static FM_LIST_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*-\s+").unwrap());
static QUOTE_PREFIX_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*>\s?").unwrap());
static TASK_LINE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\s*[-*+]\s+\[( |x|X)\]\s+(.*)$").unwrap());
static BULLET_LINE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*[-*+]\s+(.*)$").unwrap());
static ORDERED_LINE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*\d+[.)]\s+(.*)$").unwrap());
static HEADING_LINE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(#{1,6})\s+(.*)$").unwrap());

// Inline HTML regexes (input is HTML-escaped first).
static INLINE_CODE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"`([^`]+)`").unwrap());
static INLINE_WIKI_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\[\[([^\]|#]+)(#[^\]|]*)?(?:\|([^\]]+))?\]\]").unwrap());
static INLINE_LINK_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\[([^\]]+)\]\(([^)\s]+)\)").unwrap());
static INLINE_BOLD_STAR_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\*\*([^*]+)\*\*").unwrap());
static INLINE_BOLD_US_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"__([^_]+)__").unwrap());
static INLINE_EM_STAR_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\*([^*]+)\*").unwrap());
static INLINE_EM_US_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(^|[^\w])_([^_]+)_([^\w]|$)").unwrap());
static INLINE_STRIKE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"~~([^~]+)~~").unwrap());
static INLINE_HL_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"==([^=]+)==").unwrap());

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Image,
    Pdf,
    Audio,
    Video,
    Note,
}

pub fn media_kind(target: &str) -> MediaKind {
    if IMG_RE.is_match(target) {
        MediaKind::Image
    } else if PDF_RE.is_match(target) {
        MediaKind::Pdf
    } else if AUDIO_RE.is_match(target) {
        MediaKind::Audio
    } else if VIDEO_RE.is_match(target) {
        MediaKind::Video
    } else {
        MediaKind::Note
    }
}

pub fn callout_meta(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "abstract" | "summary" | "tldr" => ("assignment", "teal"),
        "info" => ("info", "blue"),
        "todo" => ("check_circle", "blue"),
        "tip" | "hint" | "important" => ("local_fire_department", "cyan"),
        "success" | "check" | "done" => ("check", "green"),
        "question" | "help" | "faq" => ("help", "orange"),
        "warning" | "caution" | "attention" => ("warning", "orange"),
        "failure" | "fail" | "missing" => ("close", "red"),
        "danger" | "error" => ("bolt", "red"),
        "bug" => ("bug_report", "red"),
        "example" => ("list", "purple"),
        "quote" | "cite" => ("format_quote", "gray"),
        _ => ("edit", "blue"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalloutHeader {
    pub kind: String,
    pub fold: String,
    pub title: String,
    pub icon: String,
    pub color: String,
}

pub fn parse_callout_header(line: &str) -> Option<CalloutHeader> {
    let caps = CALLOUT_RE.captures(line)?;
    let kind = caps[1].to_ascii_lowercase();
    let (icon, color) = callout_meta(&kind);
    Some(CalloutHeader {
        kind,
        fold: caps[2].to_string(),
        title: caps[3].trim().to_string(),
        icon: icon.to_string(),
        color: color.to_string(),
    })
}

pub fn esc_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Minimal inline Markdown for table cells, callout titles/bodies, and canvas cards.
/// Input is HTML-escaped first, so only safe inline tags can appear.
pub fn inline_html(text: &str) -> String {
    let mut h = esc_html(text);
    h = INLINE_CODE_RE.replace_all(&h, "<code>$1</code>").into_owned();
    h = INLINE_WIKI_RE
        .replace_all(&h, |caps: &regex::Captures| {
            let t = &caps[1];
            let sub = caps.get(2).map_or("", |m| m.as_str());
            let label = caps
                .get(3)
                .map(|m| m.as_str().to_string())
                .unwrap_or_else(|| format!("{t}{sub}"));
            format!("<span class=\"cm-rv-wikilink\" data-target=\"{t}{sub}\">{label}</span>")
        })
        .into_owned();
    h = INLINE_LINK_RE
        .replace_all(&h, "<span class=\"cm-rv-link\" data-url=\"$2\">$1</span>")
        .into_owned();
    h = INLINE_BOLD_STAR_RE
        .replace_all(&h, "<strong>$1</strong>")
        .into_owned();
    h = INLINE_BOLD_US_RE
        .replace_all(&h, "<strong>$1</strong>")
        .into_owned();
    h = INLINE_EM_STAR_RE.replace_all(&h, "<em>$1</em>").into_owned();
    // Apply underscore emphasis iteratively for adjacent matches like `_a_ _b_`.
    loop {
        let next = INLINE_EM_US_RE
            .replace(&h, "$1<em>$2</em>$3")
            .into_owned();
        if next == h {
            break;
        }
        h = next;
    }
    h = INLINE_STRIKE_RE.replace_all(&h, "<del>$1</del>").into_owned();
    h = INLINE_HL_RE.replace_all(&h, "<mark>$1</mark>").into_owned();
    h
}

/// Converts small Markdown blocks (callout bodies, canvas cards) into safe HTML.
pub fn block_html(lines: &[&str]) -> String {
    let mut html = String::new();
    let mut list: Option<&'static str> = None;
    let mut para: Vec<&str> = Vec::new();

    let close = |html: &mut String, list: &mut Option<&'static str>| {
        if let Some(tag) = list.take() {
            html.push_str("</");
            html.push_str(tag);
            html.push('>');
        }
    };
    let flush = |html: &mut String, para: &mut Vec<&str>| {
        if !para.is_empty() {
            html.push_str("<p>");
            for (i, line) in para.iter().enumerate() {
                if i > 0 {
                    html.push_str("<br>");
                }
                html.push_str(&inline_html(line));
            }
            html.push_str("</p>");
            para.clear();
        }
    };

    for &l in lines {
        if l.trim().is_empty() {
            flush(&mut html, &mut para);
            close(&mut html, &mut list);
            continue;
        }
        if let Some(caps) = TASK_LINE_RE.captures(l) {
            flush(&mut html, &mut para);
            if list != Some("ul") {
                close(&mut html, &mut list);
                html.push_str("<ul class=\"cm-rv-tasks\">");
                list = Some("ul");
            }
            let checked = if &caps[1] != " " { " checked" } else { "" };
            html.push_str("<li><input type=\"checkbox\" disabled");
            html.push_str(checked);
            html.push_str("> ");
            html.push_str(&inline_html(&caps[2]));
            html.push_str("</li>");
            continue;
        }
        if let Some(caps) = BULLET_LINE_RE.captures(l) {
            flush(&mut html, &mut para);
            if list != Some("ul") {
                close(&mut html, &mut list);
                html.push_str("<ul>");
                list = Some("ul");
            }
            html.push_str("<li>");
            html.push_str(&inline_html(&caps[1]));
            html.push_str("</li>");
            continue;
        }
        if let Some(caps) = ORDERED_LINE_RE.captures(l) {
            flush(&mut html, &mut para);
            if list != Some("ol") {
                close(&mut html, &mut list);
                html.push_str("<ol>");
                list = Some("ol");
            }
            html.push_str("<li>");
            html.push_str(&inline_html(&caps[1]));
            html.push_str("</li>");
            continue;
        }
        if let Some(caps) = HEADING_LINE_RE.captures(l) {
            flush(&mut html, &mut para);
            close(&mut html, &mut list);
            let lvl = caps[1].len();
            html.push_str(&format!("<h{lvl}>{}</h{lvl}>", inline_html(&caps[2])));
            continue;
        }
        close(&mut html, &mut list);
        para.push(l);
    }
    flush(&mut html, &mut para);
    close(&mut html, &mut list);
    html
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontmatterBlock {
    /// Byte offset of the newline ending the closing `---` line (or doc.len()).
    pub to: usize,
    pub entries: Vec<(String, String)>,
}

pub fn parse_frontmatter(doc: &str) -> Option<FrontmatterBlock> {
    if !doc.starts_with("---\n") {
        return None;
    }
    let end = doc[4..].find("\n---").map(|i| i + 4)?;
    let after = doc[end + 4..].find('\n').map(|i| end + 4 + i);
    let to = after.unwrap_or(doc.len());
    if !doc[end + 4..to].trim().is_empty() {
        return None;
    }
    let mut entries: Vec<(String, String)> = Vec::new();
    for line in doc[4..end].split('\n') {
        if let Some(caps) = FM_KV_RE.captures(line) {
            let k = caps[1].to_string();
            let v = caps[2]
                .trim_start_matches('[')
                .trim_end_matches(']')
                .to_string();
            entries.push((k, v));
        } else if FM_LIST_RE.is_match(line) {
            if let Some((_, val)) = entries.last_mut() {
                let item = FM_LIST_RE.replace(line, "");
                if !val.is_empty() {
                    val.push_str(", ");
                }
                val.push_str(&item);
            }
        }
    }
    Some(FrontmatterBlock { to, entries })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableCell {
    pub text: String,
    pub pos: usize,
}

/// Splits a Markdown table row into cells with their source byte offsets (respects `\|`).
pub fn split_row(text: &str, base: usize) -> Vec<TableCell> {
    let bytes = text.as_bytes();
    let mut s0 = 0usize;
    let mut e0 = bytes.len();
    while s0 < e0 && text[s0..].chars().next().is_some_and(|c| c.is_whitespace()) {
        s0 += text[s0..].chars().next().unwrap().len_utf8();
    }
    while e0 > s0 && text[..e0].chars().next_back().is_some_and(|c| c.is_whitespace()) {
        e0 -= text[..e0].chars().next_back().unwrap().len_utf8();
    }
    if s0 < e0 && bytes[s0] == b'|' {
        s0 += 1;
    }
    if e0 > s0 && bytes[e0 - 1] == b'|' && (e0 < 2 || bytes[e0 - 2] != b'\\') {
        e0 -= 1;
    }

    let mut cells = Vec::new();
    let mut start = s0;
    let mut i = s0;
    while i <= e0 {
        let is_sep = i == e0 || (bytes[i] == b'|' && (i == 0 || bytes[i - 1] != b'\\'));
        if is_sep {
            let raw = &text[start..i];
            let trimmed_start = raw.trim_start();
            let lead = raw.len() - trimmed_start.len();
            cells.push(TableCell {
                text: raw.trim().replace("\\|", "|"),
                pos: base + start + lead,
            });
            start = i + 1;
        }
        i += 1;
    }
    cells
}

pub fn parse_image_alt(raw_alt: &str) -> (String, u32) {
    if let Some(caps) = IMG_ALT_WIDTH_RE.captures(raw_alt) {
        let width = caps[2].parse::<u32>().unwrap_or(0);
        (caps[1].to_string(), width)
    } else {
        (raw_alt.to_string(), 0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlashTrigger {
    /// Byte offset right after `/`.
    pub from: usize,
    /// Query typed after `/` up to cursor.
    pub query: String,
}

/// Checks whether a `/` slash-command menu should open at byte offset `pos`.
pub fn slash_trigger(doc: &str, pos: usize, code_spans: &[(usize, usize)]) -> Option<SlashTrigger> {
    let pos = pos.min(doc.len());
    if !doc.is_char_boundary(pos) {
        return None;
    }
    let before = &doc[..pos];
    let slash_idx = before.rfind('/')?;
    let query = &before[slash_idx + 1..];
    if query.contains('\n') || query.chars().count() > 40 {
        return None;
    }
    // Must be at start of doc/line or preceded by whitespace.
    if slash_idx > 0 {
        let prev = before[..slash_idx].chars().next_back()?;
        if !prev.is_whitespace() {
            return None;
        }
    }
    // Not inside inline or fenced code.
    if code_spans.iter().any(|&(a, b)| slash_idx >= a && slash_idx < b) {
        return None;
    }
    Some(SlashTrigger {
        from: slash_idx + 1,
        query: query.to_string(),
    })
}

/// Collects all inline and fenced code byte spans using `pulldown-cmark`.
pub fn collect_code_spans(doc: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    let mut in_code_start: Option<usize> = None;
    for (ev, range) in Parser::new_ext(doc, opts).into_offset_iter() {
        match ev {
            Event::Code(_) => spans.push((range.start, range.end)),
            Event::Start(Tag::CodeBlock(_)) => in_code_start = Some(range.start),
            Event::End(TagEnd::CodeBlock) => {
                if let Some(s) = in_code_start.take() {
                    spans.push((s, range.end));
                }
            }
            _ => {}
        }
    }
    spans
}

/// Line table mapping 0-based line indices to `(start_byte, end_byte_no_nl)`.
struct LineIndex<'a> {
    doc: &'a str,
    starts: Vec<usize>,
}

impl<'a> LineIndex<'a> {
    fn new(doc: &'a str) -> Self {
        let mut starts = vec![0usize];
        for (i, b) in doc.bytes().enumerate() {
            if b == b'\n' {
                starts.push(i + 1);
            }
        }
        Self { doc, starts }
    }

    fn count(&self) -> usize {
        self.starts.len()
    }

    fn line_at(&self, byte_pos: usize) -> usize {
        let p = byte_pos.min(self.doc.len());
        match self.starts.binary_search(&p) {
            Ok(idx) => idx,
            Err(idx) => idx.saturating_sub(1),
        }
    }

    fn bounds(&self, line_idx: usize) -> (usize, usize) {
        let from = self.starts[line_idx];
        let to = if line_idx + 1 < self.starts.len() {
            self.starts[line_idx + 1] - 1
        } else {
            self.doc.len()
        };
        (from, to)
    }

    fn text(&self, line_idx: usize) -> &'a str {
        let (f, t) = self.bounds(line_idx);
        &self.doc[f..t]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LiveDeco {
    Hide {
        from: usize,
        to: usize,
    },
    Mark {
        from: usize,
        to: usize,
        class: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
    Line {
        from: usize,
        class: String,
    },
    Props {
        from: usize,
        to: usize,
        entries: Vec<(String, String)>,
    },
    LinkWidget {
        from: usize,
        to: usize,
        label: String,
        target: String,
    },
    Bullet {
        from: usize,
        to: usize,
    },
    Checkbox {
        from: usize,
        to: usize,
        checked: bool,
    },
    Hr {
        from: usize,
        to: usize,
    },
    ImageWidget {
        from: usize,
        to: usize,
        url: String,
        alt: String,
        width: u32,
        is_embed: bool,
        replace: bool,
    },
    EmbedWidget {
        from: usize,
        to: usize,
        target: String,
        section: String,
        block: bool,
        replace: bool,
    },
    TableWidget {
        from: usize,
        to: usize,
        rows: Vec<Vec<TableCell>>,
        aligns: Vec<String>,
    },
    CalloutWidget {
        from: usize,
        to: usize,
        callout_type: String,
        fold: String,
        title: String,
        body: Vec<String>,
    },
    CodeBlockWidget {
        from: usize,
        to: usize,
        lang: String,
        code: String,
    },
}

impl LiveDeco {
    fn span(&self) -> (usize, usize) {
        match self {
            LiveDeco::Hide { from, to }
            | LiveDeco::Mark { from, to, .. }
            | LiveDeco::Props { from, to, .. }
            | LiveDeco::LinkWidget { from, to, .. }
            | LiveDeco::Bullet { from, to }
            | LiveDeco::Checkbox { from, to, .. }
            | LiveDeco::Hr { from, to }
            | LiveDeco::ImageWidget { from, to, .. }
            | LiveDeco::EmbedWidget { from, to, .. }
            | LiveDeco::TableWidget { from, to, .. }
            | LiveDeco::CalloutWidget { from, to, .. }
            | LiveDeco::CodeBlockWidget { from, to, .. } => (*from, *to),
            LiveDeco::Line { from, .. } => (*from, *from),
        }
    }

    fn is_replacement(&self) -> bool {
        match self {
            LiveDeco::Hide { .. }
            | LiveDeco::Props { .. }
            | LiveDeco::LinkWidget { .. }
            | LiveDeco::Bullet { .. }
            | LiveDeco::Checkbox { .. }
            | LiveDeco::Hr { .. }
            | LiveDeco::TableWidget { .. }
            | LiveDeco::CalloutWidget { .. }
            | LiveDeco::CodeBlockWidget { .. } => true,
            LiveDeco::ImageWidget { replace, .. } | LiveDeco::EmbedWidget { replace, .. } => {
                *replace
            }
            LiveDeco::Mark { .. } | LiveDeco::Line { .. } => false,
        }
    }
}

fn alignment_name(a: Alignment) -> &'static str {
    match a {
        Alignment::Left => "left",
        Alignment::Right => "right",
        Alignment::Center => "center",
        Alignment::None => "",
    }
}

fn heading_num(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Builds the complete Live Preview decoration plan for `doc` given active selection ranges.
/// Byte offsets are returned; `to_utf16_plan` converts them to UTF-16 code units for JS/CodeMirror.
pub fn build_live_plan(
    doc: &str,
    selections: &[(usize, usize)],
    code_block_langs: &[&str],
) -> Vec<LiveDeco> {
    let lines = LineIndex::new(doc);
    let touches = |from: usize, to: usize| selections.iter().any(|&(a, b)| a <= to && b >= from);
    let line_touched = |byte_pos: usize| {
        let (lf, lt) = lines.bounds(lines.line_at(byte_pos));
        touches(lf, lt)
    };

    let mut out: Vec<LiveDeco> = Vec::new();
    let mut reps: Vec<LiveDeco> = Vec::new();
    let mut push = |d: LiveDeco| {
        let (f, t) = d.span();
        if t < f {
            return;
        }
        if d.is_replacement() {
            reps.push(d);
        } else {
            out.push(d);
        }
    };

    // Wikilink spans discovered first so CommonMark link syntax doesn't shadow `[[x]]`.
    let wiki_spans: Vec<(usize, usize)> = WIKILINK_SIMPLE_RE
        .find_iter(doc)
        .map(|m| (m.start(), m.end()))
        .collect();
    let in_wiki = |from: usize, to: usize| wiki_spans.iter().any(|&(a, b)| from < b && to > a);

    let mut block_spans: Vec<(usize, usize)> = Vec::new();
    let mut code_spans: Vec<(usize, usize)> = Vec::new();

    // Front matter
    let mut fm_to: Option<usize> = None;
    if let Some(fm) = parse_frontmatter(doc) {
        fm_to = Some(fm.to);
        if !touches(0, fm.to) {
            push(LiveDeco::Props {
                from: 0,
                to: fm.to,
                entries: fm.entries,
            });
        } else {
            let last_line = lines.line_at(fm.to);
            for li in 0..=last_line {
                let (lf, _) = lines.bounds(li);
                push(LiveDeco::Line {
                    from: lf,
                    class: "cm-rv-fm".to_string(),
                });
            }
        }
    }

    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);

    let body_offset = fm_to.map(|t| (t + 1).min(doc.len())).unwrap_or(0);
    let body_doc = &doc[body_offset..];

    let mut skip_until: usize = 0;
    let mut quote_depth = 0usize;
    let mut link_stack: Vec<(usize, String)> = Vec::new();
    let mut img_stack: Vec<(usize, String, String)> = Vec::new();
    let mut list_stack: Vec<bool> = Vec::new(); // true = ordered
    let mut item_has_task: Vec<bool> = Vec::new();

    for (ev, rel_range) in Parser::new_ext(body_doc, opts).into_offset_iter() {
        let from = body_offset + rel_range.start;
        let to = body_offset + rel_range.end;
        if from < skip_until {
            continue;
        }
        // Maintain stack state properly for skipped nested blocks only outside skip_until.
        match ev {
            Event::Start(Tag::Heading { level, .. }) => {
                let n = heading_num(level);
                let li = lines.line_at(from);
                let (lf, _) = lines.bounds(li);
                push(LiveDeco::Line {
                    from: lf,
                    class: format!("cm-rv-h cm-rv-h{n}"),
                });
                let ltxt = lines.text(li);
                let trimmed = ltxt.trim_start();
                if trimmed.starts_with('#') {
                    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
                    let lead = ltxt.len() - trimmed.len();
                    let m_from = lf + lead;
                    let mut m_to = m_from + hashes;
                    if !line_touched(m_from) {
                        if doc.as_bytes().get(m_to) == Some(&b' ') {
                            m_to += 1;
                        }
                        push(LiveDeco::Hide {
                            from: m_from,
                            to: m_to,
                        });
                    } else {
                        push(LiveDeco::Mark {
                            from: m_from,
                            to: m_to,
                            class: "cm-rv-mark".to_string(),
                            url: None,
                        });
                    }
                }
            }
            Event::Start(Tag::Strong) => {
                push(LiveDeco::Mark {
                    from,
                    to,
                    class: "cm-rv-strong".to_string(),
                    url: None,
                });
                if to - from >= 4 {
                    let touched = touches(from, to);
                    for (mf, mt) in [(from, from + 2), (to - 2, to)] {
                        if touched {
                            push(LiveDeco::Mark {
                                from: mf,
                                to: mt,
                                class: "cm-rv-mark".to_string(),
                                url: None,
                            });
                        } else {
                            push(LiveDeco::Hide { from: mf, to: mt });
                        }
                    }
                }
            }
            Event::Start(Tag::Emphasis) => {
                push(LiveDeco::Mark {
                    from,
                    to,
                    class: "cm-rv-em".to_string(),
                    url: None,
                });
                if to - from >= 2 {
                    let touched = touches(from, to);
                    for (mf, mt) in [(from, from + 1), (to - 1, to)] {
                        if touched {
                            push(LiveDeco::Mark {
                                from: mf,
                                to: mt,
                                class: "cm-rv-mark".to_string(),
                                url: None,
                            });
                        } else {
                            push(LiveDeco::Hide { from: mf, to: mt });
                        }
                    }
                }
            }
            Event::Start(Tag::Strikethrough) => {
                push(LiveDeco::Mark {
                    from,
                    to,
                    class: "cm-rv-strike".to_string(),
                    url: None,
                });
                if to - from >= 4 {
                    let touched = touches(from, to);
                    for (mf, mt) in [(from, from + 2), (to - 2, to)] {
                        if touched {
                            push(LiveDeco::Mark {
                                from: mf,
                                to: mt,
                                class: "cm-rv-mark".to_string(),
                                url: None,
                            });
                        } else {
                            push(LiveDeco::Hide { from: mf, to: mt });
                        }
                    }
                }
            }
            Event::Code(_) => {
                code_spans.push((from, to));
                push(LiveDeco::Mark {
                    from,
                    to,
                    class: "cm-rv-code".to_string(),
                    url: None,
                });
                let ticks = doc[from..to].bytes().take_while(|&b| b == b'`').count();
                if ticks > 0 && to - from >= ticks * 2 {
                    let touched = touches(from, to);
                    for (mf, mt) in [(from, from + ticks), (to - ticks, to)] {
                        if touched {
                            push(LiveDeco::Mark {
                                from: mf,
                                to: mt,
                                class: "cm-rv-mark".to_string(),
                                url: None,
                            });
                        } else {
                            push(LiveDeco::Hide { from: mf, to: mt });
                        }
                    }
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let first_li = lines.line_at(from);
                let eff_to = if to > from && doc.as_bytes().get(to - 1) == Some(&b'\n') {
                    to - 1
                } else {
                    to
                };
                let last_li = lines.line_at(eff_to.max(from));
                let (first_lf, _) = lines.bounds(first_li);
                let (_, last_lt) = lines.bounds(last_li);
                code_spans.push((first_lf, last_lt));

                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase(),
                    CodeBlockKind::Indented => String::new(),
                };
                if !lang.is_empty()
                    && code_block_langs.iter().any(|l| l.eq_ignore_ascii_case(&lang))
                    && !touches(first_lf, last_lt)
                {
                    let body_start = if first_li + 1 <= last_li {
                        lines.bounds(first_li + 1).0
                    } else {
                        last_lt
                    };
                    let body_end = lines.bounds(last_li).0;
                    let code = if body_start <= body_end {
                        doc[body_start..body_end].to_string()
                    } else {
                        String::new()
                    };
                    push(LiveDeco::CodeBlockWidget {
                        from: first_lf,
                        to: last_lt,
                        lang,
                        code,
                    });
                    block_spans.push((first_lf, last_lt));
                    skip_until = to;
                    continue;
                }
                for li in first_li..=last_li {
                    let (lf, _) = lines.bounds(li);
                    let mut cls = String::from("cm-rv-codeblock");
                    if li == first_li {
                        cls.push_str(" cm-rv-codeblock-begin");
                    }
                    if li == last_li {
                        cls.push_str(" cm-rv-codeblock-end");
                    }
                    push(LiveDeco::Line { from: lf, class: cls });
                }
                skip_until = to;
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                if !in_wiki(from, to) {
                    link_stack.push((from, dest_url.to_string()));
                }
            }
            Event::End(TagEnd::Link) => {
                if let Some((start, url)) = link_stack.pop() {
                    let slice = &doc[start..to];
                    if let Some(mid) = slice.find("](") {
                        let text_from = start + 1;
                        let text_to = start + mid;
                        if !touches(start, to) {
                            push(LiveDeco::Hide {
                                from: start,
                                to: text_from,
                            });
                            push(LiveDeco::Hide {
                                from: text_to,
                                to,
                            });
                            if text_to > text_from {
                                push(LiveDeco::Mark {
                                    from: text_from,
                                    to: text_to,
                                    class: "cm-rv-link".to_string(),
                                    url: Some(url),
                                });
                            }
                        } else {
                            push(LiveDeco::Mark {
                                from: text_from,
                                to: text_to,
                                class: "cm-rv-link-src".to_string(),
                                url: None,
                            });
                            let url_from = text_to + 2;
                            let url_to = to.saturating_sub(1);
                            if url_to > url_from {
                                push(LiveDeco::Mark {
                                    from: url_from,
                                    to: url_to,
                                    class: "cm-rv-url".to_string(),
                                    url: None,
                                });
                            }
                        }
                    }
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                img_stack.push((from, dest_url.to_string(), String::new()));
            }
            Event::Text(t) => {
                if let Some((_, _, alt)) = img_stack.last_mut() {
                    alt.push_str(&t);
                }
            }
            Event::End(TagEnd::Image) => {
                if let Some((start, url, raw_alt)) = img_stack.pop() {
                    let (alt, width) = parse_image_alt(&raw_alt);
                    if !touches(start, to) {
                        push(LiveDeco::ImageWidget {
                            from: start,
                            to,
                            url,
                            alt,
                            width,
                            is_embed: false,
                            replace: true,
                        });
                    } else {
                        if let Some(mid) = doc[start..to].find("](") {
                            let url_from = start + mid + 2;
                            let url_to = to.saturating_sub(1);
                            if url_to > url_from {
                                push(LiveDeco::Mark {
                                    from: url_from,
                                    to: url_to,
                                    class: "cm-rv-url".to_string(),
                                    url: None,
                                });
                            }
                        }
                        push(LiveDeco::ImageWidget {
                            from: to,
                            to,
                            url,
                            alt,
                            width,
                            is_embed: false,
                            replace: false,
                        });
                    }
                }
            }
            Event::Start(Tag::Table(aligns)) => {
                let table_aligns = aligns;
                let first_li = lines.line_at(from);
                let eff_to = if to > from && doc.as_bytes().get(to - 1) == Some(&b'\n') {
                    to - 1
                } else {
                    to
                };
                let last_li = lines.line_at(eff_to.max(from));
                let (first_lf, _) = lines.bounds(first_li);
                let (_, last_lt) = lines.bounds(last_li);
                if touches(first_lf, last_lt) {
                    for li in first_li..=last_li {
                        let (lf, _) = lines.bounds(li);
                        push(LiveDeco::Line {
                            from: lf,
                            class: "cm-rv-table-src".to_string(),
                        });
                    }
                } else {
                    let mut rows = Vec::new();
                    let mut parsed_aligns = Vec::new();
                    for li in first_li..=last_li {
                        let (lf, _) = lines.bounds(li);
                        let cells = split_row(lines.text(li), lf);
                        if li == first_li + 1
                            && !cells.is_empty()
                            && cells.iter().all(|c| SEP_CELL_RE.is_match(&c.text))
                        {
                            for c in &cells {
                                let a = if c.text.starts_with(':') && c.text.ends_with(':') {
                                    "center"
                                } else if c.text.ends_with(':') {
                                    "right"
                                } else if c.text.starts_with(':') {
                                    "left"
                                } else {
                                    ""
                                };
                                parsed_aligns.push(a.to_string());
                            }
                            continue;
                        }
                        rows.push(cells);
                    }
                    if parsed_aligns.is_empty() && !table_aligns.is_empty() {
                        parsed_aligns = table_aligns
                            .iter()
                            .map(|a| alignment_name(*a).to_string())
                            .collect();
                    }
                    push(LiveDeco::TableWidget {
                        from: first_lf,
                        to: last_lt,
                        rows,
                        aligns: parsed_aligns,
                    });
                }
                block_spans.push((first_lf, last_lt));
                skip_until = to;
            }
            Event::Start(Tag::BlockQuote(_)) => {
                quote_depth += 1;
                if quote_depth == 1 {
                    let first_li = lines.line_at(from);
                    let eff_to = if to > from && doc.as_bytes().get(to - 1) == Some(&b'\n') {
                        to - 1
                    } else {
                        to
                    };
                    let last_li = lines.line_at(eff_to.max(from));
                    let (first_lf, _) = lines.bounds(first_li);
                    let (_, last_lt) = lines.bounds(last_li);
                    if let Some(ch) = parse_callout_header(lines.text(first_li)) {
                        if !touches(first_lf, last_lt) {
                            let body: Vec<String> = (first_li + 1..=last_li)
                                .map(|li| QUOTE_PREFIX_RE.replace(lines.text(li), "").into_owned())
                                .collect();
                            push(LiveDeco::CalloutWidget {
                                from: first_lf,
                                to: last_lt,
                                callout_type: ch.kind,
                                fold: ch.fold,
                                title: ch.title,
                                body,
                            });
                            block_spans.push((first_lf, last_lt));
                            skip_until = to;
                            quote_depth = 0;
                            continue;
                        } else {
                            let cls = format!("cm-rv-quote cm-rv-callout-src cm-rv-callout-{}", ch.color);
                            for li in first_li..=last_li {
                                let (lf, _) = lines.bounds(li);
                                push(LiveDeco::Line {
                                    from: lf,
                                    class: cls.clone(),
                                });
                            }
                            skip_until = to;
                            quote_depth = 0;
                            continue;
                        }
                    }
                    for li in first_li..=last_li {
                        let (lf, lt) = lines.bounds(li);
                        push(LiveDeco::Line {
                            from: lf,
                            class: "cm-rv-quote".to_string(),
                        });
                        let ltxt = lines.text(li);
                        let trimmed = ltxt.trim_start();
                        if trimmed.starts_with('>') {
                            let lead = ltxt.len() - trimmed.len();
                            let qf = lf + lead;
                            let mut qt = qf + 1;
                            if qt < lt && doc.as_bytes().get(qt) == Some(&b' ') {
                                qt += 1;
                            }
                            if !line_touched(qf) {
                                push(LiveDeco::Hide { from: qf, to: qt });
                            } else {
                                push(LiveDeco::Mark {
                                    from: qf,
                                    to: qf + 1,
                                    class: "cm-rv-mark".to_string(),
                                    url: None,
                                });
                            }
                        }
                    }
                }
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                quote_depth = quote_depth.saturating_sub(1);
            }
            Event::Rule => {
                let li = lines.line_at(from);
                let (lf, lt) = lines.bounds(li);
                if !line_touched(from) {
                    push(LiveDeco::Hr { from: lf, to: lt });
                }
            }
            Event::Start(Tag::List(start)) => {
                list_stack.push(start.is_some());
            }
            Event::End(TagEnd::List(_)) => {
                list_stack.pop();
            }
            Event::Start(Tag::Item) => {
                let li = lines.line_at(from);
                let ltxt = lines.text(li);
                let is_task = TASK_LINE_RE.is_match(ltxt);
                item_has_task.push(is_task);
                let ordered = list_stack.last().copied().unwrap_or(false);
                let (lf, _) = lines.bounds(li);
                let trimmed = ltxt.trim_start();
                let lead = ltxt.len() - trimmed.len();
                let mf = lf + lead;
                if is_task {
                    let marker_len = if ordered {
                        trimmed.find(' ').unwrap_or(1)
                    } else {
                        1
                    };
                    let mut mt = mf + marker_len;
                    if !line_touched(mf) {
                        if doc.as_bytes().get(mt) == Some(&b' ') {
                            mt += 1;
                        }
                        push(LiveDeco::Hide { from: mf, to: mt });
                    }
                } else if !ordered && !line_touched(mf) {
                    push(LiveDeco::Bullet {
                        from: mf,
                        to: mf + 1,
                    });
                } else {
                    let marker_len = if ordered {
                        trimmed.find(' ').unwrap_or(1)
                    } else {
                        1
                    };
                    push(LiveDeco::Mark {
                        from: mf,
                        to: mf + marker_len,
                        class: "cm-rv-listmark".to_string(),
                        url: None,
                    });
                }
            }
            Event::End(TagEnd::Item) => {
                item_has_task.pop();
            }
            Event::TaskListMarker(checked) => {
                let li = lines.line_at(from);
                let (_, lt) = lines.bounds(li);
                let marker_end = (from + 3).min(lt);
                if !touches(from, marker_end) {
                    push(LiveDeco::Checkbox {
                        from,
                        to: marker_end,
                        checked,
                    });
                }
                if checked && marker_end < lt {
                    push(LiveDeco::Mark {
                        from: marker_end,
                        to: lt,
                        class: "cm-rv-done".to_string(),
                        url: None,
                    });
                }
            }
            _ => {}
        }
    }

    let in_code = |from: usize, to: usize| code_spans.iter().any(|&(a, b)| from < b && to > a);
    let in_block = |lf: usize, lt: usize| block_spans.iter().any(|&(a, b)| lf >= a && lt <= b);

    // Line-level Obsidian extensions: wikilinks, embeds, tags, ==highlights==.
    for li in 0..lines.count() {
        let (lf, lt) = lines.bounds(li);
        if fm_to.is_some_and(|ft| lf < ft) || in_block(lf, lt) {
            continue;
        }
        let s = lines.text(li);
        for caps in WIKILINK_RE.captures_iter(s) {
            let full = caps.get(0).unwrap();
            let from = lf + full.start();
            let to = lf + full.end();
            if in_code(from, to) {
                continue;
            }
            let is_embed = !caps[1].is_empty();
            let target = caps[2].trim();
            let raw_sub = caps.get(3).map_or("", |m| m.as_str());
            let section = raw_sub.strip_prefix('#').unwrap_or("");
            let alias = caps.get(4).map_or("", |m| m.as_str().trim());

            if is_embed {
                if media_kind(target) == MediaKind::Image {
                    let (alt, width) = if let Some(wc) = ALIAS_WIDTH_RE.captures(alias) {
                        (target.to_string(), wc[1].parse::<u32>().unwrap_or(0))
                    } else {
                        let a = if alias.is_empty() { target } else { alias };
                        (a.to_string(), 0)
                    };
                    if !touches(from, to) {
                        push(LiveDeco::ImageWidget {
                            from,
                            to,
                            url: target.to_string(),
                            alt,
                            width,
                            is_embed: true,
                            replace: true,
                        });
                    } else {
                        push(LiveDeco::Mark {
                            from,
                            to,
                            class: "cm-rv-embed".to_string(),
                            url: None,
                        });
                        push(LiveDeco::ImageWidget {
                            from: to,
                            to,
                            url: target.to_string(),
                            alt,
                            width,
                            is_embed: true,
                            replace: false,
                        });
                    }
                } else {
                    let whole = s.trim() == full.as_str();
                    if !whole {
                        push(LiveDeco::Mark {
                            from,
                            to,
                            class: "cm-rv-embed".to_string(),
                            url: None,
                        });
                        push(LiveDeco::EmbedWidget {
                            from: lt,
                            to: lt,
                            target: target.to_string(),
                            section: section.to_string(),
                            block: true,
                            replace: false,
                        });
                    } else if !touches(lf, lt) {
                        push(LiveDeco::EmbedWidget {
                            from: lf,
                            to: lt,
                            target: target.to_string(),
                            section: section.to_string(),
                            block: true,
                            replace: true,
                        });
                    } else {
                        push(LiveDeco::Mark {
                            from,
                            to,
                            class: "cm-rv-embed".to_string(),
                            url: None,
                        });
                        push(LiveDeco::EmbedWidget {
                            from: lt,
                            to: lt,
                            target: target.to_string(),
                            section: section.to_string(),
                            block: true,
                            replace: false,
                        });
                    }
                }
                continue;
            }

            if !touches(from, to) {
                let label = if alias.is_empty() {
                    format!("{target}{raw_sub}")
                } else {
                    alias.to_string()
                };
                push(LiveDeco::LinkWidget {
                    from,
                    to,
                    label,
                    target: format!("{target}{raw_sub}"),
                });
            } else {
                push(LiveDeco::Mark {
                    from,
                    to: from + 2,
                    class: "cm-rv-mark".to_string(),
                    url: None,
                });
                push(LiveDeco::Mark {
                    from: to - 2,
                    to,
                    class: "cm-rv-mark".to_string(),
                    url: None,
                });
                push(LiveDeco::Mark {
                    from: from + 2,
                    to: to - 2,
                    class: "cm-rv-link-src".to_string(),
                    url: None,
                });
            }
        }

        for caps in TAG_RE.captures_iter(s) {
            let tag_match = caps.get(2).unwrap();
            let from = lf + tag_match.start();
            let to = lf + tag_match.end();
            if !in_code(from, to) {
                push(LiveDeco::Mark {
                    from,
                    to,
                    class: "cm-rv-tag".to_string(),
                    url: None,
                });
            }
        }

        for m in HIGHLIGHT_RE.find_iter(s) {
            let from = lf + m.start();
            let to = lf + m.end();
            if in_code(from, to) {
                continue;
            }
            push(LiveDeco::Mark {
                from: from + 2,
                to: to - 2,
                class: "cm-rv-hl".to_string(),
                url: None,
            });
            if !touches(from, to) {
                push(LiveDeco::Hide {
                    from,
                    to: from + 2,
                });
                push(LiveDeco::Hide {
                    from: to - 2,
                    to,
                });
            } else {
                push(LiveDeco::Mark {
                    from,
                    to: from + 2,
                    class: "cm-rv-mark".to_string(),
                    url: None,
                });
                push(LiveDeco::Mark {
                    from: to - 2,
                    to,
                    class: "cm-rv-mark".to_string(),
                    url: None,
                });
            }
        }
    }

    // Drop overlapping replacement ranges: keep earliest, then widest.
    reps.sort_by(|a, b| {
        let (af, at) = a.span();
        let (bf, bt) = b.span();
        af.cmp(&bf).then_with(|| (bt - bf).cmp(&(at - af)))
    });
    let mut repl_end: Option<usize> = None;
    for r in reps {
        let (rf, rt) = r.span();
        if let Some(end) = repl_end {
            if rf < end || (rf == end && rf == rt) {
                continue;
            }
        }
        repl_end = Some(repl_end.map_or(rt, |e| e.max(rt)));
        out.push(r);
    }

    out.sort_by_key(|d| {
        let (f, t) = d.span();
        (f, t)
    });
    out
}

/// Converts UTF-8 byte offsets in a `Vec<LiveDeco>` into UTF-16 code-unit offsets for JS/CodeMirror.
pub fn to_utf16_decos(doc: &str, mut decos: Vec<LiveDeco>) -> Vec<LiveDeco> {
    if doc.is_ascii() {
        return decos;
    }
    let map = |b: usize| doc[..b.min(doc.len())].encode_utf16().count();
    for d in &mut decos {
        match d {
            LiveDeco::Hide { from, to }
            | LiveDeco::Mark { from, to, .. }
            | LiveDeco::Props { from, to, .. }
            | LiveDeco::LinkWidget { from, to, .. }
            | LiveDeco::Bullet { from, to }
            | LiveDeco::Checkbox { from, to, .. }
            | LiveDeco::Hr { from, to }
            | LiveDeco::ImageWidget { from, to, .. }
            | LiveDeco::EmbedWidget { from, to, .. }
            | LiveDeco::CalloutWidget { from, to, .. }
            | LiveDeco::CodeBlockWidget { from, to, .. } => {
                *from = map(*from);
                *to = map(*to);
            }
            LiveDeco::Line { from, .. } => {
                *from = map(*from);
            }
            LiveDeco::TableWidget { from, to, rows, .. } => {
                *from = map(*from);
                *to = map(*to);
                for row in rows {
                    for cell in row {
                        cell.pos = map(cell.pos);
                    }
                }
            }
        }
    }
    decos
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden_texts<'a>(doc: &'a str, decos: &[LiveDeco]) -> Vec<&'a str> {
        decos
            .iter()
            .filter_map(|d| match d {
                LiveDeco::Hide { from, to } => Some(&doc[*from..*to]),
                _ => None,
            })
            .collect()
    }

    fn non_overlapping_reps(decos: &[LiveDeco]) -> bool {
        let mut reps: Vec<(usize, usize)> = decos
            .iter()
            .filter(|d| d.is_replacement())
            .map(|d| d.span())
            .filter(|(f, t)| f != t)
            .collect();
        reps.sort_by_key(|&(f, _)| f);
        reps.windows(2).all(|w| w[1].0 >= w[0].1)
    }

    // Ported from editor/test/decos.test.mjs
    #[test]
    fn decos_suite() {
        let doc = "---\ntags: [rust, notes]\nstatus: draft\n---\n# Welcome\nSome **bold** and *em* and ~~gone~~ and `code` and ==hi== here.\nSee [[Ideas|my ideas]] and [[Missing]] and [site](https://example.com).\n- item one\n- [ ] task open\n- [x] task done\n> quote line\n---\n```rust\nlet a = \"[[not a link]]\";\n```\n#tag in text";
        let end = doc.len();
        let l = build_live_plan(doc, &[(end, end)], &[]);
        let h = hidden_texts(doc, &l);

        assert!(l.iter().any(|d| matches!(d, LiveDeco::Props { from: 0, .. })));
        assert!(h.contains(&"# "));
        assert!(l.iter().any(|d| matches!(d, LiveDeco::Line { class, .. } if class.contains("cm-rv-h1"))));
        assert_eq!(h.iter().filter(|&&x| x == "**").count(), 2);
        assert_eq!(h.iter().filter(|&&x| x == "*").count(), 2);
        assert_eq!(h.iter().filter(|&&x| x == "~~").count(), 2);
        assert_eq!(h.iter().filter(|&&x| x == "`").count(), 2);
        assert_eq!(h.iter().filter(|&&x| x == "==").count(), 2);
        assert!(l.iter().any(|d| matches!(d, LiveDeco::LinkWidget { label, target, .. } if label == "my ideas" && target == "Ideas")));
        assert!(l.iter().any(|d| matches!(d, LiveDeco::LinkWidget { label, target, .. } if label == "Missing" && target == "Missing")));
        assert!(h.contains(&"[") && h.contains(&"](https://example.com)"));
        assert!(l.iter().any(|d| matches!(d, LiveDeco::Mark { url: Some(u), .. } if u == "https://example.com")));
        assert!(l.iter().any(|d| matches!(d, LiveDeco::Bullet { .. })));
        let checks: Vec<bool> = l
            .iter()
            .filter_map(|d| match d {
                LiveDeco::Checkbox { checked, .. } => Some(*checked),
                _ => None,
            })
            .collect();
        assert_eq!(checks, vec![false, true]);
        assert!(h.contains(&"> "));
        assert!(l.iter().any(|d| matches!(d, LiveDeco::Hr { .. })));
        assert!(!l.iter().any(|d| matches!(d, LiveDeco::LinkWidget { label, .. } if label == "not a link")));
        assert_eq!(
            l.iter()
                .filter(|d| matches!(d, LiveDeco::Line { class, .. } if class.contains("cm-rv-codeblock")))
                .count(),
            3
        );
        assert!(l.iter().any(|d| matches!(d, LiveDeco::Mark { from, to, class, .. } if class == "cm-rv-tag" && &doc[*from..*to] == "#tag")));
        assert!(non_overlapping_reps(&l));

        // Cursor reveals syntax
        let l = build_live_plan(doc, &[(doc.find("# Welcome").unwrap() + 4, doc.find("# Welcome").unwrap() + 4)], &[]);
        assert!(!hidden_texts(doc, &l).contains(&"# "));

        let b = doc.find("**bold**").unwrap() + 3;
        let l = build_live_plan(doc, &[(b, b)], &[]);
        let h = hidden_texts(doc, &l);
        assert_eq!(h.iter().filter(|&&x| x == "**").count(), 0);
        assert_eq!(h.iter().filter(|&&x| x == "*").count(), 2);

        let w = doc.find("[[Ideas").unwrap() + 3;
        let l = build_live_plan(doc, &[(w, w)], &[]);
        assert!(!l.iter().any(|d| matches!(d, LiveDeco::LinkWidget { label, .. } if label == "my ideas")));

        let s = doc.find("status").unwrap();
        let l = build_live_plan(doc, &[(s, s)], &[]);
        assert!(!l.iter().any(|d| matches!(d, LiveDeco::Props { .. })));
        assert_eq!(
            l.iter()
                .filter(|d| matches!(d, LiveDeco::Line { class, .. } if class == "cm-rv-fm"))
                .count(),
            4
        );
    }

    // Ported from editor/test/blocks.test.mjs
    #[test]
    fn blocks_suite() {
        let doc = "Top\n> [!warning]- Watch **out**\n> First line with [[Ideas]] and #tag\n> - item\n> - [x] done\n\n> plain quote\n\n![[Ideas]]\n![[Ideas#Plans]]\nInline ![[Ideas]] here\n![[doc.pdf]]\nend";
        let l = build_live_plan(doc, &[(0, 0)], &[]);

        let co = l.iter().find_map(|d| match d {
            LiveDeco::CalloutWidget { from, to, callout_type, fold, title, body } => {
                Some((*from, *to, callout_type, fold, title, body))
            }
            _ => None,
        }).expect("callout widget");
        assert!(doc[co.0..co.1].starts_with("> [!warning]") && doc[co.0..co.1].ends_with("[x] done"));
        assert_eq!(co.2, "warning");
        assert_eq!(co.3, "-");
        assert_eq!(co.4, "Watch **out**");
        assert_eq!(co.5.len(), 3);
        assert_eq!(co.5[1], "- item");
        assert!(!l.iter().any(|d| {
            let (f, _) = d.span();
            f > co.0 && f < co.1
        }));
        assert!(l.iter().any(|d| matches!(d, LiveDeco::Line { from, class } if class == "cm-rv-quote" && *from == doc.find("> plain").unwrap())));

        assert!(l.iter().any(|d| matches!(d, LiveDeco::EmbedWidget { from, to, target, section, block: true, replace: true } if target == "Ideas" && section.is_empty() && &doc[*from..*to] == "![[Ideas]]")));
        assert!(l.iter().any(|d| matches!(d, LiveDeco::EmbedWidget { section, .. } if section == "Plans")));
        let inline_pos = doc.find("Inline").unwrap();
        let here_pos = doc.find(" here").unwrap();
        let inline_nl = doc[inline_pos..].find('\n').unwrap() + inline_pos;
        assert!(l.iter().any(|d| matches!(d, LiveDeco::Mark { from, class, .. } if class == "cm-rv-embed" && *from > inline_pos && *from < here_pos)));
        assert!(l.iter().any(|d| matches!(d, LiveDeco::EmbedWidget { from, to, block: true, replace: false, .. } if from == to && *from == inline_nl)));
        assert!(l.iter().any(|d| matches!(d, LiveDeco::EmbedWidget { target, .. } if target == "doc.pdf")));
        assert!(non_overlapping_reps(&l));

        let fl = doc.find("First line").unwrap() + 3;
        let l = build_live_plan(doc, &[(fl, fl)], &[]);
        assert!(!l.iter().any(|d| matches!(d, LiveDeco::CalloutWidget { .. })));
        assert_eq!(
            l.iter()
                .filter(|d| matches!(d, LiveDeco::Line { class, .. } if class.contains("cm-rv-callout-orange")))
                .count(),
            4
        );

        let em = doc.find("![[Ideas]]").unwrap() + 4;
        let l = build_live_plan(doc, &[(em, em)], &[]);
        assert!(l.iter().any(|d| matches!(d, LiveDeco::EmbedWidget { from, to, target, block: true, replace: false, .. } if target == "Ideas" && from == to)));
    }

    // Ported from editor/test/media.test.mjs
    #[test]
    fn media_and_tables_suite() {
        let doc = "Intro\n![cat pic|200](img/cat.png)\n![[photo one.jpg|300]]\n![[Other note]]\n| Name | **Score** | Note |\n|:-----|------:|:----:|\n| Ann | 9 | [[Ideas]] |\n| Bob \\| Jr | 7 | `x|y` |\n\nafter";
        let l = build_live_plan(doc, &[(0, 0)], &[]);
        assert!(l.iter().any(|d| matches!(d, LiveDeco::ImageWidget { from, to, url, alt, width: 200, is_embed: false, replace: true } if url == "img/cat.png" && alt == "cat pic" && &doc[*from..*to] == "![cat pic|200](img/cat.png)")));
        assert!(l.iter().any(|d| matches!(d, LiveDeco::ImageWidget { url, width: 300, is_embed: true, .. } if url == "photo one.jpg")));
        assert!(!l.iter().any(|d| matches!(d, LiveDeco::ImageWidget { alt, .. } if alt == "Other note")));

        let tbl = l.iter().find_map(|d| match d {
            LiveDeco::TableWidget { from, to, rows, aligns } => Some((*from, *to, rows, aligns)),
            _ => None,
        }).expect("table widget");
        assert!(doc[tbl.0..tbl.1].starts_with("| Name") && doc[tbl.0..tbl.1].ends_with("`x|y` |"));
        assert_eq!(tbl.2.len(), 3);
        assert_eq!(tbl.3.join(","), "left,right,center");
        assert_eq!(tbl.2[2][0].text, "Bob | Jr");
        for row in tbl.2 {
            for c in row {
                let prefix_len = c.text.len().min(3);
                let expected = if c.text.starts_with("Bob | Jr") { "Bob" } else { &c.text[..prefix_len] };
                assert_eq!(&doc[c.pos..c.pos + expected.len()], expected);
            }
        }
        assert!(non_overlapping_reps(&l));

        let img_pos = doc.find("cat.png").unwrap();
        let l = build_live_plan(doc, &[(img_pos, img_pos)], &[]);
        assert!(l.iter().any(|d| matches!(d, LiveDeco::ImageWidget { url, from, to, replace: false, .. } if url == "img/cat.png" && from == to)));

        let tbl_pos = doc.find("| Ann").unwrap() + 2;
        let l = build_live_plan(doc, &[(tbl_pos, tbl_pos)], &[]);
        assert!(!l.iter().any(|d| matches!(d, LiveDeco::TableWidget { .. })));
        assert_eq!(
            l.iter()
                .filter(|d| matches!(d, LiveDeco::Line { class, .. } if class == "cm-rv-table-src"))
                .count(),
            4
        );
    }

    // Ported from editor/test/slash.test.mjs
    #[test]
    fn slash_trigger_suite() {
        let check = |doc: &str, pos: usize| slash_trigger(doc, pos, &collect_code_spans(doc));
        assert_eq!(check("/", 1), Some(SlashTrigger { from: 1, query: String::new() }));
        assert_eq!(check("text /tog", 9), Some(SlashTrigger { from: 6, query: "tog".to_string() }));
        assert_eq!(check("and/or", 6), None);
        assert_eq!(check("see https://x.com/a", 19), None);
        assert_eq!(check("`a /b`", 5), None);
        assert_eq!(check("```\n/x\n```", 6), None);
    }

    // Ported from editor/test/codeblock.test.mjs
    #[test]
    fn codeblock_widget_suite() {
        let doc = "Intro\n\n```base\nviews:\n  - type: table\n    name: T\n```\n\nAfter\n\n```js\nx()\n```\n";
        let l = build_live_plan(doc, &[(0, 0)], &["base"]);
        let widgets: Vec<(&str, &str)> = l
            .iter()
            .filter_map(|d| match d {
                LiveDeco::CodeBlockWidget { lang, code, .. } => Some((lang.as_str(), code.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(widgets, vec![("base", "views:\n  - type: table\n    name: T\n")]);

        let inside = doc.find("views").unwrap();
        let l = build_live_plan(doc, &[(inside, inside)], &["base"]);
        assert!(!l.iter().any(|d| matches!(d, LiveDeco::CodeBlockWidget { .. })));

        let l = build_live_plan(doc, &[(0, 0)], &[]);
        assert!(!l.iter().any(|d| matches!(d, LiveDeco::CodeBlockWidget { .. })));
    }

    #[test]
    fn inline_and_block_html_escape_and_render() {
        assert_eq!(
            inline_html("<script> **b** [[Note|Alias]] ==hi== ~~x~~ `c`"),
            "&lt;script&gt; <strong>b</strong> <span class=\"cm-rv-wikilink\" data-target=\"Note\">Alias</span> <mark>hi</mark> <del>x</del> <code>c</code>"
        );
        assert_eq!(
            block_html(&["# Title", "- [x] Done", "- Item", "1. One", "Line A", "Line B"]),
            "<h1>Title</h1><ul class=\"cm-rv-tasks\"><li><input type=\"checkbox\" disabled checked> Done</li><li>Item</li></ul><ol><li>One</li></ol><p>Line A<br>Line B</p>"
        );
    }

    #[test]
    fn utf16_offsets_handle_multibyte_chars() {
        let doc = "😀 **hi**";
        let l = build_live_plan(doc, &[(doc.len(), doc.len())], &[]);
        let u16 = to_utf16_decos(doc, l);
        let strong = u16.iter().find_map(|d| match d {
            LiveDeco::Mark { from, to, class, .. } if class == "cm-rv-strong" => Some((*from, *to)),
            _ => None,
        }).unwrap();
        // "😀 " is 2 + 1 = 3 UTF-16 code units; "**hi**" is 6 units.
        assert_eq!(strong, (3, 9));
    }
}
