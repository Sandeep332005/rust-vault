//! Footnotes of one note, for the Footnotes view in the right sidebar.
//!
//! Finds `[^label]` references, `[^label]: text` definitions (with indented continuation
//! lines) and inline `^[text]` footnotes. Fenced code blocks and inline code are skipped.
//! Line numbers count from 0 over the whole file, front matter included, so the page can
//! jump straight to them in the editor.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Footnote {
    /// The label between `[^` and `]`; empty for an inline footnote.
    pub id: String,
    /// The definition text, or the inline footnote's text. Empty when it has no definition.
    pub text: String,
    /// Line of the definition (or of the inline footnote).
    pub def_line: Option<usize>,
    /// Lines that reference it, in order (a line appears once per reference).
    pub refs: Vec<usize>,
    pub inline: bool,
}

/// Every footnote in `content`, in the order the reader meets them: by the first reference,
/// or by the definition when nothing references it.
pub fn list(content: &str) -> Vec<Footnote> {
    let lines: Vec<&str> = content.split('\n').collect();
    let mut notes: Vec<Footnote> = Vec::new();
    // (line, column) where each note first appears, for ordering.
    let mut first_seen: Vec<(usize, usize)> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut in_def: Option<usize> = None; // index into notes of the definition being continued

    let find = |notes: &Vec<Footnote>, id: &str| notes.iter().position(|n| !n.inline && n.id.eq_ignore_ascii_case(id));

    for (ln, raw) in lines.iter().enumerate() {
        let line = raw.trim_end_matches('\r');
        // Fenced code: ``` or ~~~ of three or more, closed by the same character, at least as long.
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if indent < 4 {
            if let Some(c) = trimmed.chars().next().filter(|c| *c == '`' || *c == '~') {
                let run = trimmed.chars().take_while(|x| *x == c).count();
                if run >= 3 {
                    match fence {
                        None => { fence = Some((c, run)); in_def = None; continue; }
                        Some((fc, flen)) if fc == c && run >= flen && trimmed[run..].trim().is_empty() => { fence = None; continue; }
                        _ => {}
                    }
                }
            }
        }
        if fence.is_some() { continue; }

        // A definition's continuation: indented lines after it (blank lines between are allowed).
        if let Some(i) = in_def {
            if line.trim().is_empty() { continue; }
            if line.starts_with("    ") || line.starts_with('\t') {
                let more = line.trim();
                if !notes[i].text.is_empty() { notes[i].text.push(' '); }
                notes[i].text.push_str(more);
                scan_refs(more, ln, &mut notes, &mut first_seen, 0, &find);
                continue;
            }
            in_def = None;
        }

        // A definition: up to three spaces, then [^label]: text
        if indent < 4 {
            if let Some((label, rest_at)) = definition_label(trimmed) {
                let text = trimmed[rest_at..].trim().to_string();
                let idx = match find(&notes, &label) {
                    Some(i) => i,
                    None => {
                        notes.push(Footnote { id: label.clone(), text: String::new(), def_line: None, refs: Vec::new(), inline: false });
                        first_seen.push((usize::MAX, usize::MAX));
                        notes.len() - 1
                    }
                };
                if notes[idx].def_line.is_none() {
                    notes[idx].def_line = Some(ln);
                    notes[idx].text = text.clone();
                    // Unreferenced so far: it is placed by its definition unless a reference comes earlier.
                    if first_seen[idx].0 == usize::MAX { first_seen[idx] = (ln, indent); }
                    in_def = Some(idx);
                }
                scan_refs(&text, ln, &mut notes, &mut first_seen, indent + rest_at, &find);
                continue;
            }
        }

        scan_line(line, ln, &mut notes, &mut first_seen, &find);
    }

    // Definitions placed by their own line keep that place; references override when earlier.
    let mut order: Vec<usize> = (0..notes.len()).collect();
    order.sort_by_key(|&i| first_seen[i]);
    order.into_iter().map(|i| notes[i].clone()).collect()
}

/// `[^label]:` at the start of `s`: the label and the byte offset just after the colon.
fn definition_label(s: &str) -> Option<(String, usize)> {
    let rest = s.strip_prefix("[^")?;
    let end = rest.find(']')?;
    let label = &rest[..end];
    if label.is_empty() || label.chars().any(char::is_whitespace) { return None; }
    let after = &rest[end + 1..];
    if !after.starts_with(':') { return None; }
    Some((label.to_string(), 2 + end + 2))
}

