# Getting started {#start}

Rust Vault keeps your notes as plain Markdown files in a folder on your computer, called a vault. Everything you see here is read from and written to those files.

Start the app with `rust-vault --vault <folder> web` and open `http://localhost:3000`. The left sidebar lists your files, the centre shows open notes in tabs, and the right sidebar shows backlinks, outgoing links, tags, properties and the outline of the current note.

## Vaults and the sandbox {#vaults}

Click the vault name at the bottom of the left sidebar, or the badge in the top bar, to switch vaults. **Manage vaults…** can create a new vault in a folder you name, or open an existing folder of Markdown files as a vault. Vaults you open are remembered in this browser.

### Sandbox vault

The sandbox is a throwaway vault of example notes for trying features safely. It is created fresh each time you open it and deleted when you leave it, so don't keep real notes there. Open it from the vault menu, the Help dialog, or the command palette.

## Notes and editing {#notes}

Notes open in Live Preview: Markdown is formatted as you type and shown as source only around the cursor. Switch a note to Reading view, or to Source mode, from the **…** menu in the note's header.

### Formatting

| Write | To get |
| --- | --- |
| `**bold**` `*italic*` `==highlight==` `~~strike~~` | Inline styles |
| `# Heading` to `###### Heading` | Headings |
| `- item`, `1. item`, `- [ ] task` | Lists and checklists |
| `> [!tip] Title` | Callouts (note, tip, warning, …) |
| ```` ```lang ```` … ```` ``` ```` | Code blocks; ```` ```base ```` embeds a base |
| `\| a \| b \|` | Tables |
| `![[image.png]]` | Embedded images, notes, bases and canvases |

### Slash commands

With the Slash commands core plugin on (Settings → Core plugins), type `/` at the start of a line or after a space to run any command from the editor.

## Links, backlinks and graph {#links}

Type `[[` to link to another note; a link to a note that doesn't exist yet creates it when clicked. Renaming or moving a file updates the links that point to it. The right sidebar lists linked and unlinked mentions of the current note. The graph view draws every note and link; the right pane keeps a graph tab of its own.

## Properties and tags {#properties}

Properties are YAML front matter at the top of a note, between `---` lines. Edit them in the Properties panel above the note; only the property you change is rewritten. Tags are written `#tag` in the text or listed in a `tags` property.

## Bases {#bases}

A base (`.base` file) shows notes as a table, cards, a list or a map, built from filters over their properties. Add views, sort, group, filter, choose columns, write formulas and add summaries from the base's toolbar. Editing a cell writes the property back to that note.

## Canvas {#canvas}

A canvas (`.canvas` file) is an infinite board of cards: text, notes, files and links, joined by arrows. Drag to move, scroll to pan, and use the toolbar to add cards and zoom.

## Tabs and panes {#panes}

Every note opens in a tab. Drag tabs to reorder them, or onto the other pane to move them; drop explorer files on a tab bar to open them there. The **…** menu can split the view right or down. **Stack tabs**, in the open-tabs list, turns inactive tabs into spines beside the active note.

## Search and navigation {#search}

`⌘O` opens Go to file; `⌘P` opens the command palette. The Search tab in the left sidebar searches the text of every note, and Saved keeps your bookmarks.

## Sync {#sync}

Sync keeps the vault in a git repository. The icon at the right of the status bar shows whether the vault is set up and whether there are changes not yet snapshotted; the Sync view takes snapshots and pushes or pulls when a remote is configured.

## Writing tools {#writing}

**Unique note creator.** *Create new unique note* in the command palette makes a note named after the current time, such as `202612231507`. Settings → Unique note creator sets the name format (tokens like `YYYYMMDDHHmm`), the folder and a template.

**Footnotes.** Write `[^1]` in the text and `[^1]: the note` below it, or `^[a short note]` inline. The Footnotes tab in the right sidebar lists them in reading order; click one to jump to its text, or a ↩ to jump to where it is cited.

**Audio recorder.** The microphone button in the note's header starts recording; Stop saves the recording as an attachment and embeds it in the note as `![[Recording ….webm]]`. The browser asks before it lets Rust Vault use the microphone.

**Format converter.** *Format converter* in the command palette rewrites Markdown written in other apps: Roam and Bear highlights, Roam tasks and page tags, Bear multi-word tags, HTML `<mark>` highlights and Markdown links to notes. **Check** shows what would change before anything is written, and each changed note is saved to File recovery first. In a terminal, `rust-vault convert` does the same; add `--apply` to write the changes.

## Previews, web pages and slides {#views}

**Page preview.** Hold ⌘ (Ctrl on Windows and Linux) and hover a link to read that note in a popover. It works in the editor, reading view, backlinks, search and tab headers. Settings → Page preview can turn off the need for ⌘.

**Web viewer.** *Open web viewer* opens a web page in a tab with back, forward and reload buttons. Turn on *Open external links in Web viewer* in its settings to open links there. Some sites refuse to be shown inside another page; open those in your browser with the button at the top right.

**Slides.** Separate the parts of a note with lines holding only `---`, then choose *Start presentation* from the note's **…** menu or the command palette. The arrow keys move between slides and Esc ends the presentation.

**Workspaces.** A workspace remembers your open tabs, the split pane and the sidebars. Save and load workspaces with the Workspaces button at the bottom of the left sidebar or from the command palette. They are kept in `.rust-vault/workspaces.json` inside the vault.

## Settings and plugins {#settings}

Open Settings from the gear at the bottom of the left sidebar. Appearance sets the light or dark scheme, the accent colour, the interface style (Crimson or Classic), the fonts and where they come from. Core plugins turns features such as Daily notes, Templates, Slash commands and Sync on or off.

## Keyboard shortcuts {#keys}

| Shortcut | Action |
| --- | --- |
| `⌘O` | Go to file |
| `⌘P` | Command palette |
| `⌘N` | New note |
| `⌘G` | Open graph |
| `⌘B` / `⌘I` | Bold / italic |
| `⌘L` | Toggle checklist |
| `⌘/` | Toggle comment |
| `⌘E` | Switch between editing and reading view |
| `⌘K` | Go to file (also `⌘O`) |

All shortcuts can be changed in Settings → Hotkeys. On Windows and Linux, use Ctrl in place of ⌘.
