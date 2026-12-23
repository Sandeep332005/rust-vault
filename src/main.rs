use std::path::PathBuf;
use rust_vault::SlashPath;

use anyhow::Context;
use clap::{Parser, Subcommand};

use rust_vault::vault::Vault;

#[derive(Parser)]
#[command(name = "rust-vault", about = "Rust Vault: a local-first Markdown knowledge base")]
struct Cli {
    /// Path to vault directory
    #[arg(short, long, default_value = ".")]
    vault: PathBuf,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Initialize a new vault
    Init,

    /// Show vault stats
    Stats,

    /// List all notes
    List,

    /// Show backlinks for a note
    Backlinks {
        /// Note path (relative to vault root)
        path: String,
    },

    /// Show outgoing links for a note
    Links {
        /// Note path
        path: String,
    },

    /// Show all tags with counts
    Tags,

    /// Find orphan notes (no incoming links)
    Orphans,

    /// Find dead-end notes (no outgoing links)
    DeadEnds,

    /// Search vault content
    Search {
        /// Search query
        query: String,

        /// Max results
        #[arg(short, long, default_value = "20")]
        limit: usize,
    },

    /// Show note info (frontmatter, headings, links)
    Info {
        /// Note path
        path: String,
    },

    /// Inspect a canvas file
    Canvas {
        /// Canvas file path (relative to vault root)
        path: String,
    },

    /// Watch vault for changes and reindex live
    Watch,

    /// Create a note from a template
    New {
        /// Note title
        title: String,

        /// Template name (from templates folder)
        #[arg(short, long)]
        template: Option<String>,
    },

    /// Create or open today's daily note
    Daily,

    /// List available templates
    Templates,

    /// Rename a note (rewrites all links vault-wide)
    Rename {
        /// Current note path
        from: String,
        /// New note path
        to: String,
    },

    /// Delete a note (moves to .trash/)
    Delete {
        /// Note path
        path: String,
        /// Hard delete instead of trash
        #[arg(long)]
        force: bool,
    },

    /// Export vault to static HTML
    Export {
        /// Output directory
        #[arg(short, long, default_value = "_site")]
        output: PathBuf,
    },

    /// Publish vault as deployable static site (with sitemap, 404, robots.txt)
    Publish {
        /// Output directory
        #[arg(short, long, default_value = "_publish")]
        output: PathBuf,
        /// Site title
        #[arg(short, long, default_value = "My Vault")]
        title: String,
    },

    /// Validate vault integrity
    Validate,

    /// Open a random note
    Random,

    /// Merge source note into target
    Merge {
        /// Source note (will be deleted)
        source: String,
        /// Target note (content appended to)
        target: String,
    },

    /// Split a note at a heading into a new note
    Split {
        /// Note to split
        path: String,
        /// Heading text to split at
        heading: String,
    },

    /// List attachment files
    Attachments,

    /// Show bookmarked files
    Bookmarks,

    /// Serve exported site locally
    Serve {
        /// Directory to serve (default: _site)
        #[arg(short, long, default_value = "_site")]
        dir: PathBuf,

        /// Port
        #[arg(short, long, default_value = "8080")]
        port: u16,
    },

    /// Find vaults on this machine
    Vaults,

    /// Export vault link graph
    Graph {
        /// Output format: dot or json
        #[arg(short, long, default_value = "dot")]
        format: String,

        /// Write to file instead of stdout
        #[arg(short, long)]
        output: Option<PathBuf>,
    },

    /// Launch web UI with live editor, preview, and graph
    Web {
        /// Port
        #[arg(short, long, default_value = "3000")]
        port: u16,
        /// Open the page in the default browser once the server is ready
        #[arg(long)]
        open: bool,
    },

    /// Plugin management
    Plugin {
        #[command(subcommand)]
        action: PluginAction,
    },

    /// Git-based vault sync
    Sync {
        #[command(subcommand)]
        action: SyncAction,
    },

    /// Convert Markdown from other apps (Roam, Bear, HTML) into Rust Vault's forms
    Convert {
        /// Rules to use, separated by commas (default: all of them; see --list)
        #[arg(long, default_value = "")]
        rules: String,
        /// Convert only this note
        #[arg(long)]
        note: Option<String>,
        /// Write the changes; without it, only report what would change
        #[arg(long)]
        apply: bool,
        /// List the rules and exit
        #[arg(long)]
        list: bool,
    },

