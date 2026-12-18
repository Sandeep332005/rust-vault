#!/usr/bin/env python3
"""Writes docs/coverage.svg and docs/coverage.md from the ledger below.

The ledger lists Obsidian's core plugins (Settings > Core plugins) and what Rust Vault has for
each. A plugin counts as covered only when Rust Vault has a working equivalent you can use today.
Edit the ledger, then run:  python3 docs/make-coverage.py
"""
from pathlib import Path
from html import escape

# (area, Obsidian core plugin, covered, what Rust Vault has, or what is missing)
LEDGER = [
    ("Writing", "Slash commands", True, "type / in the editor"),
    ("Writing", "Templates", True, "insert from the templates folder; `rust-vault new`"),
    ("Writing", "Daily notes", True, "one click or `rust-vault daily`"),
    ("Writing", "Note composer", True, "merge notes, extract a heading; `merge`, `split`"),
    ("Writing", "Word count", True, "words and characters in the status bar"),
    ("Writing", "Unique note creator", False, "not built yet"),
    ("Writing", "Footnotes view", False, "inserting footnotes works; the side view is not built"),
    ("Writing", "Audio recorder", False, "not built yet"),
    ("Writing", "Format converter", False, "not built yet"),
    ("Finding", "Files", True, "explorer with folders, sorting, drag and drop"),
    ("Finding", "Search", True, "full-text search (tantivy)"),
    ("Finding", "Quick switcher", True, "Go to file, ⌘O"),
    ("Finding", "Command palette", True, "⌘P"),
    ("Finding", "Bookmarks", True, "notes, searches and headings"),
    ("Finding", "Random note", True, "toolbar button and `rust-vault random`"),
    ("Finding", "Page preview", False, "hover previews are not built yet"),
    ("Finding", "Web viewer", False, "external links open in the browser"),
    ("Links", "Backlinks", True, "side panel and `rust-vault backlinks`"),
    ("Links", "Outgoing links", True, "side panel and `rust-vault links`"),
    ("Links", "Outline", True, "side panel"),
    ("Links", "Tags view", True, "side panel and `rust-vault tags`"),
    ("Links", "Properties view", True, "side panel"),
    ("Links", "Graph view", True, "whole vault and a graph tab in the side pane"),
    ("Views", "Canvas", True, "infinite board of cards and arrows"),
    ("Views", "Bases", True, "table, cards, list and map views"),
    ("Views", "Slides", False, "not built yet"),
    ("Views", "Workspaces", False, "layouts persist, but named workspaces are not built"),
    ("Keeping", "File recovery", True, "snapshots in .vault-history"),
    ("Keeping", "Sync", True, "git to your own GitHub repository, not a hosted service"),
    ("Keeping", "Publish", True, "`rust-vault publish` builds a static site; no hosting service"),
]
AREA_NAMES = {"Writing": "Writing", "Finding": "Finding notes", "Links": "Links and structure",
              "Views": "Boards and views", "Keeping": "Keeping and sharing"}

ROOT = Path(__file__).resolve().parent
areas = list(dict.fromkeys(a for a, *_ in LEDGER))
stats = {a: (sum(1 for x in LEDGER if x[0] == a and x[2]), sum(1 for x in LEDGER if x[0] == a)) for a in areas}
done, total = sum(1 for x in LEDGER if x[2]), len(LEDGER)

# ---------- SVG card ----------
W, PAD = 960, 32
BG, LINE, TEXT, MUTED, TRACK, FILL = "#151416", "#2a2729", "#f2eeee", "#a39b9d", "#2e2a2c", "#c23446"
FONT = "-apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif"
rows = (len(areas) + 1) // 2
H = 172 + rows * 44 + 28
o = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}" font-family="{FONT}">',
     f'<rect width="{W}" height="{H}" rx="16" fill="{BG}"/>',
     f'<rect x="0.5" y="0.5" width="{W-1}" height="{H-1}" rx="15.5" fill="none" stroke="{LINE}"/>',
     f'<text x="{PAD}" y="56" fill="{TEXT}" font-size="26" font-weight="700">Obsidian core plugins covered</text>',
     f'<text x="{W-PAD}" y="56" fill="{TEXT}" font-size="26" font-weight="700" text-anchor="end">{done} / {total}</text>',
     f'<rect x="{PAD}" y="76" width="{W-2*PAD}" height="14" rx="7" fill="{TRACK}"/>',
     f'<rect x="{PAD}" y="76" width="{(W-2*PAD)*done/total:.1f}" height="14" rx="7" fill="{FILL}"/>',
     f'<text x="{PAD}" y="132" fill="{MUTED}" font-size="16">By area · a plugin counts once Rust Vault has a working equivalent</text>']
colw = (W - 2 * PAD - 48) / 2
for i, a in enumerate(areas):
    c, r = i % 2, i // 2
    x, y = PAD + c * (colw + 48), 176 + r * 44
    d, t = stats[a]
    bx, bw = x + 190, colw - 190 - 64
    o += [f'<text x="{x}" y="{y}" fill="{TEXT}" font-size="17">{escape(AREA_NAMES[a])}</text>',
          f'<rect x="{bx:.1f}" y="{y-12}" width="{bw:.1f}" height="12" rx="6" fill="{TRACK}"/>',
          f'<rect x="{bx:.1f}" y="{y-12}" width="{bw*d/t:.1f}" height="12" rx="6" fill="{FILL}"/>',
          f'<text x="{x+colw:.1f}" y="{y}" fill="{MUTED}" font-size="17" text-anchor="end">{d} / {t}</text>']
o.append('</svg>')
(ROOT / "coverage.svg").write_text("\n".join(o) + "\n")

# ---------- Markdown ledger ----------
md = ["# Coverage", "",
      f"Rust Vault has a working equivalent for **{done} of Obsidian's {total} core plugins**.",
      "A plugin counts only when you can use its feature today. Generated by `docs/make-coverage.py`;",
      "edit the ledger there and run it again.", ""]
for a in areas:
    d, t = stats[a]
    md += [f"## {AREA_NAMES[a]} · {d} / {t}", "", "| Obsidian core plugin | In Rust Vault |", "| --- | --- |"]
    md += [f"| {'✅' if ok else '⬜'} {name} | {note} |" for ar, name, ok, note in LEDGER if ar == a]
    md.append("")
(ROOT / "coverage.md").write_text("\n".join(md))
print(f"{done} / {total}")