/// References and inline footnotes on an ordinary line, outside inline code.
fn scan_line(line: &str, ln: usize, notes: &mut Vec<Footnote>, first: &mut Vec<(usize, usize)>, find: &dyn Fn(&Vec<Footnote>, &str) -> Option<usize>) {
    for (start, seg) in outside_code(line) {
        scan_refs(seg, ln, notes, first, start, find);
        // Inline footnotes ^[text], brackets may nest.
        let b = seg.as_bytes();
        let mut i = 0;
        while i + 1 < b.len() {
            if b[i] == b'^' && b[i + 1] == b'[' {
                let mut depth = 0usize;
                let mut j = i + 1;
                let mut close = None;
                while j < b.len() {
                    match b[j] {
                        b'[' => depth += 1,
                        b']' => { depth -= 1; if depth == 0 { close = Some(j); break; } }
                        _ => {}
                    }
                    j += 1;
                }
                if let Some(c) = close {
                    let text = seg[i + 2..c].trim().to_string();
                    if !text.is_empty() {
                        notes.push(Footnote { id: String::new(), text, def_line: Some(ln), refs: vec![ln], inline: true });
                        first.push((ln, start + i));
                    }
                    i = c + 1;
                    continue;
                }
            }
            i += 1;
        }
    }
}

/// `[^label]` references in `seg` (not followed by a colon-definition, which callers handle).
fn scan_refs(seg: &str, ln: usize, notes: &mut Vec<Footnote>, first: &mut Vec<(usize, usize)>, col0: usize, find: &dyn Fn(&Vec<Footnote>, &str) -> Option<usize>) {
    let mut from = 0;
    while let Some(off) = seg[from..].find("[^") {
        let at = from + off;
        let rest = &seg[at + 2..];
        let Some(end) = rest.find(']') else { break };
        let label = &rest[..end];
        if !label.is_empty() && !label.chars().any(|c| c.is_whitespace() || c == '[' || c == '^') {
            let idx = match find(notes, label) {
                Some(i) => i,
                None => {
                    notes.push(Footnote { id: label.to_string(), text: String::new(), def_line: None, refs: Vec::new(), inline: false });
                    first.push((usize::MAX, usize::MAX));
                    notes.len() - 1
                }
            };
            notes[idx].refs.push(ln);
            let pos = (ln, col0 + at);
            if pos < first[idx] { first[idx] = pos; }
            from = at + 2 + end + 1;
        } else {
            from = at + 2;
        }
    }
}

/// The parts of a line that are not inline code, each with its byte offset.
pub(crate) fn outside_code(line: &str) -> Vec<(usize, &str)> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let (mut seg_start, mut i) = (0, 0);
    while i < b.len() {
        if b[i] == b'`' {
            let run = b[i..].iter().take_while(|c| **c == b'`').count();
            // Find the closing run of exactly the same length.
            let mut j = i + run;
            let mut close = None;
            while j < b.len() {
                if b[j] == b'`' {
                    let r = b[j..].iter().take_while(|c| **c == b'`').count();
                    if r == run { close = Some(j + r); break; }
                    j += r;
                } else { j += 1; }
            }
            if let Some(c) = close {
                if i > seg_start { out.push((seg_start, &line[seg_start..i])); }
                seg_start = c;
                i = c;
                continue;
            }
            i += run;
            continue;
        }
        i += 1;
    }
    if seg_start < line.len() { out.push((seg_start, &line[seg_start..])); }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_definitions_and_order() {
        let doc = "# Title\nFirst[^b] then[^a] and again[^b].\n\n[^a]: Alpha note\n[^b]: Beta note\n";
        let f = list(doc);
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].id.as_str(), f[0].text.as_str(), f[0].def_line, f[0].refs.clone()), ("b", "Beta note", Some(4), vec![1, 1]));
        assert_eq!((f[1].id.as_str(), f[1].text.as_str(), f[1].def_line, f[1].refs.clone()), ("a", "Alpha note", Some(3), vec![1]));
    }

    #[test]
    fn missing_definitions_unused_definitions_and_inline() {
        let doc = "Uses[^gone] and ^[an [inline] note].\n\n[^spare]: Nobody cites me\n";
        let f = list(doc);
        assert_eq!(f.len(), 3);
        assert_eq!(f[0].id, "gone");
        assert_eq!(f[0].def_line, None);
        assert!(f[1].inline);
        assert_eq!(f[1].text, "an [inline] note");
        assert_eq!(f[2].id, "spare");
        assert!(f[2].refs.is_empty());
    }

    #[test]
    fn code_is_skipped_and_continuations_join() {
        let doc = "Real[^1]\n```\nNot[^2]\n```\nAlso `not[^3]` here\n\n[^1]: Line one\n    line two\n";
        let f = list(doc);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].text, "Line one line two");
    }

    #[test]
    fn labels_match_regardless_of_case_and_crlf() {
        let f = list("A[^Note]\r\n\r\n[^note]: Mixed case\r\n");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].text, "Mixed case");
        assert_eq!(f[0].refs, vec![0]);
    }
}
