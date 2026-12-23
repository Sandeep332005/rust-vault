<div align="center">

<img src="docs/banner.jpg" alt="Rust Vault: local-first knowledge base and spatial workspace">

# Rust Vault

### **[Download](https://github.com/Sandeep332005/rust-vault/releases/latest) · [Benchmark](#benchmark) · [Coverage](#coverage) · [Community](#community) · [Build](#install-in-a-minute)**

**Your notes are plain Markdown files in a folder you own.**<br>
Rust Vault gives that folder a fast, beautiful workspace: links, graph, bases, canvas, sketches and maps, in one Rust binary.<br>
On macOS, Windows, Linux and Android.

[![tests](https://img.shields.io/github/actions/workflow/status/Sandeep332005/rust-vault/ci.yml?branch=main&style=flat-square&label=tests&logo=githubactions&logoColor=white)](https://github.com/Sandeep332005/rust-vault/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024_edition-7B0015?style=flat-square&logo=rust&logoColor=white)](https://doc.rust-lang.org/edition-guide/rust-2024/)
[![50x smaller than Obsidian](https://img.shields.io/badge/50%C3%97_smaller-10.5_MB_vs_526_MB-7B0015?style=flat-square&logo=apple&logoColor=white)](#benchmark)
[![Obsidian core plugins covered](https://img.shields.io/badge/core_plugins-30_%2F_30-7B0015?style=flat-square&logo=markdown&logoColor=white)](#coverage)
[![no account](https://img.shields.io/badge/account-not_needed-2F6B3B?style=flat-square&logo=shield&logoColor=white)](#why-rust-vault)
[![checks](https://img.shields.io/badge/checks-82_Rust_%C2%B7_317_in_Chrome-555?style=flat-square&logo=checkmarx&logoColor=white)](tests/README.md)
[![MIT license](https://img.shields.io/github/license/Sandeep332005/rust-vault?style=flat-square&color=7B0015)](LICENSE)
[![stars](https://img.shields.io/github/stars/Sandeep332005/rust-vault?style=flat-square&logo=github&color=7B0015)](https://github.com/Sandeep332005/rust-vault/stargazers)

[Website](https://sandeep332005.github.io/rust-vault/) · [Your first five minutes](#your-first-five-minutes) · [Features](#everything-in-the-box) · [CLI](#a-cli-for-your-notes) · [How it's built](#how-its-built)

</div>

## Benchmark

<img src="docs/readme-app.png" alt="Rust Vault on a Mac: a note with its properties, its links highlighted in the graph pane, and backlinks in the right sidebar" width="100%">

**50× smaller on disk than Obsidian.**

<table>
<tr><th align="left">Installed on a Mac (Apple silicon)</th><th align="right">Size</th><th align="left"></th></tr>
<tr><td><b>Rust Vault 0.1</b></td><td align="right"><b>10.5 MB</b></td><td><code>▍</code></td></tr>
<tr><td>Obsidian 1.15.1</td><td align="right">526 MB</td><td><code>████████████████████████████████████████████████</code></td></tr>
</table>

Most note apps ship a whole browser (Electron: Chromium plus Node.js) inside every install. Rust Vault's
engine is a single native binary, and the Mac app shows it in the WebKit that macOS already has.
**The download is 5.9 MB.**

<sub>Measured with <code>du</code> on the same Mac, December 2026. Obsidian is a trademark of its owners;
Rust Vault is an independent project, not affiliated with it.</sub>

## Coverage

<a href="docs/coverage.md"><img src="docs/coverage.svg" alt="Obsidian core plugins covered: 30 of 30. Writing 9 of 9, Finding notes 8 of 8, Links and structure 6 of 6, Boards and views 4 of 4, Keeping and sharing 3 of 3" width="100%"></a>

The [ledger](docs/coverage.md) goes through Obsidian's 30 core plugins one by one. A plugin counts only when
Rust Vault has a working equivalent you can use today. Two work differently on purpose: **Sync** is git to
your own GitHub repository rather than a hosted service, and **Publish** builds a static site you can host
anywhere. One has a limit the browser sets: the **Web viewer** shows a page inside a tab, so sites that refuse
to be embedded open in your browser instead.

## Community

<a href="https://discord.gg/bFVsPfkTH9"><img src="https://img.shields.io/badge/Discord-join_the_Rust_Vault_server-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Join the Rust Vault Discord server"></a>

Chat on **[Discord](https://discord.gg/bFVsPfkTH9)**: channels for help, show-and-tell, and each platform (macOS, Windows,
Linux, Android). Longer ideas fit [GitHub Discussions](https://github.com/Sandeep332005/rust-vault/discussions),
and bugs go in [issues](https://github.com/Sandeep332005/rust-vault/issues).

---

## Why Rust Vault

You've probably lost notes before: to an app that shut down, a format you couldn't export, a sync
service that wanted a subscription. Rust Vault is built so that can't happen to you.

- **Your files stay yours.** Every note is a `.md` file in a normal folder. Close Rust Vault forever and
  nothing is lost: any editor can open them.
- **Nothing to sign up for.** No account and no cloud service: your notes are never uploaded anywhere
  unless you set up git sync to a remote of your own.
- **Tiny.** The Mac app is 10.5 MB, 50× smaller than an Electron note app. No bundled browser, no runtime.
- **Bring the vault you already have.** Point it at an existing Markdown vault; its settings folder is
  imported on first open and the original is left untouched.
- **Try it with zero risk.** The built-in **sandbox vault** is a throwaway set of example notes, created
  fresh and deleted when you leave. Break anything you like.

## Install in a minute

**Mac:** download the `.dmg` from [Releases](https://github.com/Sandeep332005/rust-vault/releases/latest), drag
Rust Vault to Applications, and right-click → **Open** the first time (the app is signed ad hoc, not notarized).
It asks for a folder to use as your vault.

**Android** (8.0 or later, 64-bit): download the `.apk` from [Releases](https://github.com/Sandeep332005/rust-vault/releases/latest)
and open it on your phone, allowing installs from that app when asked. Notes live in
`Android/data/io.github.sandeep332005.rustvault/files/Vault`, which you can reach over USB.

**Windows** (10 or later, 64-bit): download the `windows-x86_64.zip` from [Releases](https://github.com/Sandeep332005/rust-vault/releases/latest),
unzip it anywhere and double-click **Rust Vault.cmd**. It opens in your browser; your notes live in
`Documents\Rust Vault`. Windows may warn that the app is unrecognised (it is not code-signed): choose
**More info → Run anyway**.

**Linux** (x86_64 or arm64): download the matching `.tar.gz` from [Releases](https://github.com/Sandeep332005/rust-vault/releases/latest), then

```sh
tar xzf Rust-Vault-*-linux-*.tar.gz && cd Rust-Vault-*/ && ./rust-vault-app.sh
```

Your notes live in `~/Documents/Rust Vault`. Set `RUST_VAULT_DIR` to use another folder.

**From source** (macOS, Linux, Windows):

```sh
git clone https://github.com/Sandeep332005/rust-vault
cd rust-vault
cargo build --release            # the editor bundle is prebuilt in assets/
./target/release/rust-vault --vault ~/Notes web
```

Open **http://localhost:3000**. That's it.

> **No vault yet?** `mkdir ~/Notes && rust-vault --vault ~/Notes init` creates one, or open the vault menu and pick
> **Rust Vault Sandbox** to explore with example notes.

## Your first five minutes

1. **Open the sandbox.** Click the vault name at the bottom of the left sidebar → **Rust Vault Sandbox**.
   You get a few starter notes; nothing touches your real files.

   <img src="docs/screenshots/vault-menu.png" width="260" alt="The vault menu with your vault, the sandbox, Rename vault and Manage vaults">
   <img src="docs/screenshots/sandbox.jpg" width="100%" alt="The sandbox vault: starter notes, a graph of them, and a banner saying changes will be lost">
2. **Write.** Open *Start here*. Type `**bold**`, `- [ ] a task` or `> [!tip] Callout`: Live Preview
   formats it as you type and shows the Markdown only around your cursor.

   <img src="docs/screenshots/live-preview.png" width="520" alt="Live Preview: a callout with bold, highlighted and linked text rendered in place, above a checklist">
3. **Link.** Type `[[` and pick a note. Click a link to a note that doesn't exist yet and it's created.
   The right sidebar now shows that note's **backlinks**.
4. **See the shape of your thinking.** Press <kbd>⌘G</kbd> for the **graph**: every note, every link.
   Click a node to inspect it, then **Open** to jump there.

   <img src="docs/screenshots/graph.jpg" width="100%" alt="The graph view with vault stats, notes sized by length and a local graph in the side pane">
5. **Turn notes into a database.** **New base** shows notes as a table, cards, list or map, filtered by
   their properties. Edit a cell and the note's front matter changes.

   <img src="docs/screenshots/bases.jpg" width="100%" alt="A base showing every note as a table with tags and status columns">
6. **Leave.** Exit the sandbox from the banner. It's deleted, and you're back in your own vault exactly
   where you left it.

Press <kbd>⌘P</kbd> at any time for every command, <kbd>⌘O</kbd> to jump to any note, tag or command,
or open `/help` for the built-in guide (works offline).

<p align="center">
  <img src="docs/screenshots/go-to-file.jpg" width="49%" alt="Go to file: matching notes, tags and commands as you type">
  <img src="docs/screenshots/help.png" width="30%" alt="The Help dialog with links to the repository, docs, community and the sandbox">
</p>

## Everything in the box

| | |
| --- | --- |
| ✍️ **Live Preview editor** | CodeMirror 6, formatting as you type, tables, images, callouts, code blocks, embeds, slash commands |
| 🔗 **Links & backlinks** | `[[wikilinks]]` with aliases, headings and blocks; renames rewrite every link in the vault |
| 🕸️ **Graph view** | force-directed graph of the whole vault, filters, clusters, an inspector, a graph tab in the side pane |
| 🗃️ **Bases** | table, cards, list and **map** views over note properties, with filters, sorting, grouping, formulas and summaries |
| 🧩 **Canvas** | an infinite board of text, note, file and link cards joined by arrows |
| ✏️ **Sketchpad** | hand-drawn diagrams: boxes, diamonds, ellipses, arrows, pen and text, saved as `.sketch` files, exported to SVG for embedding |
| 🗂️ **Tabs & panes** | drag tabs between panes, split right or down, stacked tabs, a permanent right pane |
| 🔍 **Search & navigation** | full-text search (tantivy), Go to file <kbd>⌘O</kbd>, command palette <kbd>⌘P</kbd>, bookmarks |
| 🏷️ **Properties & tags** | YAML front matter edited in place, only the changed key is rewritten |
| 🗓️ **Daily notes & templates** | one click for today's note, templates with `{{title}}` and `{{date}}` |
| 🔄 **GitHub sync** | a five-step guide links the vault to your own GitHub repository, then commit, pull and push on a schedule or with one button |
| 🎞️ **Slides & page preview** | present a note split by `---`; hover a link with <kbd>⌘</kbd> to read that note in a popover |
| 🧭 **Workspaces & web viewer** | save and load named layouts of tabs and panes; open web pages in a tab |
| 🎙️ **Audio & footnotes** | record from the microphone straight into an embedded attachment; a side panel of every footnote |
| 🔁 **Format converter** | bring notes over from Roam, Bear or HTML exports: highlights, tasks, tags and links rewritten, after a check that shows each change |
| 🎨 **Two looks** | *Crimson* (the default) and *Classic*, light and dark, bundled fonts, accent colour |
| 🧪 **Sandbox vault** | throwaway example notes for trying anything safely |

## A CLI for your notes

The same engine works from the terminal, so you can script it:

```sh
rust-vault --vault ~/Notes stats              # notes, words, links, tags, orphans
rust-vault --vault ~/Notes backlinks Ideas.md # who links here?
rust-vault --vault ~/Notes orphans            # notes nothing links to
rust-vault --vault ~/Notes rename Old.md New.md   # rename and rewrite every link
rust-vault --vault ~/Notes publish            # a static site with sitemap, 404 and robots.txt
rust-vault --vault ~/Notes sync full          # git snapshot + pull + push
rust-vault --vault ~/Notes convert            # what Roam/Bear/HTML syntax would change (--apply writes it)
```

`rust-vault --help` lists all 35 commands.

## How it's built

```
src/
  vault.rs      files, indexing, rename/move with link rewriting
  links.rs      wikilink and Markdown link resolution
  metadata.rs   front matter, headings, tags, blocks
  graph.rs      the link graph (petgraph)
  search.rs     full-text index (tantivy)
  canvas.rs     .canvas files
  sync.rs       git sync
  web.rs        the web UI: a small HTTP server and the whole page
apps/macos/     the native Mac app (Swift + WebKit) and its build script
apps/android/   the Android app (Java + WebView, engine built with the NDK)
apps/desktop/   Windows and Linux launchers; .github/workflows/release.yml builds those downloads
site/          the website (GitHub Pages)
editor/         the Live Preview editor and map view (CodeMirror 6, Leaflet), bundled by esbuild
crates/rv-live/ the Live Preview parser compiled to WebAssembly
tests/          test runner, demo vault fixtures, browser suites (Rust, headless Chrome)
```

- **Rust** for the engine: parsing, indexing, graph, search, file operations, and the Live Preview
  parser, which runs in the editor as WebAssembly (`src/live_parse.rs`, built by `crates/rv-live`).
- **No framework** in the page: plain JavaScript, so it's fast to load and easy to read.
- **Tested like a user would use it, in Rust:** 317 checks in 17 suites drive the real page in headless
  Chrome against a real server (tabs, drag and drop, menus, bases, maps, graph, sketches, GitHub sync,
  vaults, sandbox, Live Preview, slides, workspaces, audio recording) on a fresh copy of a demo vault, plus
  82 Rust unit tests.

```sh
tests/run.sh          # Rust unit tests + browser suites in headless Chrome
```

Details in [tests/README.md](tests/README.md).

## Design

The interface was designed in [Stitch](https://stitch.withgoogle.com) first and then built by hand: the
crimson palette, the Space Grotesk / Newsreader / Space Mono type and the hexagon-and-cube logo all
come from that design. All fonts and icons are bundled, so the look doesn't depend on a font CDN.

<img src="docs/design/stitch-full-workspace.png" width="100%" alt="The Stitch design of the Rust Vault workspace">

## Contributing

Issues and pull requests are welcome. Run `tests/run.sh` before opening a PR; CI runs the same script.

## License

[MIT](LICENSE): use it, change it, ship it; keep the copyright notice.

<div align="center"><sub>Built in Rust · your notes, your folder, your rules</sub></div>
