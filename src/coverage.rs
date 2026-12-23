use std::path::Path;

#[derive(Clone, Copy)]
pub struct LedgerEntry {
    pub area: &'static str,
    pub plugin: &'static str,
    pub covered: bool,
    pub note: &'static str,
}

pub const AREA_ORDER: &[(&str, &str)] = &[
    ("Writing", "Writing"),
    ("Finding", "Finding notes"),
    ("Links", "Links and structure"),
    ("Views", "Boards and views"),
    ("Keeping", "Keeping and sharing"),
];

pub const LEDGER: &[LedgerEntry] = &[
    LedgerEntry { area: "Writing", plugin: "Slash commands", covered: true, note: "type / in the editor" },
    LedgerEntry { area: "Writing", plugin: "Templates", covered: true, note: "insert from the templates folder; `rust-vault new`" },
    LedgerEntry { area: "Writing", plugin: "Daily notes", covered: true, note: "one click or `rust-vault daily`" },
    LedgerEntry { area: "Writing", plugin: "Note composer", covered: true, note: "merge notes, extract a heading; `merge`, `split`" },
    LedgerEntry { area: "Writing", plugin: "Word count", covered: true, note: "words and characters in the status bar" },
    LedgerEntry { area: "Writing", plugin: "Unique note creator", covered: true, note: "timestamp-named notes, with a folder and template in Settings" },
    LedgerEntry { area: "Writing", plugin: "Footnotes view", covered: true, note: "side panel of every footnote; click one to jump to it" },
    LedgerEntry { area: "Writing", plugin: "Audio recorder", covered: true, note: "records with the microphone through the browser and embeds the file" },
    LedgerEntry { area: "Writing", plugin: "Format converter", covered: true, note: "Roam, Bear and HTML highlights, tasks and tags, and Markdown links; `rust-vault convert`" },
    LedgerEntry { area: "Finding", plugin: "Files", covered: true, note: "explorer with folders, sorting, drag and drop" },
    LedgerEntry { area: "Finding", plugin: "Search", covered: true, note: "full-text search (tantivy)" },
    LedgerEntry { area: "Finding", plugin: "Quick switcher", covered: true, note: "Go to file, ⌘O" },
    LedgerEntry { area: "Finding", plugin: "Command palette", covered: true, note: "⌘P" },
    LedgerEntry { area: "Finding", plugin: "Bookmarks", covered: true, note: "notes, searches and headings" },
    LedgerEntry { area: "Finding", plugin: "Random note", covered: true, note: "toolbar button and `rust-vault random`" },
    LedgerEntry { area: "Finding", plugin: "Page preview", covered: true, note: "hover a link (with ⌘ by default) to read the note" },
    LedgerEntry { area: "Finding", plugin: "Web viewer", covered: true, note: "web pages in a tab; sites that refuse to be embedded open in the browser" },
    LedgerEntry { area: "Links", plugin: "Backlinks", covered: true, note: "side panel and `rust-vault backlinks`" },
    LedgerEntry { area: "Links", plugin: "Outgoing links", covered: true, note: "side panel and `rust-vault links`" },
    LedgerEntry { area: "Links", plugin: "Outline", covered: true, note: "side panel" },
    LedgerEntry { area: "Links", plugin: "Tags view", covered: true, note: "side panel and `rust-vault tags`" },
    LedgerEntry { area: "Links", plugin: "Properties view", covered: true, note: "side panel" },
    LedgerEntry { area: "Links", plugin: "Graph view", covered: true, note: "whole vault and a graph tab in the side pane" },
    LedgerEntry { area: "Views", plugin: "Canvas", covered: true, note: "infinite board of cards and arrows" },
    LedgerEntry { area: "Views", plugin: "Bases", covered: true, note: "table, cards, list and map views" },
    LedgerEntry { area: "Views", plugin: "Slides", covered: true, note: "present a note split by `---`" },
    LedgerEntry { area: "Views", plugin: "Workspaces", covered: true, note: "save and load named layouts of tabs, split pane and sidebars" },
    LedgerEntry { area: "Keeping", plugin: "File recovery", covered: true, note: "snapshots in .vault-history" },
    LedgerEntry { area: "Keeping", plugin: "Sync", covered: true, note: "git to your own GitHub repository, not a hosted service" },
    LedgerEntry { area: "Keeping", plugin: "Publish", covered: true, note: "`rust-vault publish` builds a static site; no hosting service" },
];

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn area_stats(area: &str) -> (usize, usize) {
    let mut done = 0;
    let mut total = 0;
    for entry in LEDGER {
        if entry.area == area {
            total += 1;
            if entry.covered {
                done += 1;
            }
        }
    }
    (done, total)
}

pub fn totals() -> (usize, usize) {
    let done = LEDGER.iter().filter(|e| e.covered).count();
    (done, LEDGER.len())
}