    /// Generate docs/coverage.svg and docs/coverage.md from the Rust ledger
    Coverage {
        /// Docs directory to write into
        #[arg(short, long, default_value = "docs")]
        output: PathBuf,
    },

    /// Build assets/help.html from docs/help.md
    BuildHelp {
        /// Input Markdown file
        #[arg(short, long, default_value = "docs/help.md")]
        input: PathBuf,
        /// Output HTML file
        #[arg(short, long, default_value = "assets/help.html")]
        output: PathBuf,
    },

    /// Build site/index.html from Rust site metadata
    BuildSite {
        /// Output HTML file
        #[arg(short, long, default_value = "site/index.html")]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
enum PluginAction {
    /// List installed plugins and commands
    List,
    /// Create a new plugin scaffold
    Init {
        /// Plugin id (kebab-case)
        id: String,
        /// Plugin display name
        name: String,
    },
    /// Run a plugin command
    Run {
        /// plugin-id:command-name
        command: String,
        /// Arguments to pass
        #[arg(trailing_var_arg = true)]
        args: Vec<String>,
    },
}

#[derive(Subcommand)]
enum SyncAction {
    /// Initialize git repo in vault
    Init,
    /// Show sync status
    Status,
    /// Commit all changes
    Snapshot {
        /// Commit message
        #[arg(short, long, default_value = "vault snapshot")]
        message: String,
    },
    /// Push to remote
    Push,
    /// Pull from remote
    Pull,
    /// Full sync: snapshot + pull + push
    Full,
    /// Show recent commits
    Log {
        #[arg(short, long, default_value = "10")]
        count: usize,
    },
    /// Show uncommitted changes
    Diff,
}

fn serve_static(dir: &std::path::Path, port: u16) -> anyhow::Result<()> {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind(format!("127.0.0.1:{port}"))?;
    for stream in listener.incoming() {
        let mut stream = stream?;
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf)?;
        let request = String::from_utf8_lossy(&buf[..n]);

        let path = request.lines().next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or("/");

        let file_path = if path == "/" {
            dir.join("index.html")
        } else {
            dir.join(path.trim_start_matches('/'))
        };

        let mime = match file_path.extension().and_then(|e| e.to_str()) {
            Some("html") => "text/html; charset=utf-8",
            Some("css") => "text/css",
            Some("js") => "application/javascript",
            Some("json") => "application/json",
            Some("png") => "image/png",
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("svg") => "image/svg+xml",
            Some("gif") => "image/gif",
            Some("pdf") => "application/pdf",
            _ => "application/octet-stream",
        };

        if file_path.exists() && file_path.starts_with(dir) {
            let body = std::fs::read(&file_path)?;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            stream.write_all(header.as_bytes())?;
            stream.write_all(&body)?;
        } else {
            let body = b"404 Not Found";
            let header = format!(
                "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            stream.write_all(header.as_bytes())?;
            stream.write_all(body)?;
        }
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter("rust_vault=info,tantivy=warn")
        .init();

    let cli = Cli::parse();
    let vault_path = cli.vault.canonicalize()
        .unwrap_or(cli.vault.clone());

    match cli.command {
        Commands::Init => {
            Vault::init(vault_path.clone())?;
            println!("Initialized vault at {}", vault_path.display());
        }

        Commands::Stats => {
            let vault = Vault::open(vault_path)?;
            let files = vault.get_markdown_files();
            let tags = vault.metadata.get_all_tags();
            let orphans = vault.metadata.get_orphans();
            let dead_ends = vault.metadata.get_dead_ends();
            let total_links: u32 = vault.metadata.resolved_links.values()
                .flat_map(|m| m.values())
                .sum();
            let unresolved: usize = vault.metadata.unresolved_links.values()
                .map(|m| m.len())
                .sum();

            let words = vault.total_word_count();
            let attachments = vault.get_attachments().len();

            println!("Notes:       {}", files.len());
            println!("Words:       {words}");
            println!("Links:       {total_links}");
            println!("Unresolved:  {unresolved}");
            println!("Tags:        {}", tags.len());
            println!("Orphans:     {}", orphans.len());
            println!("Dead-ends:   {}", dead_ends.len());
            println!("Attachments: {attachments}");
        }

        Commands::List => {
            let vault = Vault::open(vault_path)?;
            let mut files = vault.get_markdown_files();
            files.sort();
            for f in files {
                println!("{}", f.display());
            }
        }

        Commands::Backlinks { path } => {
            let vault = Vault::open(vault_path)?;
            let p = PathBuf::from(&path);
            let backlinks = vault.metadata.get_backlinks(&p);
            if backlinks.is_empty() {
                println!("No backlinks for {path}");
            } else {
                let mut entries: Vec<_> = backlinks.into_iter().collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                for (src, count) in entries {
                    println!("{} ({}x)", src.display(), count);
                }
            }
        }

        Commands::Links { path } => {
            let vault = Vault::open(vault_path)?;
            let p = PathBuf::from(&path);
            if let Some(dests) = vault.metadata.resolved_links.get(&p) {
                let mut entries: Vec<_> = dests.iter().collect();
                entries.sort_by(|a, b| a.0.cmp(b.0));
                for (dest, count) in entries {
                    println!("{} ({}x)", dest.display(), count);
                }
            } else {
                println!("No outgoing links from {path}");
            }
        }

        Commands::Tags => {
            let vault = Vault::open(vault_path)?;
            let tags = vault.metadata.get_all_tags();
            let mut sorted: Vec<_> = tags.into_iter().collect();
            sorted.sort_by(|a, b| b.1.cmp(&a.1));
            for (tag, count) in sorted {
                println!("{tag:30} {count}");
            }
        }

        Commands::Orphans => {
            let vault = Vault::open(vault_path)?;
            let mut orphans = vault.metadata.get_orphans();
            orphans.sort();
            for o in orphans {
                println!("{}", o.display());
            }
        }

        Commands::DeadEnds => {
            let vault = Vault::open(vault_path)?;
            let mut dead = vault.metadata.get_dead_ends();
            dead.sort();
            for d in dead {
                println!("{}", d.display());
            }
        }

        Commands::Search { query, limit } => {
            let vault = Vault::open(vault_path.clone())?;
            let engine = rust_vault::search::SearchEngine::new()?;
            let mut writer = engine.writer()?;

            for (path, cached) in &vault.metadata.file_cache {
                let content = std::fs::read_to_string(vault_path.join(path))
                    .unwrap_or_default();
                let tags: Vec<String> = cached.tags.iter()
                    .map(|t| t.tag.clone())
                    .collect();
                engine.index_file(&writer, path, &content, &tags);
            }
            writer.commit()
                .context("search index commit")?;

            let results = engine.search(&query, limit)?;
            if results.is_empty() {
                println!("No results for \"{query}\"");
            } else {
                for r in results {
                    println!("{:.2}  {}", r.score, r.path.display());
                }
            }
        }

        Commands::Info { path } => {
            let vault = Vault::open(vault_path)?;
            let p = PathBuf::from(&path);
            let Some(cached) = vault.metadata.get_file_cache(&p) else {
                anyhow::bail!("No metadata for {path}");
            };

            if let Some(fm) = &cached.frontmatter {
                println!("=== Frontmatter ===");
                if let Some(title) = &fm.title {
                    println!("  title: {title}");
                }
                if !fm.tags.is_empty() {
                    println!("  tags: {}", fm.tags.join(", "));
                }
                if !fm.aliases.is_empty() {
                    println!("  aliases: {}", fm.aliases.join(", "));
                }
                for (k, v) in &fm.properties {
                    println!("  {k}: {v:?}");
                }
            }

            if !cached.headings.is_empty() {
                println!("\n=== Headings ===");
                for h in &cached.headings {
                    let indent = "  ".repeat(h.level as usize);
                    println!("{indent}{}", h.text);
                }
            }

            if !cached.links.is_empty() {
                println!("\n=== Links ({}) ===", cached.links.len());
                for l in &cached.links {
                    println!("  [[{}]]", l.raw);
                }
            }

            if !cached.embeds.is_empty() {
                println!("\n=== Embeds ({}) ===", cached.embeds.len());
                for e in &cached.embeds {
                    println!("  ![[{}]]", e.raw);
                }
            }

            if !cached.tags.is_empty() {
                println!("\n=== Inline Tags ({}) ===", cached.tags.len());
                for t in &cached.tags {
                    println!("  {}", t.tag);
                }
            }

            println!("\n=== Counts ===");
            println!("  Words: {}", cached.word_count);
            println!("  Chars: {}", cached.char_count);

            if !cached.block_ids.is_empty() {
                println!("\n=== Block IDs ({}) ===", cached.block_ids.len());
                for (id, line) in &cached.block_ids {
                    println!("  ^{id} (line {line})");
                }
            }
        }

        Commands::Canvas { path } => {
            let canvas_path = vault_path.join(&path);
            let canvas = rust_vault::canvas::CanvasData::from_file(&canvas_path)
                .with_context(|| format!("reading canvas {path}"))?;

            println!("Canvas: {path}");
            println!("  Nodes: {}", canvas.nodes.len());
            println!("  Edges: {}", canvas.edges.len());

            let files = canvas.file_references();
            if !files.is_empty() {
                println!("\n=== File Nodes ({}) ===", files.len());
                for f in files {
                    println!("  {f}");
                }
            }

            let urls = canvas.link_urls();
            if !urls.is_empty() {
                println!("\n=== Link Nodes ({}) ===", urls.len());
                for u in urls {
                    println!("  {u}");
                }
            }

            let texts = canvas.text_nodes();
            if !texts.is_empty() {
                println!("\n=== Text Nodes ({}) ===", texts.len());
                for t in texts {
                    let preview: String = t.chars().take(80).collect();
                    println!("  {preview}{}", if t.len() > 80 { "…" } else { "" });
                }
            }

            let groups = canvas.groups();
            if !groups.is_empty() {
                println!("\n=== Groups ({}) ===", groups.len());
                for g in groups {
                    println!("  {}", g.unwrap_or("(unnamed)"));
                }
            }

            if !canvas.edges.is_empty() {
                println!("\n=== Edges ({}) ===", canvas.edges.len());
                for e in &canvas.edges {
                    let label = e.label.as_deref().unwrap_or("");
                    println!("  {} → {}{}", e.from_node, e.to_node,
                        if label.is_empty() { String::new() } else { format!(" [{label}]") });
                }
            }
        }

        Commands::New { title, template } => {
            let mut vault = Vault::open(vault_path.clone())?;
            let content = if let Some(tpl_name) = template {
                let tpl = rust_vault::templates::load_template(
                    &vault_path, &vault.config.templates_folder, &tpl_name)?;
                rust_vault::templates::expand_template(&tpl, &title)
            } else {
                format!("# {title}\n")
            };

            let rel_path = PathBuf::from(format!("{title}.md"));
            let created = vault.create_note(&rel_path, &content)?;
            println!("Created: {}", created.display());
        }

        Commands::Daily => {
            let mut vault = Vault::open(vault_path.clone())?;
            let (date_str, _) = {
                let now = std::time::SystemTime::now();
                let secs = now.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
                let days = secs / 86400;
                let tod = secs % 86400;
                let h = tod / 3600;
                let m = (tod % 3600) / 60;
                // Hinnant algorithm
                let z = days as i64 + 719468;
                let era = if z >= 0 { z } else { z - 146096 } / 146097;
                let doe = (z - era * 146097) as u32;
                let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
                let y = yoe as i64 + era * 400;
                let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
                let mp = (5 * doy + 2) / 153;
                let d = doy - (153 * mp + 2) / 5 + 1;
                let mo = if mp < 10 { mp + 3 } else { mp - 9 };
                let y = if mo <= 2 { y + 1 } else { y };
                (format!("{y:04}-{mo:02}-{d:02}"), format!("{h:02}:{m:02}"))
            };

            let folder = &vault.config.daily_notes_folder;
            let rel_path = PathBuf::from(folder).join(format!("{date_str}.md"));
            let abs_path = vault_path.join(&rel_path);

            if abs_path.exists() {
                println!("Today's note exists: {}", rel_path.display());
            } else {
                std::fs::create_dir_all(abs_path.parent().unwrap())?;
                let content = if let Some(tpl_name) = &vault.config.daily_notes_template {
                    let tpl = rust_vault::templates::load_template(
                        &vault_path, &vault.config.templates_folder, tpl_name)?;
                    rust_vault::templates::expand_template(&tpl, &date_str)
                } else {
                    format!("# {date_str}\n")
                };
                vault.create_note(&rel_path, &content)?;
                println!("Created: {}", rel_path.display());
            }
        }

        Commands::Templates => {
            let vault = Vault::open(vault_path.clone())?;
            let templates = rust_vault::templates::list_templates(
                &vault_path, &vault.config.templates_folder);
            if templates.is_empty() {
                println!("No templates in {}/", vault.config.templates_folder);
            } else {
                for t in templates {
                    println!("  {t}");
                }
            }
        }

        Commands::Rename { from, to } => {
            let mut vault = Vault::open(vault_path)?;
            let from_path = PathBuf::from(&from);
            let to_path = PathBuf::from(&to);
            vault.rename_note(&from_path, &to_path)?;
            println!("{from} → {to} (links rewritten)");
        }

        Commands::Delete { path, force } => {
            let mut vault = Vault::open(vault_path)?;
            let p = PathBuf::from(&path);
            if force {
                vault.force_delete_note(&p)?;
                println!("Deleted: {path}");
            } else {
                vault.delete_note(&p)?;
                println!("Trashed: {path} → .trash/");
            }
        }

        Commands::Export { output } => {
            let vault = Vault::open(vault_path.clone())?;
            let out_dir = if output.is_relative() {
                vault_path.join(&output)
            } else {
                output.clone()
            };

            let opts = rust_vault::export::ExportOptions {
                out_dir: out_dir.clone(),
                vault_root: vault_path,
            };
            let exported = rust_vault::export::export_vault(&vault.metadata, &opts)?;
            println!("Exported {exported} pages → {}", out_dir.display());
        }

        Commands::Publish { output, title } => {
            let vault = Vault::open(vault_path.clone())?;
            let out_dir = if output.is_relative() {
                vault_path.join(&output)
            } else {
                output.clone()
            };
            let opts = rust_vault::export::ExportOptions {
                out_dir: out_dir.clone(),
                vault_root: vault_path,
            };
            let exported = rust_vault::export::publish_site(&vault.metadata, &opts, &title)?;
            println!("Published {exported} pages → {}", out_dir.display());
            println!("Includes: sitemap.xml, robots.txt, 404.html");
            println!("Deploy with: cd {} && npx serve .", out_dir.display());
        }

        Commands::Validate => {
            let vault = Vault::open(vault_path)?;
            let mut issues = 0u32;

            // Unresolved links
            for (src, unresolved) in &vault.metadata.unresolved_links {
                for (link, count) in unresolved {
                    println!("BROKEN  {} → {} ({}x)", src.display(), link, count);
                    issues += 1;
                }
            }

            // Orphans
            let orphans = vault.metadata.get_orphans();
            for o in &orphans {
                println!("ORPHAN  {}", o.display());
                issues += 1;
            }

            // Dead-ends
            let dead = vault.metadata.get_dead_ends();
            for d in &dead {
                println!("DEAD    {}", d.display());
                issues += 1;
            }

            // Duplicate basenames in file lookup
            let files = vault.get_markdown_files();
            let mut basename_count: std::collections::HashMap<String, Vec<PathBuf>> =
                std::collections::HashMap::new();
            for f in &files {
                let name = f.file_stem()
                    .map(|s| s.to_slash_lossy().to_lowercase())
                    .unwrap_or_default();
                basename_count.entry(name).or_default().push(f.clone());
            }
            for (name, paths) in &basename_count {
                if paths.len() > 1 {
                    println!("DUPE    \"{}\" appears {} times:", name, paths.len());
                    for p in paths {
                        println!("          {}", p.display());
                    }
                    issues += 1;
                }
            }

            // Missing frontmatter
            for (path, cached) in &vault.metadata.file_cache {
                if cached.frontmatter.is_none() {
                    println!("NO-FM   {}", path.display());
                    issues += 1;
                }
            }

            if issues == 0 {
                println!("Vault OK — no issues found.");
            } else {
                println!("\n{issues} issue(s) found.");
            }
        }

        Commands::Watch => {
            let mut vault = Vault::open(vault_path.clone())?;
            let files = vault.get_markdown_files();
            println!("Watching vault ({} notes)… Ctrl-C to stop.", files.len());

            let watcher = rust_vault::watcher::VaultWatcher::new(vault_path)?;
            loop {
                match watcher.receiver.recv() {
                    Ok(event) => {
                        let desc = match &event {
                            rust_vault::watcher::VaultEvent::Created(p) => format!("+ {}", p.display()),
                            rust_vault::watcher::VaultEvent::Modified(p) => format!("~ {}", p.display()),
                            rust_vault::watcher::VaultEvent::Deleted(p) => format!("- {}", p.display()),
                            rust_vault::watcher::VaultEvent::Renamed { from, to } =>
                                format!("→ {} → {}", from.display(), to.display()),
                        };
                        if let Err(e) = vault.handle_event(event) {
                            eprintln!("  err: {e}");
                        } else {
                            let count = vault.get_markdown_files().len();
                            println!("{desc}  [{count} notes]");
                        }
                    }
                    Err(_) => break,
                }
            }
        }

        Commands::Graph { format, output } => {
            let vault = Vault::open(vault_path)?;
            let g = rust_vault::graph::VaultGraph::from_metadata(&vault.metadata);

            let content = match format.as_str() {
                "json" => g.to_json(),
                _ => g.to_dot(),
            };

            if let Some(out_path) = output {
                std::fs::write(&out_path, &content)
                    .with_context(|| format!("writing {}", out_path.display()))?;
                println!("Graph exported: {} nodes, {} edges → {}",
                    g.node_count(), g.edge_count(), out_path.display());
            } else {
                println!("{content}");
            }
        }

        Commands::Random => {
            let vault = Vault::open(vault_path)?;
            match vault.random_note() {
                Some(p) => println!("{}", p.display()),
                None => println!("No notes in vault."),
            }
        }

        Commands::Merge { source, target } => {
            let mut vault = Vault::open(vault_path)?;
            let src = PathBuf::from(&source);
            let tgt = PathBuf::from(&target);
            vault.merge_notes(&src, &tgt)?;
            println!("Merged {source} → {target} (source trashed)");
        }

        Commands::Convert { rules, note, apply, list } => {
            if list {
                for r in rust_vault::convert::RULES {
                    println!("{:16} {}   {}", r.id, r.label, r.example);
                }
                return Ok(());
            }
            let ids = rust_vault::convert::parse_rules(&rules);
            if !rules.trim().is_empty() && ids.is_empty() {
                anyhow::bail!("no known rules in \"{rules}\" (see --list)");
            }
            let mut vault = Vault::open(vault_path)?;
            let changes = rust_vault::convert::convert_vault(&mut vault, &ids, note.as_deref(), apply)?;
            for c in &changes {
                println!("{:5}  {}", c.changes, c.path);
            }
            let total: usize = changes.iter().map(|c| c.changes).sum();
            let n = |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
            let what = format!("{} in {}", n(total, "change", "changes"), n(changes.len(), "note", "notes"));
            if total == 0 {
                println!("Nothing to convert.");
            } else if apply {
                println!("Converted {what}. Earlier versions are in .vault-history.");
            } else {
                println!("{what} would be made. Run again with --apply to write them.");
            }
        }

        Commands::Split { path, heading } => {
            let mut vault = Vault::open(vault_path)?;
            let p = PathBuf::from(&path);
            let new_path = vault.split_note(&p, &heading)?;
            println!("Split {} at \"{heading}\" → {}", path, new_path.display());
        }

        Commands::Attachments => {
            let vault = Vault::open(vault_path)?;
            let mut atts = vault.get_attachments();
            atts.sort();
            if atts.is_empty() {
                println!("No attachments.");
            } else {
                println!("{} attachment(s):", atts.len());
                for a in &atts {
                    println!("  {}", a.display());
                }
            }
        }

        Commands::Bookmarks => {
            let store = rust_vault::bookmarks::BookmarkStore::load(&vault_path)?;
            let paths = store.file_paths();
            if paths.is_empty() {
                println!("No bookmarks.");
            } else {
                println!("{} bookmarked files:", paths.len());
                for p in &paths {
                    println!("  {}", p.display());
                }
            }
        }

        Commands::Serve { dir, port } => {
            let serve_dir = if dir.is_relative() {
                vault_path.join(&dir)
            } else {
                dir.clone()
            };
            if !serve_dir.exists() {
                anyhow::bail!("{} does not exist. Run `export` first.", serve_dir.display());
            }
            println!("Serving {} on http://localhost:{port}", serve_dir.display());
            println!("Press Ctrl+C to stop.");
            serve_static(&serve_dir, port)?;
        }

        Commands::Vaults => {
            let home = dirs::home_dir().unwrap_or_default();
            let mut found = Vec::new();
            for entry in walkdir::WalkDir::new(&home)
                .max_depth(4)
                .into_iter()
                .filter_map(|e| e.ok())
            {
                if (entry.file_name() == rust_vault::config::CONFIG_DIR || entry.file_name() == rust_vault::config::LEGACY_CONFIG_DIR) && entry.file_type().is_dir() {
                    if let Some(parent) = entry.path().parent() {
                        found.push(parent.to_path_buf());
                    }
                }
            }
            if found.is_empty() {
                println!("No vaults found.");
            } else {
                println!("{} vault(s) found:", found.len());
                for v in &found {
                    println!("  {}", v.display());
                }
            }
        }

        Commands::Web { port, open } => {
            rust_vault::web::start_server_opts(vault_path, port, open)?;
        }

        Commands::Plugin { action } => {
            let mgr = rust_vault::plugins::PluginManager::load(&vault_path);

            match action {
                PluginAction::List => {
                    if mgr.plugins.is_empty() {
                        println!("No plugins installed.");
                        println!("Run `rust-vault plugin init <id> <name>` to create one.");
                    } else {
                        println!("{} plugin(s):", mgr.plugins.len());
                        for p in &mgr.plugins {
                            println!("  {} v{} — {}", p.id, p.version, p.name);
                            for cmd in &p.commands {
                                println!("    {}:{} — {}", p.id, cmd.name, cmd.description);
                            }
                        }
                    }
                }
                PluginAction::Init { id, name } => {
                    let dir = mgr.init_plugin(&id, &name)?;
                    println!("Plugin scaffolded: {}", dir.display());
                    println!("Edit manifest.json and add scripts.");
                }
                PluginAction::Run { command, args } => {
                    let parts: Vec<&str> = command.splitn(2, ':').collect();
                    if parts.len() != 2 {
                        anyhow::bail!("Format: plugin-id:command-name");
                    }
                    let output = mgr.run_command(parts[0], parts[1], &args)?;
                    print!("{output}");
                }
            }
        }

        Commands::Sync { action } => {
            let syncer = rust_vault::sync::VaultSync::new(vault_path);

            match action {
                SyncAction::Init => {
                    let msg = syncer.init()?;
                    println!("{msg}");
                }
                SyncAction::Status => {
                    let s = syncer.status()?;
                    if !s.is_git_repo {
                        println!("Not a git repo. Run `rust-vault sync init` first.");
                    } else {
                        println!("Branch:      {}", s.branch);
                        println!("Remote:      {}", if s.has_remote { "yes" } else { "no" });
                        println!("Uncommitted: {}", s.uncommitted);
                        if s.has_remote {
                            println!("Ahead:       {}", s.ahead);
                            println!("Behind:      {}", s.behind);
                        }
                    }
                }
                SyncAction::Snapshot { message } => {
                    let out = syncer.snapshot(&message)?;
                    println!("{out}");
                }
                SyncAction::Push => {
                    let out = syncer.push()?;
                    println!("{out}");
                }
                SyncAction::Pull => {
                    let out = syncer.pull()?;
                    println!("{out}");
                }
                SyncAction::Full => {
                    let out = syncer.sync_full()?;
                    print!("{out}");
                }
                SyncAction::Log { count } => {
                    let out = syncer.log(count)?;
                    print!("{out}");
                }
                SyncAction::Diff => {
                    let out = syncer.diff()?;
                    if out.trim().is_empty() {
                        println!("No uncommitted changes.");
                    } else {
                        print!("{out}");
                    }
                }
            }
        }

        Commands::Coverage { output } => {
            let (done, total) = rust_vault::coverage::write_coverage(&output)?;
            println!("{done} / {total}");
        }

        Commands::BuildHelp { input, output } => {
            rust_vault::site_gen::build_help(&input, &output)?;
            println!("help → {}", output.display());
        }

        Commands::BuildSite { output } => {
            rust_vault::site_gen::build_site(&output)?;
            println!("site → {}", output.display());
        }
    }

    Ok(())
}