pub fn render_svg() -> String {
    let (done, total) = totals();
    let w = 960.0_f64;
    let pad = 32.0_f64;
    let bg = "#151416";
    let line = "#2a2729";
    let text = "#f2eeee";
    let muted = "#a39b9d";
    let track = "#2e2a2c";
    let fill = "#c23446";
    let font = "-apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif";
    let rows = (AREA_ORDER.len() + 1) / 2;
    let h = 172 + rows * 44 + 28;
    let colw = (w - 2.0 * pad - 48.0) / 2.0;

    let mut out = vec![
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.0}\" height=\"{h}\" viewBox=\"0 0 {w:.0} {h}\" font-family=\"{font}\">"
        ),
        format!("<rect width=\"{w:.0}\" height=\"{h}\" rx=\"16\" fill=\"{bg}\"/>"),
        format!(
            "<rect x=\"0.5\" y=\"0.5\" width=\"{:.0}\" height=\"{}\" rx=\"15.5\" fill=\"none\" stroke=\"{line}\"/>",
            w - 1.0,
            h - 1
        ),
        format!(
            "<text x=\"{pad:.0}\" y=\"56\" fill=\"{text}\" font-size=\"26\" font-weight=\"700\">Obsidian core plugins covered</text>"
        ),
        format!(
            "<text x=\"{:.0}\" y=\"56\" fill=\"{text}\" font-size=\"26\" font-weight=\"700\" text-anchor=\"end\">{done} / {total}</text>",
            w - pad
        ),
        format!(
            "<rect x=\"{pad:.0}\" y=\"76\" width=\"{:.0}\" height=\"14\" rx=\"7\" fill=\"{track}\"/>",
            w - 2.0 * pad
        ),
        format!(
            "<rect x=\"{pad:.0}\" y=\"76\" width=\"{:.1}\" height=\"14\" rx=\"7\" fill=\"{fill}\"/>",
            (w - 2.0 * pad) * done as f64 / total as f64
        ),
        format!(
            "<text x=\"{pad:.0}\" y=\"132\" fill=\"{muted}\" font-size=\"16\">By area · a plugin counts once Rust Vault has a working equivalent</text>"
        ),
    ];

    for (i, (key, label)) in AREA_ORDER.iter().enumerate() {
        let c = (i % 2) as f64;
        let r = (i / 2) as f64;
        let x = pad + c * (colw + 48.0);
        let y = 176.0 + r * 44.0;
        let (d, t) = area_stats(key);
        let bx = x + 190.0;
        let bw = colw - 190.0 - 64.0;
        out.push(format!(
            "<text x=\"{x:.1}\" y=\"{y:.0}\" fill=\"{text}\" font-size=\"17\">{}</text>",
            escape_xml(label)
        ));
        out.push(format!(
            "<rect x=\"{bx:.1}\" y=\"{:.0}\" width=\"{bw:.1}\" height=\"12\" rx=\"6\" fill=\"{track}\"/>",
            y - 12.0
        ));
        out.push(format!(
            "<rect x=\"{bx:.1}\" y=\"{:.0}\" width=\"{:.1}\" height=\"12\" rx=\"6\" fill=\"{fill}\"/>",
            y - 12.0,
            bw * d as f64 / t as f64
        ));
        out.push(format!(
            "<text x=\"{:.1}\" y=\"{y:.0}\" fill=\"{muted}\" font-size=\"17\" text-anchor=\"end\">{d} / {t}</text>",
            x + colw
        ));
    }
    out.push("</svg>".to_string());
    let mut s = out.join("\n");
    s.push('\n');
    s
}

pub fn render_markdown() -> String {
    let (done, total) = totals();
    let mut lines = vec![
        "# Coverage".to_string(),
        String::new(),
        format!("Rust Vault has a working equivalent for **{done} of Obsidian's {total} core plugins**."),
        "A plugin counts only when you can use its feature today. Generated by `rust-vault coverage`;".to_string(),
        "edit the ledger in `src/coverage.rs` and run it again.".to_string(),
        String::new(),
    ];
    for (key, label) in AREA_ORDER {
        let (d, t) = area_stats(key);
        lines.push(format!("## {label} · {d} / {t}"));
        lines.push(String::new());
        lines.push("| Obsidian core plugin | In Rust Vault |".to_string());
        lines.push("| --- | --- |".to_string());
        for entry in LEDGER.iter().filter(|e| e.area == *key) {
            let mark = if entry.covered { "✅" } else { "⬜" };
            lines.push(format!("| {mark} {} | {} |", entry.plugin, entry.note));
        }
        lines.push(String::new());
    }
    lines.join("\n")
}

pub fn write_coverage(docs_dir: &Path) -> crate::error::Result<(usize, usize)> {
    std::fs::create_dir_all(docs_dir)?;
    std::fs::write(docs_dir.join("coverage.svg"), render_svg())?;
    std::fs::write(docs_dir.join("coverage.md"), render_markdown())?;
    Ok(totals())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_totals_and_areas() {
        assert_eq!(totals(), (30, 30));
        assert_eq!(area_stats("Writing"), (9, 9));
        assert_eq!(area_stats("Finding"), (8, 8));
        assert_eq!(area_stats("Links"), (6, 6));
        assert_eq!(area_stats("Views"), (4, 4));
        assert_eq!(area_stats("Keeping"), (3, 3));
    }

    #[test]
    fn svg_matches_checked_in_geometry() {
        let svg = render_svg();
        assert!(svg.contains("width=\"960\" height=\"332\""));
        assert!(svg.contains("30 / 30"));
        // Every bar is full: the overall bar and each area's.
        assert!(svg.contains("width=\"896.0\" height=\"14\""));
        assert_eq!(svg.matches("width=\"170.0\" height=\"12\"").count(), 2 * AREA_ORDER.len());
    }

    #[test]
    fn markdown_lists_all_entries() {
        let md = render_markdown();
        assert!(md.contains("**30 of Obsidian's 30 core plugins**"));
        assert!(!md.contains("⬜"));
        for entry in LEDGER {
            assert!(md.contains(entry.plugin), "missing {}", entry.plugin);
        }
    }
}
