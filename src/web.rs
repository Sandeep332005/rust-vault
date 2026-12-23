use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use crate::SlashPath;

use crate::graph::VaultGraph;
use crate::vault::Vault;

/// Where the Help dialog's Community "Join" button goes.
const COMMUNITY_URL: &str = "https://discord.gg/bFVsPfkTH9";

pub fn start_server(vault_root: PathBuf, port: u16) -> crate::error::Result<()> {
    start_server_opts(vault_root, port, false)
}

/// Opens `url` in the default browser. Errors are ignored: the address is also printed.
fn open_in_browser(url: &str) {
    let _ = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else if cfg!(target_os = "windows") {
        std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
}

/// Like `start_server`; with `open`, the default browser opens the page once the server is listening.
pub fn start_server_opts(mut vault_root: PathBuf, port: u16, open: bool) -> crate::error::Result<()> {
    let vault = Arc::new(Mutex::new(Vault::open(vault_root.clone())?));
    // The vault the server was started with, and a throwaway sandbox vault of starter notes
    // that is recreated each time it is opened and deleted when the user leaves it.
    let main_root = vault_root.clone();
    let sandbox_root = std::env::temp_dir().join(format!("rust-vault-sandbox-{port}"));
    if sandbox_root != main_root { let _ = std::fs::remove_dir_all(&sandbox_root); }
    let listener = TcpListener::bind(format!("127.0.0.1:{port}"))?;
    // Changes on every server start, so open pages can tell they are running an older build.
    let build_id = format!("{}-{}", env!("CARGO_PKG_VERSION"),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0));

    eprintln!("rust-vault web UI: http://localhost:{port}");
    eprintln!("Press Ctrl+C to stop.");
    if open { open_in_browser(&format!("http://localhost:{port}/")); }

    for stream in listener.incoming() {
        let mut stream = match stream { Ok(s) => s, Err(_) => continue };
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
        let Some(req) = read_request(&mut stream) else { continue };
        let method = req.method.clone();
        let body = req.body.clone();
        let query = req.query.clone();
        let clean_path = req.path.as_str();

        // Reject cross-origin state changes (CSRF from other sites open in the browser).
        if method != "GET" && method != "HEAD" {
            if let Some(origin) = req.headers.get("origin") {
                let ok = origin == &format!("http://localhost:{port}")
                    || origin == &format!("http://127.0.0.1:{port}");
                if !ok {
                    let _ = stream.write_all(json_response(403, "{\"error\":\"cross-origin request refused\"}").as_bytes());
                    continue;
                }
            }
        }

        // Every path parameter must stay inside the vault.
        let mut bad_path = false;
        for key in ["path", "from", "to", "source", "target", "folder"] {
            if let Some(p) = query.get(key) {
                if safe_rel(p).is_none() { bad_path = true; }
            }
        }
        if bad_path {
            let _ = stream.write_all(json_response(400, "{\"error\":\"invalid path\"}").as_bytes());
            continue;
        }

        // Bundled fonts (assets/fonts, SIL Open Font License): binary, so written directly.
        if method == "GET" && clean_path.starts_with("/assets/fonts/") {
            const FONTS: [(&str, &[u8]); 7] = [
                ("material-symbols-outlined.woff2", include_bytes!("../assets/fonts/material-symbols-outlined.woff2")),
                ("space-grotesk.woff2", include_bytes!("../assets/fonts/space-grotesk.woff2")),
                ("newsreader.woff2", include_bytes!("../assets/fonts/newsreader.woff2")),
                ("newsreader-italic.woff2", include_bytes!("../assets/fonts/newsreader-italic.woff2")),
                ("space-mono.woff2", include_bytes!("../assets/fonts/space-mono.woff2")),
                ("space-mono-italic.woff2", include_bytes!("../assets/fonts/space-mono-italic.woff2")),
                ("space-mono-bold.woff2", include_bytes!("../assets/fonts/space-mono-bold.woff2")),
            ];
            let name = &clean_path["/assets/fonts/".len()..];
            match FONTS.iter().find(|(n, _)| *n == name) {
                Some((_, bytes)) => {
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: font/woff2\r\nCache-Control: max-age=604800\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", bytes.len());
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(bytes);
                }
                None => { let _ = stream.write_all(json_response(404, "{\"error\":\"not found\"}").as_bytes()); }
            }
            continue;
        }

        let response = match (method.as_str(), clean_path) {
            ("GET", "/assets/rv-editor.js") => {
                // Live Preview editor (CodeMirror 6), bundled from editor/ by `npm run build`.
                const JS: &str = include_str!("../assets/rv-editor.js");
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/javascript; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{JS}",
                    JS.len()
                )
            }
            ("GET", "/assets/rv-live.wasm") => {
                // Rust Live Preview parser core (src/live_parse.rs via crates/rv-live). Stored
                // gzip-compressed to keep the app small; the browser decompresses it.
                const WASM: &[u8] = include_bytes!("../assets/rv-live.wasm.gz");
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/wasm\r\nContent-Encoding: gzip\r\nCache-Control: no-cache\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                    WASM.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(WASM);
                continue;
            }
            ("GET", "/assets/rv-map.js") => {
                // Leaflet for the Bases map view (editor/src/map.js), fetched only when a map view opens.
                const JS: &str = include_str!("../assets/rv-map.js");
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/javascript; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{JS}",
                    JS.len()
                )
            }
            ("GET", "/favicon.ico") => {
                const SVG: &str = include_str!("../assets/logo.svg");
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/svg+xml\r\nCache-Control: max-age=86400\r\nContent-Length: {}\r\n\r\n{SVG}",
                    SVG.len()
                )
            }
            ("GET", "/help") => {
                // The built-in help page (assets/help.html), opened by Help -> Docs.
                const HELP: &str = include_str!("../assets/help.html");
                html_response(200, &HELP.replace("__LOGO__", include_str!("../assets/logo.svg")))
            }
            ("GET", "/") => html_response(200, &render_app_page().replace("__RV_BUILD__", &build_id)),
            ("GET", "/api/files") => {
                let v = vault.lock().unwrap();
                let mut files: Vec<String> = v.get_markdown_files()
                    .iter().map(|p| p.to_slash_lossy().to_string()).collect();
                files.sort();
                json_response(200, &serde_json::to_string(&files).unwrap())
            }
            ("GET", "/api/file") => {
                let file_path = query.get("path").cloned().unwrap_or_default();
                let mut v = vault.lock().unwrap();
                let p = PathBuf::from(&file_path);
                match v.read_note(&p) {
                    Ok(content) => json_response(200, &serde_json::json!({
                        "path": file_path,
                        "content": content,
                    }).to_string()),
                    Err(e) => json_response(404, &format!("{{\"error\":\"{e}\"}}")),
                }
            }
            ("PUT", "/api/file") => {
                let file_path = query.get("path").cloned().unwrap_or_default();
                let mut v = vault.lock().unwrap();
                let p = PathBuf::from(&file_path);
                match v.modify_note(&p, &body) {
                    Ok(()) => json_response(200, "{\"ok\":true}"),
                    Err(e) => json_response(500, &format!("{{\"error\":\"{e}\"}}")),
                }
            }
            ("POST", "/api/file") => {
                let file_path = query.get("path").cloned().unwrap_or_default();
                let mut v = vault.lock().unwrap();
                let p = PathBuf::from(&file_path);
                match v.create_note(&p, &body) {
                    Ok(actual) => json_response(200, &serde_json::json!({
                        "path": actual.to_slash_lossy()
                    }).to_string()),
                    Err(e) => json_response(500, &format!("{{\"error\":\"{e}\"}}")),
                }
            }
            ("DELETE", "/api/file") => {
                let file_path = query.get("path").cloned().unwrap_or_default();
                let mut v = vault.lock().unwrap();
                let p = PathBuf::from(&file_path);
                match v.delete_note(&p) {
                    Ok(()) => json_response(200, "{\"ok\":true}"),
                    Err(e) => json_response(500, &format!("{{\"error\":\"{e}\"}}")),
                }
            }
            ("GET", "/api/preview") => {
                let file_path = query.get("path").cloned().unwrap_or_default();
                let mut v = vault.lock().unwrap();
                let p = PathBuf::from(&file_path);
                let content = v.read_note(&p).unwrap_or_default();
                let body_text = crate::export::strip_frontmatter_pub(&content);
                let cleaned = crate::links::strip_comments(body_text);
                let parser = pulldown_cmark::Parser::new(&cleaned);
                let mut html = String::new();
                pulldown_cmark::html::push_html(&mut html, parser);
                json_response(200, &serde_json::json!({"html": html}).to_string())
            }
            ("GET", "/api/search") => {
                let q = query.get("q").cloned().unwrap_or_default();
                let v = vault.lock().unwrap();
                if let Ok(engine) = crate::search::SearchEngine::new() {
                    if let Ok(mut writer) = engine.writer() {
                        for (path, cached) in &v.metadata.file_cache {
                            let content = std::fs::read_to_string(vault_root.join(path))
                                .unwrap_or_default();
                            let tags: Vec<String> = cached.tags.iter()
                                .map(|t| t.tag.clone()).collect();
                            engine.index_file(&writer, path, &content, &tags);
                        }
                        let _ = writer.commit();
                    }
                    let results = engine.search(&q, 20).unwrap_or_default();
                    let items: Vec<serde_json::Value> = results.iter().map(|r| {
                        serde_json::json!({"path": r.path.to_slash_lossy(), "score": r.score})
                    }).collect();
                    json_response(200, &serde_json::to_string(&items).unwrap())
                } else {
                    json_response(500, "[]")
                }
            }
            ("GET", "/api/graph") => {
                let v = vault.lock().unwrap();
                let g = VaultGraph::from_metadata(&v.metadata);
                json_response(200, &g.to_json())
            }
            ("GET", "/api/stats") => {
                let v = vault.lock().unwrap();
                let files = v.get_markdown_files();
                let tags = v.metadata.get_all_tags();
                let total_links: u32 = v.metadata.resolved_links.values()
                    .flat_map(|m| m.values()).sum();
                let words = v.total_word_count();
                json_response(200, &serde_json::json!({
                    "notes": files.len(),
                    "words": words,
                    "links": total_links,
                    "tags": tags.len(),
                    "orphans": v.metadata.get_orphans().len(),
                    "dead_ends": v.metadata.get_dead_ends().len(),
                }).to_string())
            }
            ("GET", "/api/backlinks") => {
                let file_path = query.get("path").cloned().unwrap_or_default();
                let v = vault.lock().unwrap();
                let p = PathBuf::from(&file_path);
                let bl = v.metadata.get_backlinks(&p);
                let items: Vec<serde_json::Value> = bl.keys().map(|p| {
                    let display = v.metadata.get_display_name(p);
                    serde_json::json!({"path": p.to_slash_lossy(), "display": display})
                }).collect();
                json_response(200, &serde_json::to_string(&items).unwrap())
            }
            ("PUT", "/api/history/save") => {
                let file_path = query.get("path").cloned().unwrap_or_default();
                let v = vault.lock().unwrap();
                let p = PathBuf::from(&file_path);
                let hist_dir = vault_root.join(".vault-history").join(&file_path);
                let _ = std::fs::create_dir_all(&hist_dir);
                if let Ok(content) = std::fs::read_to_string(vault_root.join(&p)) {
                    let ts = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default().as_secs();
                    let _ = std::fs::write(hist_dir.join(format!("{ts}.md")), &content);
                    drop(v);
                    json_response(200, &format!("{{\"version\":{ts}}}"))
                } else {
                    json_response(404, "{\"error\":\"file not found\"}")
                }
            }
            ("GET", "/api/history") => {
                let file_path = query.get("path").cloned().unwrap_or_default();
                let hist_dir = vault_root.join(".vault-history").join(&file_path);
                let mut versions: Vec<u64> = Vec::new();
                if hist_dir.is_dir() {
                    if let Ok(entries) = std::fs::read_dir(&hist_dir) {
                        for entry in entries.flatten() {
                            if let Some(name) = entry.file_name().to_str() {
                                if let Some(ts) = name.strip_suffix(".md") {
                                    if let Ok(n) = ts.parse::<u64>() {
                                        versions.push(n);
                                    }
                                }
                            }
                        }
                    }
                }
                versions.sort_unstable();
                versions.reverse();
                json_response(200, &serde_json::to_string(&versions).unwrap())
            }
            ("GET", "/api/history/version") => {
                let file_path = query.get("path").cloned().unwrap_or_default();
                let version = query.get("version").cloned().unwrap_or_default();
                let version = if version.chars().all(|c| c.is_ascii_digit()) && !version.is_empty() { version } else { "invalid".into() };
                let hist_file = vault_root.join(".vault-history").join(&file_path).join(format!("{version}.md"));
                if hist_file.exists() {
                    let content = std::fs::read_to_string(&hist_file).unwrap_or_default();
                    json_response(200, &serde_json::json!({"content": content}).to_string())
                } else {
                    json_response(404, "{\"error\":\"version not found\"}")
                }
            }
            ("GET", "/api/tags") => {
                let v = vault.lock().unwrap();
                let mut tags: Vec<(String, u32)> = v.metadata.get_all_tags().into_iter().collect();
                tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                let items: Vec<serde_json::Value> = tags.iter()
                    .map(|(t, c)| serde_json::json!({"tag": t, "count": c})).collect();
                json_response(200, &serde_json::to_string(&items).unwrap())
            }
            ("GET", "/api/tag-files") => {
                let tag = query.get("tag").cloned().unwrap_or_default();
                let needle = tag.trim_start_matches('#').to_lowercase();
                let v = vault.lock().unwrap();
                let mut out: Vec<String> = v.metadata.file_cache.iter()
                    .filter(|(_, c)| c.tags.iter().any(|t| {
                        let t = t.tag.trim_start_matches('#').to_lowercase();
                        t == needle || t.starts_with(&format!("{needle}/"))
                    }))
                    .map(|(p, _)| p.to_slash_lossy().to_string()).collect();
                out.sort();
                json_response(200, &serde_json::to_string(&out).unwrap())
            }
            ("GET", "/api/outgoing") => {
                let file_path = query.get("path").cloned().unwrap_or_default();
                let v = vault.lock().unwrap();
                let p = PathBuf::from(&file_path);
                let mut resolved: Vec<serde_json::Value> = v.metadata.resolved_links.get(&p)
                    .map(|m| m.iter().map(|(dest, n)| serde_json::json!({
                        "path": dest.to_slash_lossy(),
                        "display": v.metadata.get_display_name(dest),
                        "count": n,
                    })).collect()).unwrap_or_default();
                resolved.sort_by(|a, b| a["display"].as_str().cmp(&b["display"].as_str()));
                let mut unresolved: Vec<serde_json::Value> = v.metadata.unresolved_links.get(&p)
                    .map(|m| m.iter().map(|(t, n)| serde_json::json!({"link": t, "count": n})).collect())
                    .unwrap_or_default();
                unresolved.sort_by(|a, b| a["link"].as_str().cmp(&b["link"].as_str()));
                json_response(200, &serde_json::json!({"resolved": resolved, "unresolved": unresolved}).to_string())
            }
            ("POST", "/api/rename") => {
                let from = query.get("from").cloned().unwrap_or_default();
                let to = query.get("to").cloned().unwrap_or_default();
                let mut v = vault.lock().unwrap();
                if from.is_empty() || to.is_empty() {
                    json_response(400, "{\"error\":\"from and to are required\"}")
                } else if v.adapter.exists(&PathBuf::from(&to)) {
                    json_response(409, "{\"error\":\"a file with that name already exists\"}")
                } else {
                    if let Some(parent) = vault_root.join(&to).parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    match v.rename_note(&PathBuf::from(&from), &PathBuf::from(&to)) {
                        Ok(()) => {
                            if let Ok(mut b) = crate::bookmarks::BookmarkStore::load(&vault_root) {
                                if b.file_paths().iter().any(|p| p.to_slash_lossy() == from) {
                                    b.remove_file(&from);
                                    b.add_file(&to);
                                    let _ = b.save(&vault_root);
                                }
                            }
                            // Notes get their links updated by rename_note; for bases, canvases and
                            // attachments, rewrite [[...]] / ![[...]] links that name the file.
                            let mut updated = 0usize;
                            if !from.to_lowercase().ends_with(".md") {
                                for note in v.get_markdown_files() {
                                    let Ok(content) = v.read_note(&note) else { continue };
                                    if let Some(new_content) = rewrite_file_links(&content, &from, &to) {
                                        if v.modify_note(&note, &new_content).is_ok() { updated += 1; }
                                    }
                                }
                            }
                            json_response(200, &serde_json::json!({"path": to, "linksUpdated": updated}).to_string())
                        }
                        Err(e) => json_response(500, &serde_json::json!({"error": e.to_string()}).to_string()),
                    }
                }
            }
            ("GET", "/api/bookmarks") => {
                let b = crate::bookmarks::BookmarkStore::load(&vault_root)
                    .unwrap_or(crate::bookmarks::BookmarkStore { items: vec![] });
                json_response(200, &serde_json::to_string(&b.items).unwrap())
            }
            ("POST", "/api/bookmarks") | ("DELETE", "/api/bookmarks") => {
                let mut b = crate::bookmarks::BookmarkStore::load(&vault_root)
                    .unwrap_or(crate::bookmarks::BookmarkStore { items: vec![] });
                if let Some(p) = query.get("path") {
                    if method == "POST" { b.add_file(p) } else { b.remove_file(p) }
                } else if let Some(q) = query.get("search") {
                    if method == "POST" { b.add_search(q) }
                }
                match b.save(&vault_root) {
                    Ok(()) => json_response(200, &serde_json::to_string(&b.items).unwrap()),
                    Err(e) => json_response(500, &serde_json::json!({"error": e.to_string()}).to_string()),
                }
            }
            ("GET", "/api/file-times") => {
                // path -> [modified_ms, created_ms]; created falls back to modified where unsupported.
                let v = vault.lock().unwrap();
                let ms = |t: std::io::Result<std::time::SystemTime>| t.ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64);
                let mut map = serde_json::Map::new();
                for p in v.get_markdown_files() {
                    if let Ok(md) = std::fs::metadata(vault_root.join(&p)) {
                        let m = ms(md.modified()).unwrap_or(0);
                        let c = ms(md.created()).unwrap_or(m);
                        map.insert(p.to_slash_lossy().to_string(), serde_json::json!([m, c]));
                    }
                }
                json_response(200, &serde_json::Value::Object(map).to_string())
            }
            ("GET", "/api/assets") => {
                // Non-Markdown files (images, PDFs, ...) for resolving ![[embeds]]; dot-folders are skipped.
                let mut out: Vec<String> = Vec::new();
                let walker = walkdir::WalkDir::new(&vault_root).follow_links(false).into_iter()
                    .filter_entry(|e| e.depth() == 0 || !e.file_name().to_slash_lossy().starts_with('.'));
                for entry in walker.flatten() {
                    if !entry.file_type().is_file() { continue; }
                    let p = entry.path();
                    if p.extension().and_then(|e| e.to_str()).map_or(false, |e| e.eq_ignore_ascii_case("md")) { continue; }
                    if let Ok(rel) = p.strip_prefix(&vault_root) {
                        out.push(rel.to_slash_lossy().replace('\\', "/"));
                    }
                    if out.len() >= 10000 { break; }
                }
                out.sort();
                json_response(200, &serde_json::to_string(&out).unwrap())
            }
            // ---- Canvas files (JSON Canvas format) ----
            ("GET", "/api/canvases") => {
                let mut out: Vec<String> = Vec::new();
                let walker = walkdir::WalkDir::new(&vault_root).follow_links(false).into_iter()
                    .filter_entry(|e| e.depth() == 0 || !e.file_name().to_slash_lossy().starts_with('.'));
                for entry in walker.flatten() {
                    let p = entry.path();
                    if entry.file_type().is_file() && p.extension().and_then(|e| e.to_str()) == Some("canvas") {
                        if let Ok(rel) = p.strip_prefix(&vault_root) { out.push(rel.to_slash_lossy().replace('\\', "/")); }
                    }
                }
                out.sort();
                json_response(200, &serde_json::to_string(&out).unwrap())
            }
            ("GET", "/api/canvas") | ("PUT", "/api/canvas") | ("POST", "/api/canvas") => {
                let rel = query.get("path").cloned().unwrap_or_default();
                match safe_rel(&rel) {
                    Some(r) if r.extension().and_then(|e| e.to_str()) == Some("canvas") => {
                        let full = vault_root.join(&r);
                        if method == "GET" {
                            match std::fs::read_to_string(&full) {
                                Ok(text) => json_response(200, &serde_json::json!({ "path": rel, "content": text }).to_string()),
                                Err(_) => json_response(404, "{\"error\":\"Canvas not found\"}"),
                            }
                        } else {
                            let text = if body.trim().is_empty() { "{\"nodes\":[],\"edges\":[]}".to_string() } else { body.clone() };
                            match serde_json::from_str::<serde_json::Value>(&text) {
                                Ok(v) if v.is_object() => {
                                    let mut target = full.clone();
                                    let mut rel_out = r.clone();
                                    if method == "POST" {
                                        // New canvas: never overwrite, pick "Name 1.canvas", "Name 2.canvas", ...
                                        let stem = r.file_stem().map(|s| s.to_slash_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
                                        let mut n = 1;
                                        while target.exists() {
                                            rel_out = r.with_file_name(format!("{stem} {n}.canvas"));
                                            target = vault_root.join(&rel_out);
                                            n += 1;
                                        }
                                    }
                                    if method == "PUT" && !target.exists() {
                                        json_response(404, "{\"error\":\"Canvas not found\"}")
                                    } else {
                                        if let Some(parent) = target.parent() { let _ = std::fs::create_dir_all(parent); }
                                        let tmp = target.with_extension("canvas.tmp");
                                        match std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &target)) {
                                            Ok(()) => json_response(200, &serde_json::json!({ "ok": true, "path": rel_out.to_slash_lossy().replace('\\', "/") }).to_string()),
                                            Err(e) => json_response(500, &serde_json::json!({ "error": e.to_string() }).to_string()),
                                        }
                                    }
                                }
                                _ => json_response(400, "{\"error\":\"Canvas must be a JSON object\"}"),
                            }
                        }
                    }
                    _ => json_response(400, "{\"error\":\"Not a .canvas path\"}"),
                }
            }
            // ---- Bases: note metadata for queries, .base files, property edits ----
            ("GET", "/api/notes-meta") => {
                // One row per note: front matter properties, tags (front matter + inline), links,
                // backlinks, size and times. Bases filter/sort/group over this in the browser.
                let v = vault.lock().unwrap();
                let rel_of = |p: &std::path::Path| p.to_slash_lossy().replace('\\', "/");
                let mut back: HashMap<String, Vec<String>> = HashMap::new();
                for (src, dests) in &v.metadata.resolved_links {
                    for d in dests.keys() { back.entry(rel_of(d)).or_default().push(rel_of(src)); }
                }
                let ms = |t: std::io::Result<std::time::SystemTime>| t.ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
                let mut out = Vec::new();
                for p in v.get_markdown_files() {
                    let rel = rel_of(&p);
                    let full = vault_root.join(&p);
                    let content = std::fs::read_to_string(&full).unwrap_or_default();
                    let fm = crate::frontmatter::parse_frontmatter(&content);
                    let props = fm.raw_yaml.as_deref()
                        .and_then(|y| serde_yaml::from_str::<serde_yaml::Value>(y).ok())
                        .and_then(|y| serde_json::to_value(&y).ok())
                        .filter(|j| j.is_object())
                        .unwrap_or_else(|| serde_json::json!({}));
                    let mut tags: Vec<String> = Vec::new();
                    for key in ["tags", "tag"] {
                        match props.get(key) {
                            Some(serde_json::Value::Array(a)) => a.iter().filter_map(|t| t.as_str()).for_each(|t| tags.push(t.to_string())),
                            Some(serde_json::Value::String(t)) => t.split(|c: char| c == ',' || c.is_whitespace()).filter(|t| !t.is_empty()).for_each(|t| tags.push(t.to_string())),
                            _ => {}
                        }
                    }
                    if let Some(c) = v.metadata.get_file_cache(&p) { for t in &c.tags { tags.push(t.tag.clone()); } }
                    let mut tags: Vec<String> = tags.into_iter().map(|t| t.trim().trim_start_matches('#').to_string()).filter(|t| !t.is_empty()).collect();
                    tags.sort(); tags.dedup();
                    let mut links: Vec<String> = v.metadata.resolved_links.get(&p).map(|m| m.keys().map(|d| rel_of(d)).collect()).unwrap_or_default();
                    links.sort();
                    let (size, mtime, ctime) = match std::fs::metadata(&full) {
                        Ok(md) => { let m = ms(md.modified()); (md.len(), m, { let c = ms(md.created()); if c == 0 { m } else { c } }) }
                        Err(_) => (0, 0, 0),
                    };
                    let mut backlinks = back.remove(&rel).unwrap_or_default(); backlinks.sort();
                    out.push(serde_json::json!({
                        "path": rel, "size": size, "mtime": mtime, "ctime": ctime,
                        "tags": tags, "links": links, "backlinks": backlinks, "properties": props,
                    }));
                }
                json_response(200, &serde_json::Value::Array(out).to_string())
            }
            ("POST", "/api/parse-yaml") => {
                // YAML text -> JSON (```base code blocks are parsed here so the browser needs no YAML library).
                match serde_yaml::from_str::<serde_yaml::Value>(&body) {
                    Ok(y) => json_response(200, &serde_json::to_value(&y).map(|j| j.to_string()).unwrap_or_else(|_| "null".into())),
                    Err(e) => json_response(400, &serde_json::json!({ "error": format!("Invalid YAML: {e}") }).to_string()),
                }
            }
            ("POST", "/api/reveal") => {
                // Open a vault file in its default app, or show it in Finder / the file manager.
                // The server listens on 127.0.0.1 only, and only vault paths that exist are accepted.
                let rel = query.get("path").cloned().unwrap_or_default();
                let reveal = query.get("reveal").map(|v| v == "1").unwrap_or(false);
                match safe_rel(&rel) {
                    Some(r) if vault_root.join(&r).exists() => {
                        let full = vault_root.join(&r);
                        let status = if cfg!(target_os = "macos") {
                            let mut c = std::process::Command::new("open"); if reveal { c.arg("-R"); } c.arg(&full).status()
                        } else if cfg!(target_os = "windows") {
                            if reveal { std::process::Command::new("explorer").arg(format!("/select,{}", full.display())).status() }
                            else { std::process::Command::new("cmd").args(["/C", "start", ""]).arg(&full).status() }
                        } else {
                            let target = if reveal { full.parent().map(|p| p.to_path_buf()).unwrap_or(full.clone()) } else { full.clone() };
                            std::process::Command::new("xdg-open").arg(target).status()
                        };
                        match status {
                            Ok(s) if s.success() || cfg!(target_os = "windows") => json_response(200, "{\"ok\":true}"),
                            Ok(_) => json_response(500, "{\"error\":\"The system could not open that file\"}"),
                            Err(e) => json_response(500, &serde_json::json!({ "error": e.to_string() }).to_string()),
                        }
                    }
                    _ => json_response(404, "{\"error\":\"No such file in the vault\"}"),
                }
            }
            // ---- Folders: list, create, rename/move (links kept working), delete to .trash ----
            ("GET", "/api/folders") => {
                let mut out: Vec<String> = Vec::new();
                let walker = walkdir::WalkDir::new(&vault_root).min_depth(1).follow_links(false).into_iter()
                    .filter_entry(|e| !e.file_name().to_slash_lossy().starts_with('.'));
                for e in walker.flatten() {
                    if e.file_type().is_dir() { if let Ok(r) = e.path().strip_prefix(&vault_root) { out.push(r.to_slash_lossy().replace('\\', "/")); } }
                }
                out.sort();
                json_response(200, &serde_json::to_string(&out).unwrap())
            }
            ("POST", "/api/folder") => {
                let rel = query.get("path").cloned().unwrap_or_default();
                match safe_rel(rel.trim_end_matches('/')) {
                    Some(r) if r.components().all(|c| !c.as_os_str().to_slash_lossy().starts_with('.')) => {
                        let full = vault_root.join(&r);
                        if full.exists() { json_response(409, "{\"error\":\"A file or folder with that name already exists\"}") }
                        else { match std::fs::create_dir_all(&full) {
                            Ok(()) => json_response(200, &serde_json::json!({ "path": r.to_slash_lossy().replace('\\', "/") }).to_string()),
                            Err(e) => json_response(500, &serde_json::json!({ "error": e.to_string() }).to_string()),
                        } }
                    }
                    _ => json_response(400, "{\"error\":\"Invalid folder name\"}"),
                }
            }
            ("POST", "/api/rename-folder") => {
                let from = query.get("from").cloned().unwrap_or_default();
                let to = query.get("to").cloned().unwrap_or_default();
                match (safe_rel(from.trim_end_matches('/')), safe_rel(to.trim_end_matches('/'))) {
                    (Some(f), Some(t)) if vault_root.join(&f).is_dir() => {
                        if t.starts_with(&f) { json_response(400, "{\"error\":\"A folder cannot be moved into itself\"}") }
                        else if vault_root.join(&t).exists() { json_response(409, "{\"error\":\"A file or folder with that name already exists\"}") }
                        else {
                            let mut v = vault.lock().unwrap();
                            match move_folder(&mut v, &vault_root, &f, &t) {
                                Ok(n) => json_response(200, &serde_json::json!({ "path": t.to_slash_lossy().replace('\\', "/"), "moved": n }).to_string()),
                                Err(e) => json_response(500, &serde_json::json!({ "error": e.to_string() }).to_string()),
                            }
                        }
                    }
                    _ => json_response(400, "{\"error\":\"Invalid folder\"}"),
                }
            }
            ("DELETE", "/api/folder") => {
                let rel = query.get("path").cloned().unwrap_or_default();
                match safe_rel(rel.trim_end_matches('/')) {
                    Some(r) if vault_root.join(&r).is_dir() => {
                        let mut v = vault.lock().unwrap();
                        let notes: Vec<PathBuf> = v.get_markdown_files().into_iter().filter(|p| p.starts_with(&r)).collect();
                        let trash = vault_root.join(".trash");
                        let _ = std::fs::create_dir_all(&trash);
                        let name = r.file_name().map(|n| n.to_slash_lossy().to_string()).unwrap_or_else(|| "folder".into());
                        let mut dest = trash.join(&name); let mut n = 1;
                        while dest.exists() { dest = trash.join(format!("{name} {n}")); n += 1; }
                        match std::fs::rename(vault_root.join(&r), &dest) {
                            Ok(()) => {
                                for p in &notes { v.metadata.delete_path(p); v.adapter.invalidate_cache(p); }
                                json_response(200, &serde_json::json!({ "ok": true, "notes": notes.len() }).to_string())
                            }
                            Err(e) => json_response(500, &serde_json::json!({ "error": e.to_string() }).to_string()),
                        }
                    }
                    _ => json_response(404, "{\"error\":\"No such folder\"}"),
                }
            }
            ("GET", "/api/bases") => json_response(200, &serde_json::to_string(&list_files_with_ext(&vault_root, "base")).unwrap()),
            ("GET", "/api/sketches") => json_response(200, &serde_json::to_string(&list_files_with_ext(&vault_root, "sketch")).unwrap()),
            ("GET", "/api/sketch") | ("PUT", "/api/sketch") | ("POST", "/api/sketch") => {
                // A sketch is a JSON file of shapes. POST creates (never overwrites: "Name 1.sketch"),
                // PUT saves, and POST with export=svg writes the drawing as "<name>.svg" beside it.
                let rel = query.get("path").cloned().unwrap_or_default();
                match safe_rel(&rel) {
                    Some(r) if r.extension().and_then(|e| e.to_str()) == Some("sketch") => {
                        let full = vault_root.join(&r);
                        if method == "GET" {
                            match std::fs::read_to_string(&full) {
                                Ok(text) => {
                                    let data = serde_json::from_str::<serde_json::Value>(&text).ok().filter(|j| j.is_object());
                                    json_response(200, &serde_json::json!({ "path": rel, "data": data, "raw": if data_is_none(&text) { text.clone() } else { String::new() } }).to_string())
                                }
                                Err(_) => json_response(404, "{\"error\":\"Sketch not found\"}"),
                            }
                        } else if method == "POST" && query.get("export").map(|e| e == "svg").unwrap_or(false) {
                            let svg = body.trim_start();
                            if !svg.starts_with("<svg") || body.len() > 20_000_000 {
                                json_response(400, "{\"error\":\"Not an SVG drawing\"}")
                            } else if !full.exists() {
                                json_response(404, "{\"error\":\"Sketch not found\"}")
                            } else {
                                let out = r.with_extension("svg");
                                match std::fs::write(vault_root.join(&out), svg) {
                                    Ok(()) => json_response(200, &serde_json::json!({ "ok": true, "path": out.to_slash_lossy().replace('\\', "/") }).to_string()),
                                    Err(e) => json_response(500, &serde_json::json!({ "error": e.to_string() }).to_string()),
                                }
                            }
                        } else {
                            let json: Result<serde_json::Value, _> = if body.trim().is_empty() { Ok(serde_json::json!({ "type": "rust-vault-sketch", "version": 1, "elements": [] })) } else { serde_json::from_str(&body) };
                            match json {
                                Ok(j) if j.is_object() && j.get("elements").map(|e| e.is_array()).unwrap_or(false) => {
                                    let text = serde_json::to_string_pretty(&j).unwrap_or_default();
                                    let mut target = full.clone();
                                    let mut rel_out = r.clone();
                                    if method == "POST" {
                                        let stem = r.file_stem().map(|s| s.to_slash_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
                                        let mut n = 1;
                                        while target.exists() { rel_out = r.with_file_name(format!("{stem} {n}.sketch")); target = vault_root.join(&rel_out); n += 1; }
                                    }
                                    if method == "PUT" && !target.exists() {
                                        json_response(404, "{\"error\":\"Sketch not found\"}")
                                    } else {
                                        if let Some(parent) = target.parent() { let _ = std::fs::create_dir_all(parent); }
                                        let tmp = target.with_extension("sketch.tmp");
                                        match std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &target)) {
                                            Ok(()) => json_response(200, &serde_json::json!({ "ok": true, "path": rel_out.to_slash_lossy().replace('\\', "/") }).to_string()),
                                            Err(e) => json_response(500, &serde_json::json!({ "error": e.to_string() }).to_string()),
                                        }
                                    }
                                }
                                _ => json_response(400, "{\"error\":\"A sketch is a JSON object with an elements list\"}"),
                            }
                        }
                    }
                    _ => json_response(400, "{\"error\":\"Not a .sketch path\"}"),
                }
            }
            ("GET", "/api/base") | ("PUT", "/api/base") | ("POST", "/api/base") => {
                let rel = query.get("path").cloned().unwrap_or_default();
                match safe_rel(&rel) {
                    Some(r) if r.extension().and_then(|e| e.to_str()) == Some("base") => {
                        let full = vault_root.join(&r);
                        if method == "GET" {
                            match std::fs::read_to_string(&full) {
                                Ok(text) => match serde_yaml::from_str::<serde_yaml::Value>(&text) {
                                    Ok(y) => {
                                        let data = serde_json::to_value(&y).ok().filter(|j| j.is_object()).unwrap_or_else(|| serde_json::json!({}));
                                        json_response(200, &serde_json::json!({ "path": rel, "data": data }).to_string())
                                    }
                                    Err(e) => json_response(200, &serde_json::json!({ "path": rel, "data": null, "error": e.to_string(), "raw": text }).to_string()),
                                },
                                Err(_) => json_response(404, "{\"error\":\"Base not found\"}"),
                            }
                        } else {
                            let json: Result<serde_json::Value, _> = if body.trim().is_empty() { Ok(serde_json::json!({ "views": [{ "type": "table", "name": "Table" }] })) } else { serde_json::from_str(&body) };
                            match json {
                                Ok(j) if j.is_object() => {
                                    let yaml = serde_yaml::to_string(&j).unwrap_or_default();
                                    let mut target = full.clone();
                                    let mut rel_out = r.clone();
                                    if method == "POST" {
                                        let stem = r.file_stem().map(|s| s.to_slash_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
                                        let mut n = 1;
                                        while target.exists() { rel_out = r.with_file_name(format!("{stem} {n}.base")); target = vault_root.join(&rel_out); n += 1; }
                                    }
                                    if method == "PUT" && !target.exists() {
                                        json_response(404, "{\"error\":\"Base not found\"}")
                                    } else {
                                        if let Some(parent) = target.parent() { let _ = std::fs::create_dir_all(parent); }
                                        let tmp = target.with_extension("base.tmp");
                                        match std::fs::write(&tmp, &yaml).and_then(|_| std::fs::rename(&tmp, &target)) {
                                            Ok(()) => json_response(200, &serde_json::json!({ "ok": true, "path": rel_out.to_slash_lossy().replace('\\', "/") }).to_string()),
                                            Err(e) => json_response(500, &serde_json::json!({ "error": e.to_string() }).to_string()),
                                        }
                                    }
                                }
                                _ => json_response(400, "{\"error\":\"Base must be a JSON object\"}"),
                            }
                        }
                    }
                    _ => json_response(400, "{\"error\":\"Not a .base path\"}"),
                }
            }
            ("POST", "/api/property") => {
                // Set (value) or remove (value: null with "remove": true) one front matter property of a note.
                let rel = query.get("path").cloned().unwrap_or_default();
                let req: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
                let key = req.get("key").and_then(|k| k.as_str()).unwrap_or("").trim().to_string();
                let remove = req.get("remove").and_then(|r| r.as_bool()).unwrap_or(false);
                match safe_rel(&rel) {
                    Some(r) if r.extension().and_then(|e| e.to_str()) == Some("md") && !key.is_empty() => {
                        let mut v = vault.lock().unwrap();
                        match std::fs::read_to_string(vault_root.join(&r)) {
                            Ok(content) => {
                                let fm = crate::frontmatter::parse_frontmatter(&content);
                                let parsed: Option<serde_yaml::Mapping> = match fm.raw_yaml.as_deref() {
                                    None => Some(serde_yaml::Mapping::new()),
                                    Some(y) if y.trim().is_empty() => Some(serde_yaml::Mapping::new()),
                                    Some(y) => serde_yaml::from_str::<serde_yaml::Value>(y).ok().and_then(|v| v.as_mapping().cloned()),
                                };
                                match parsed {
                                    None => json_response(409, "{\"error\":\"This note's properties are not valid YAML; fix them in the editor first.\"}"),
                                    Some(_) => {
                                        // Only the edited property's lines change; every other line keeps its formatting.
                                        let val = req.get("value").cloned().unwrap_or(serde_json::Value::Null);
                                        let yaml_in = fm.raw_yaml.clone().unwrap_or_default();
                                        let new_yaml = set_yaml_property(&yaml_in, &key, if remove { None } else { Some(&val) });
                                        let body_text = if fm.raw_yaml.is_some() { &content[fm.content_start..] } else { content.as_str() };
                                        let new_content = if new_yaml.trim().is_empty() { body_text.to_string() } else {
                                            format!("---\n{}{}---\n{}", new_yaml, if new_yaml.ends_with('\n') { "" } else { "\n" }, body_text)
                                        };
                                        match v.modify_note(&r, &new_content) {
                                            Ok(()) => json_response(200, "{\"ok\":true}"),
                                            Err(e) => json_response(500, &serde_json::json!({ "error": e.to_string() }).to_string()),
                                        }
                                    }
                                }
                            }
                            Err(_) => json_response(404, "{\"error\":\"Note not found\"}"),
                        }
                    }
                    _ => json_response(400, "{\"error\":\"Need a .md path and a property key\"}"),
                }
            }
            ("GET", "/api/vault-info") => {
                let sandbox = vault_root == sandbox_root && sandbox_root != main_root;
                let name = if sandbox { "Rust Vault Sandbox".to_string() } else { vault_display_name(&vault_root) };
                json_response(200, &serde_json::json!({"name": name, "path": vault_root.display().to_string(), "version": env!("CARGO_PKG_VERSION"), "build": build_id,
                    "sandbox": sandbox, "mainName": vault_display_name(&main_root), "mainPath": main_root.display().to_string(),
                    "repository": env!("CARGO_PKG_REPOSITORY"), "homepage": env!("CARGO_PKG_HOMEPAGE"), "community": COMMUNITY_URL}).to_string())
            }
            ("POST", "/api/switch-vault") => {
                // to=main | sandbox | folder&dir=<path> | new&dir=<parent>&name=<name>
                let to = query.get("to").cloned().unwrap_or_default();
                let home = dirs::home_dir();
                let expand = |p: &str| -> PathBuf {
                    let p = p.trim();
                    match (p.strip_prefix("~/"), &home) {
                        (Some(rest), Some(h)) => h.join(rest),
                        _ if p == "~" => home.clone().unwrap_or_else(|| PathBuf::from(p)),
                        _ => PathBuf::from(p),
                    }
                };
                // Opening the whole disk or home folder as a vault would index everything in it.
                let too_broad = |d: &std::path::Path| d.parent().is_none() || home.as_deref() == Some(d);
                let target: Result<PathBuf, String> = match to.as_str() {
                    "main" => Ok(main_root.clone()),
                    "sandbox" if sandbox_root != main_root => {
                        let _ = std::fs::remove_dir_all(&sandbox_root);
                        make_sandbox(&sandbox_root).map(|_| sandbox_root.clone()).map_err(|e| e.to_string())
                    }
                    "folder" => {
                        let d = expand(query.get("dir").map(String::as_str).unwrap_or(""));
                        if !d.is_absolute() { Err("Give the folder's full path, for example /Users/you/Notes".into()) }
                        else if !d.is_dir() { Err(format!("There is no folder at {}", d.display())) }
                        else {
                            match d.canonicalize() {
                                Ok(c) if too_broad(&c) => Err(format!("{} is too broad to open as a vault: pick a folder inside it", c.display())),
                                Ok(c) if c.starts_with(&sandbox_root) => Err("That folder is the sandbox: open it from the vault menu".into()),
                                Ok(c) => std::fs::create_dir_all(c.join(crate::config::CONFIG_DIR)).map(|_| c).map_err(|e| e.to_string()),
                                Err(e) => Err(e.to_string()),
                            }
                        }
                    }
                    "new" => {
                        let parent = expand(query.get("dir").map(String::as_str).unwrap_or(""));
                        let name = query.get("name").map(|n| n.trim().to_string()).unwrap_or_default();
                        if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\', '\0']) { Err("Give the vault a plain folder name".into()) }
                        else if !parent.is_absolute() || !parent.is_dir() { Err(format!("There is no folder at {}", parent.display())) }
                        else {
                            let d = parent.join(&name);
                            if d.exists() { Err(format!("{} already exists", d.display())) }
                            else { std::fs::create_dir_all(d.join(crate::config::CONFIG_DIR)).map_err(|e| e.to_string()).and_then(|_| d.canonicalize().map_err(|e| e.to_string())) }
                        }
                    }
                    _ => Err("unknown vault".into()),
                };
                match target {
                    Err(msg) => json_response(400, &serde_json::json!({"error": msg}).to_string()),
                    Ok(t) => match Vault::open(t.clone()) {
                        Ok(nv) => {
                            *vault.lock().unwrap() = nv;
                            let left_sandbox = vault_root == sandbox_root && t != sandbox_root;
                            vault_root = t;
                            if left_sandbox { let _ = std::fs::remove_dir_all(&sandbox_root); }
                            let sandbox = vault_root == sandbox_root;
                            let name = if sandbox { "Rust Vault Sandbox".to_string() } else { vault_display_name(&vault_root) };
                            json_response(200, &serde_json::json!({"ok": true, "path": vault_root.display().to_string(), "name": name, "sandbox": sandbox}).to_string())
                        }
                        Err(e) => {
                            if to == "sandbox" { let _ = std::fs::remove_dir_all(&sandbox_root); }
                            json_response(500, &serde_json::json!({"error": e.to_string()}).to_string())
                        }
                    },
                }
            }
            ("POST", "/api/vault-name") => {
                // Sets the name shown for this vault; the folder keeps its own name.
                let name = query.get("name").map(|n| n.trim().to_string()).unwrap_or_default();
                if vault_root == sandbox_root {
                    json_response(400, r#"{"error":"The sandbox can't be renamed"}"#)
                } else if name.chars().count() > 80 || name.chars().any(char::is_control) {
                    json_response(400, r#"{"error":"Use a shorter name, on one line"}"#)
                } else {
                    let dir = vault_root.join(crate::config::CONFIG_DIR);
                    let res = std::fs::create_dir_all(&dir).and_then(|_| {
                        if name.is_empty() { std::fs::remove_file(dir.join("vault.json")).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) }
                        else { std::fs::write(dir.join("vault.json"), serde_json::json!({"name": name}).to_string()) }
                    });
                    match res {
                        Ok(()) => json_response(200, &serde_json::json!({"ok": true, "name": vault_display_name(&vault_root)}).to_string()),
                        Err(e) => json_response(500, &serde_json::json!({"error": e.to_string()}).to_string()),
                    }
                }
            }
            // ---- Guided git / GitHub sync (Settings → Sync) ----
            ("GET", "/api/git/state") => {
                let mut st = crate::sync::VaultSync::new(vault_root.clone()).state_json();
                let conf: serde_json::Value = std::fs::read_to_string(vault_root.join(crate::config::CONFIG_DIR).join("sync.json")).ok()
                    .and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| serde_json::json!({}));
                st["auto_minutes"] = conf.get("auto_minutes").cloned().unwrap_or(serde_json::json!(0));
                st["sandbox"] = serde_json::json!(vault_root == sandbox_root);
                json_response(200, &st.to_string())
            }
            ("POST", "/api/git/setup") | ("POST", "/api/git/remote") | ("POST", "/api/git/unlink") | ("POST", "/api/git/sync") | ("POST", "/api/git/settings") => {
                let s = crate::sync::VaultSync::new(vault_root.clone());
                let q = |k: &str| query.get(k).cloned().unwrap_or_default();
                let result: Result<String, String> = if vault_root == sandbox_root {
                    Err("The sandbox is a throwaway vault and can't be synced.".into())
                } else {
                    match clean_path {
                        "/api/git/setup" => s.setup(&q("name"), &q("email")).map_err(|e| e.to_string()),
                        "/api/git/remote" => s.set_remote(&q("url")).map_err(|e| e.to_string()),
                        "/api/git/unlink" => s.remove_remote().map_err(|e| e.to_string()),
                        "/api/git/sync" => s.sync_now().map_err(|e| e.to_string()),
                        _ => {
                            let mins: u64 = q("auto_minutes").parse().unwrap_or(0);
                            if ![0, 5, 15, 30, 60].contains(&mins) { Err("Choose off, 5, 15, 30 or 60 minutes.".into()) } else {
                                let dir = vault_root.join(crate::config::CONFIG_DIR);
                                std::fs::create_dir_all(&dir)
                                    .and_then(|_| std::fs::write(dir.join("sync.json"), serde_json::json!({ "auto_minutes": mins }).to_string()))
                                    .map(|_| if mins == 0 { "Automatic sync is off.".to_string() } else { format!("Syncing every {mins} minutes while Rust Vault is open.") })
                                    .map_err(|e| e.to_string())
                            }
                        }
                    }
                };
                // Errors from git carry its own wording after ours; strip the crate's prefix.
                match result {
                    Ok(msg) => json_response(200, &serde_json::json!({ "ok": true, "message": msg }).to_string()),
                    Err(e) => json_response(400, &serde_json::json!({ "error": e.trim_start_matches("Error: ").trim_start_matches("error: ") }).to_string()),
                }
            }
            ("GET", "/api/sync-status") => {
                // Local-only: never fetches from a remote.
                let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&vault_root).args(args).output().ok()
                    .filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).to_string());
                let is_git = vault_root.join(".git").exists();
                let (branch, remote, changes) = if is_git {
                    (git(&["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_default().trim().to_string(),
                     git(&["remote"]).map(|s| !s.trim().is_empty()).unwrap_or(false),
                     git(&["status", "--porcelain"]).map(|s| s.lines().filter(|l| !l.is_empty()).count()).unwrap_or(0))
                } else { (String::new(), false, 0) };
                json_response(200, &serde_json::json!({"git": is_git, "branch": branch, "remote": remote, "changes": changes}).to_string())
            }
            ("GET", "/api/templates") => {
                let v = vault.lock().unwrap();
                let folder = query.get("folder").filter(|f| !f.is_empty()).cloned().unwrap_or_else(|| v.config.templates_folder.clone());
                let mut list = crate::templates::list_templates(&vault_root, &folder);
                list.sort();
                json_response(200, &serde_json::json!({"folder": folder, "templates": list}).to_string())
            }
            ("GET", "/api/template") => {
                let name = query.get("name").cloned().unwrap_or_default();
                let title = query.get("title").cloned().unwrap_or_default();
                let v = vault.lock().unwrap();
                if safe_rel(&name).is_none() || name.contains('/') {
                    json_response(400, "{\"error\":\"invalid template name\"}")
                } else {
                    let folder = query.get("folder").filter(|f| !f.is_empty()).cloned().unwrap_or_else(|| v.config.templates_folder.clone());
                    match crate::templates::load_template(&vault_root, &folder, &name) {
                        Ok(t) => json_response(200, &serde_json::json!({
                            "content": crate::templates::expand_template(&t, &title)
                        }).to_string()),
                        Err(e) => json_response(404, &serde_json::json!({"error": e.to_string()}).to_string()),
                    }
                }
            }
            ("GET", "/api/random") => {
                let v = vault.lock().unwrap();
                match v.random_note() {
                    Some(p) => json_response(200, &serde_json::json!({"path": p.to_slash_lossy()}).to_string()),
                    None => json_response(404, "{\"error\":\"vault is empty\"}"),
                }
            }
            ("GET", "/api/daily-config") => {
                let v = vault.lock().unwrap();
                json_response(200, &serde_json::json!({
                    "folder": v.config.daily_notes_folder,
                    "template": v.config.daily_notes_template,
                }).to_string())
            }
            ("POST", "/api/merge") => {
                let source = query.get("source").cloned().unwrap_or_default();
                let target = query.get("target").cloned().unwrap_or_default();
                let mut v = vault.lock().unwrap();
                if source.is_empty() || target.is_empty() || source == target {
                    json_response(400, "{\"error\":\"choose two different notes\"}")
                } else {
                    match v.merge_notes(&PathBuf::from(&source), &PathBuf::from(&target)) {
                        Ok(()) => json_response(200, &serde_json::json!({"path": target}).to_string()),
                        Err(e) => json_response(500, &serde_json::json!({"error": e.to_string()}).to_string()),
                    }
                }
            }
            ("POST", "/api/split") => {
                let source = query.get("source").cloned().unwrap_or_default();
                let heading = query.get("heading").cloned().unwrap_or_default();
                let mut v = vault.lock().unwrap();
                match v.split_note(&PathBuf::from(&source), &heading) {
                    Ok(p) => json_response(200, &serde_json::json!({"path": p.to_slash_lossy()}).to_string()),
                    Err(e) => json_response(400, &serde_json::json!({"error": e.to_string()}).to_string()),
                }
            }
            // ---- Core plugins: Footnotes view, Slides, Format converter, Workspaces,
            // Unique note creator, Audio recorder ----
            ("POST", "/api/footnotes") => json_response(200, &serde_json::to_string(&crate::footnotes::list(&body)).unwrap()),
            ("GET", "/api/slides") => {
                let file_path = query.get("path").cloned().unwrap_or_default();
                let mut v = vault.lock().unwrap();
                match v.read_note(&PathBuf::from(&file_path)) {
                    Ok(content) => json_response(200, &serde_json::json!({"slides": crate::slides::render(&content)}).to_string()),
                    Err(e) => json_response(404, &serde_json::json!({"error": e.to_string()}).to_string()),
                }
            }
            ("GET", "/api/convert/rules") => {
                let rules: Vec<serde_json::Value> = crate::convert::RULES.iter()
                    .map(|r| serde_json::json!({"id": r.id, "label": r.label, "example": r.example})).collect();
                json_response(200, &serde_json::Value::Array(rules).to_string())
            }
            ("POST", "/api/convert") => {
                let rules = crate::convert::parse_rules(query.get("rules").map(String::as_str).unwrap_or(""));
                let apply = query.get("apply").is_some_and(|a| a == "1");
                let only = query.get("path").filter(|p| !p.is_empty()).cloned();
                if query.get("rules").is_some_and(|r| !r.trim().is_empty()) && rules.is_empty() {
                    json_response(400, "{\"error\":\"no known conversion rules were chosen\"}")
                } else {
                    let mut v = vault.lock().unwrap();
                    match crate::convert::convert_vault(&mut v, &rules, only.as_deref(), apply) {
                        Ok(files) => {
                            let total: usize = files.iter().map(|f| f.changes).sum();
                            json_response(200, &serde_json::json!({"files": files, "total": total, "applied": apply}).to_string())
                        }
                        Err(e) => json_response(500, &serde_json::json!({"error": e.to_string()}).to_string()),
                    }
                }
            }
            ("GET", "/api/workspaces") => json_response(200, &crate::workspaces::load(&vault_root).to_string()),
            ("POST", "/api/workspaces") | ("DELETE", "/api/workspaces") | ("POST", "/api/workspaces/rename") | ("POST", "/api/workspaces/active") => {
                let q = |k: &str| query.get(k).cloned().unwrap_or_default();
                let r = match (method.as_str(), clean_path) {
                    ("POST", "/api/workspaces") => crate::workspaces::save(&vault_root, &q("name"), &body),
                    ("DELETE", _) => crate::workspaces::delete(&vault_root, &q("name")),
                    (_, "/api/workspaces/rename") => crate::workspaces::rename(&vault_root, &q("old"), &q("new")),
                    _ => crate::workspaces::set_active(&vault_root, &q("name")),
                };
                match r {
                    Ok(v) => json_response(200, &v.to_string()),
                    Err(e) => json_response(400, &serde_json::json!({"error": e}).to_string()),
                }
            }
            ("POST", "/api/unique-note") => {
                let folder = query.get("folder").map(|f| f.trim_matches('/').to_string()).unwrap_or_default();
                match crate::unique::LocalTime::parse(query.get("t").map(String::as_str).unwrap_or("")) {
                    None => json_response(400, "{\"error\":\"invalid time\"}"),
                    Some(t) => {
                        let name = crate::unique::file_name(query.get("format").map(String::as_str).unwrap_or(""), &t);
                        let rel = if folder.is_empty() { format!("{name}.md") } else { format!("{folder}/{name}.md") };
                        match safe_rel(&rel) {
                            None => json_response(400, "{\"error\":\"invalid path\"}"),
                            Some(p) => {
                                if !folder.is_empty() { let _ = std::fs::create_dir_all(vault_root.join(&folder)); }
                                let mut v = vault.lock().unwrap();
                                match v.create_note(&p, &body) {
                                    Ok(actual) => json_response(200, &serde_json::json!({"path": actual.to_slash_lossy()}).to_string()),
                                    Err(e) => json_response(500, &serde_json::json!({"error": e.to_string()}).to_string()),
                                }
                            }
                        }
                    }
                }
            }
            ("POST", "/api/attachment") => {
                let rel = query.get("path").cloned().unwrap_or_default();
                match crate::unique::save_attachment(&vault_root, &rel, &req.body_bytes) {
                    Ok(p) => json_response(200, &serde_json::json!({"path": p}).to_string()),
                    Err(e) => json_response(400, &serde_json::json!({"error": e}).to_string()),
                }
            }
            ("GET", p) if p.starts_with("/vault/") => {
                let rel = p.trim_start_matches("/vault/");
                let file_path = match safe_rel(rel) {
                    Some(r) => vault_root.join(r),
                    None => vault_root.join("\u{0}invalid"),
                };
                if file_path.is_file() {
                    if let Ok(bytes) = std::fs::read(&file_path) {
                        let mime = match file_path.extension().and_then(|e| e.to_str()) {
                            Some("png") => "image/png",
                            Some("jpg" | "jpeg") => "image/jpeg",
                            Some("gif") => "image/gif",
                            Some("svg") => "image/svg+xml",
                            Some("webp") => "image/webp",
                            Some("pdf") => "application/pdf",
                            Some("mp3") => "audio/mpeg",
                            Some("mp4") => "video/mp4",
                            Some("wav") => "audio/wav",
                            Some("webm") => "audio/webm",
                            Some("ogg") => "audio/ogg",
                            Some("m4a") => "audio/mp4",
                            Some("flac") => "audio/flac",
                            Some("mov") => "video/quicktime",
                            _ => "application/octet-stream",
                        };
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\r\n",
                            bytes.len()
                        );
                        let mut resp = header.into_bytes();
                        resp.extend_from_slice(&bytes);
                        let _ = stream.write_all(&resp);
                        continue;
                    }
                }
                let body = b"404 Not Found";
                format!("HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\n\r\n{}", body.len(), std::str::from_utf8(body).unwrap())
            }
            _ => {
                let body = b"404 Not Found";
                format!(
                    "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(), std::str::from_utf8(body).unwrap()
                )
            }
        };

        let _ = stream.write_all(response.as_bytes());
    }
    Ok(())
}

struct HttpRequest {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: String,
    /// The body as sent, for binary uploads (recordings).
    body_bytes: Vec<u8>,
}

const MAX_BODY: usize = 64 * 1024 * 1024;

/// Read one full HTTP request: headers up to the blank line, then exactly
/// Content-Length body bytes. A single read() can return a partial body.

fn read_request(stream: &mut std::net::TcpStream) -> Option<HttpRequest> {
    let mut buf: Vec<u8> = Vec::with_capacity(8192);
    let mut chunk = [0u8; 65536];
    let header_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break i; }
        if buf.len() > 1024 * 1024 { return None; }
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 { return None; }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if len > MAX_BODY { return None; }
    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < len {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 { break; }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    let (raw_path, raw_query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let mut query = HashMap::new();
    for pair in raw_query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        query.insert(urldecode(k, true), urldecode(v, true));
    }
    Some(HttpRequest {
        method,
        path: urldecode(raw_path, false),
        query,
        headers,
        body: String::from_utf8_lossy(&body).to_string(),
        body_bytes: body,
    })
}

/// Percent-decode into bytes first so multi-byte UTF-8 names survive.
fn urldecode(s: &str, plus_is_space: bool) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                match (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                    (Some(h), Some(l)) => { out.push(h * 16 + l); i += 3; }
                    _ => { out.push(b'%'); i += 1; }
                }
            }
            b'+' if plus_is_space => { out.push(b' '); i += 1; }
            c => { out.push(c); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// A vault-relative path with only normal components: no root, no `..`, no drive prefix.
/// Move every file under vault folder `from` to `to`. Notes go through rename_note so links to
/// them are rewritten; other files (bases, canvases, images) get their [[links]] rewritten too.
/// Emptied folders are removed. Returns how many files moved.
fn move_folder(v: &mut crate::vault::Vault, root: &std::path::Path, from: &std::path::Path, to: &std::path::Path) -> anyhow::Result<usize> {
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(root.join(from)).follow_links(false).into_iter().flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.path().strip_prefix(root).ok().map(|p| p.to_path_buf()))
        .collect();
    files.sort();
    std::fs::create_dir_all(root.join(to))?;
    let mut moved = 0;
    let mut others: Vec<(String, String)> = Vec::new();
    for old in &files {
        let rest = old.strip_prefix(from).unwrap_or(old);
        let new = to.join(rest);
        if let Some(parent) = root.join(&new).parent() { std::fs::create_dir_all(parent)?; }
        if old.extension().is_some_and(|e| e == "md") && v.metadata.file_cache.contains_key(old) {
            v.rename_note(old, &new)?;
        } else {
            std::fs::rename(root.join(old), root.join(&new))?;
            // Canvases and the like can be in the index too: move their entry with them.
            if v.metadata.file_cache.contains_key(old) { v.metadata.rename_path(old, &new); }
            v.adapter.invalidate_cache(old);
            others.push((old.to_slash_lossy().replace('\\', "/"), new.to_slash_lossy().replace('\\', "/")));
        }
        moved += 1;
    }
    if !others.is_empty() {
        for note in v.get_markdown_files() {
            let Ok(mut content) = v.read_note(&note) else { continue };
            let mut changed = false;
            for (o, n) in &others { if let Some(c) = rewrite_file_links(&content, o, n) { content = c; changed = true; } }
            if changed { let _ = v.modify_note(&note, &content); }
        }
    }
    // Empty folders left behind (deepest first), including `from` itself.
    let mut dirs: Vec<PathBuf> = walkdir::WalkDir::new(root.join(from)).follow_links(false).into_iter().flatten()
        .filter(|e| e.file_type().is_dir()).map(|e| e.path().to_path_buf()).collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        let rel = d.strip_prefix(root.join(from)).map(|r| r.to_path_buf()).unwrap_or_default();
        let _ = std::fs::create_dir_all(root.join(to).join(&rel)); // keep empty subfolders
        let _ = std::fs::remove_dir(&d);
    }
    Ok(moved)
}

/// Rewrite wikilinks (and embeds) that point at the vault file `from` so they point at `to`.
/// A link written with a folder ("[[books/X.base]]") gets the new full path; a bare name
/// ("[[X.base]]") gets the new file name. Headings and aliases ("#View", "|label") are kept.
/// Returns None when nothing changed.
fn rewrite_file_links(content: &str, from: &str, to: &str) -> Option<String> {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"(!?)\[\[([^\[\]|#\n]+)((?:#[^\[\]|\n]*)?(?:\|[^\[\]\n]*)?)\]\]").unwrap()
    });
    let name = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    let (from_l, from_name_l) = (from.to_lowercase(), name(from).to_lowercase());
    let mut changed = false;
    let out = RE.replace_all(content, |c: &regex::Captures| {
        let target = c[2].trim();
        let t_l = target.to_lowercase();
        // A link written with a folder gets the new full path; a short link stays short.
        let new_target = if target.contains('/') { if t_l == from_l { Some(to.to_string()) } else { None } }
            else if t_l == from_name_l { Some(name(to)) }
            else { None };
        match new_target {
            Some(nt) if nt != target => { changed = true; format!("{}[[{}{}]]", &c[1], nt, &c[3]) }
            Some(_) => c[0].to_string(),
            None => c[0].to_string(),
        }
    });
    if changed { Some(out.into_owned()) } else { None }
}

/// Set (Some) or remove (None) one top-level property in front matter YAML, leaving every
/// other line exactly as written. Lists are written as indented "  - item" lines.
fn set_yaml_property(yaml: &str, key: &str, value: Option<&serde_json::Value>) -> String {
    let lines: Vec<&str> = yaml.lines().collect();
    let top_key = |l: &str| -> Option<String> {
        if l.is_empty() || l.starts_with(|c: char| c.is_whitespace() || c == '-' || c == '#') { return None; }
        let (k, _) = l.split_once(':')?;
        Some(k.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
    };
    let mut start = None;
    for (i, l) in lines.iter().enumerate() { if top_key(l).as_deref() == Some(key) { start = Some(i); break; } }
    let block_end = |s: usize| {
        let mut e = s + 1;
        while e < lines.len() && (lines[e].is_empty() || lines[e].starts_with(|c: char| c.is_whitespace()) || lines[e].starts_with("- ") || lines[e] == "-") { e += 1; }
        e
    };
    let rendered: Vec<String> = match value {
        None => Vec::new(),
        Some(v) => {
            let mut m = serde_yaml::Mapping::new();
            m.insert(serde_yaml::Value::String(key.to_string()), serde_yaml::to_value(v).unwrap_or(serde_yaml::Value::Null));
            serde_yaml::to_string(&serde_yaml::Value::Mapping(m)).unwrap_or_default().lines()
                .map(|l| if l.starts_with("- ") || l == "-" { format!("  {l}") } else { l.to_string() })
                // An empty value is written as "key:" the standard way to leave a property cleared.
                .map(|l| if l.ends_with(": null") { l[..l.len() - 5].to_string() } else { l })
                .collect()
        }
    };
    let mut out: Vec<String> = Vec::new();
    match start {
        Some(s) => {
            let e = block_end(s);
            // Keep blank lines that trail the old block.
            let mut keep_from = e;
            while keep_from > s + 1 && lines[keep_from - 1].is_empty() { keep_from -= 1; }
            out.extend(lines[..s].iter().map(|l| l.to_string()));
            out.extend(rendered);
            out.extend(lines[keep_from..].iter().map(|l| l.to_string()));
        }
        None => {
            out.extend(lines.iter().map(|l| l.to_string()));
            while out.last().map(|l| l.trim().is_empty()).unwrap_or(false) { out.pop(); }
            out.extend(rendered);
        }
    }
    let mut t = out.join("\n");
    if !t.is_empty() { t.push('\n'); }
    t
}

/// Vault-relative paths of all files with this extension; dot-folders (.rust-vault, .trash) are skipped.
/// True when a sketch file is not a JSON object (shown raw so nothing is silently lost).
fn data_is_none(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text).ok().filter(|j| j.is_object()).is_none()
}

fn list_files_with_ext(root: &std::path::Path, ext: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let walker = walkdir::WalkDir::new(root).follow_links(false).into_iter()
        .filter_entry(|e| e.depth() == 0 || !e.file_name().to_slash_lossy().starts_with('.'));
    for entry in walker.flatten() {
        let p = entry.path();
        if entry.file_type().is_file() && p.extension().and_then(|e| e.to_str()) == Some(ext) {
            if let Ok(rel) = p.strip_prefix(root) { out.push(rel.to_slash_lossy().replace('\\', "/")); }
        }
    }
    out.sort();
    out
}

/// Writes the sandbox vault's starter notes into `dir`.
/// The name shown for a vault: the "name" in <vault>/.rust-vault/vault.json if set, else the folder's name.
fn vault_display_name(root: &std::path::Path) -> String {
    let custom = std::fs::read_to_string(root.join(crate::config::CONFIG_DIR).join("vault.json")).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(|n| n.trim().to_string()))
        .filter(|n| !n.is_empty());
    custom.unwrap_or_else(|| root.file_name().map(|n| n.to_slash_lossy().to_string()).unwrap_or_else(|| "Vault".into()))
}

fn make_sandbox(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir.join("Guides"))?;
    std::fs::create_dir_all(dir.join(crate::config::CONFIG_DIR))?;
    let notes: [(&str, &str); 4] = [
        ("Start here.md", "# Start here\n\nWelcome to the sandbox, a scratch vault for trying Rust Vault without touching your own notes.\n\n> [!warning] Nothing here is kept\n> This vault lives in a temporary folder. It is deleted when you leave the sandbox, so don't take real notes here.\n\n## Things to try\n- Follow a link: [[Formatting]] or [[Links and graph]].\n- Type `[[` to link to another note.\n- Press ⌘P for the command palette, or ⌘O to jump to a file.\n- Open a new tab and create a base or a canvas.\n- Drag a tab onto the other pane, or into a note to link it.\n\n## Leaving\nUse **Exit sandbox** in the banner, or pick your own vault in the vault switcher at the bottom of the left sidebar.\n"),
        ("Guides/Formatting.md", "---\ntags: [sandbox, guide]\nstatus: draft\n---\n# Formatting\n\nText can be **bold**, *italic*, ==highlighted== or ~~struck out~~, with `inline code`.\n\n## Lists\n- A bullet\n  - A nested bullet\n1. A numbered item\n- [ ] A task to tick\n- [x] A finished task\n\n## Callouts\n> [!tip] Callouts\n> Start a quote with `[!tip]`, `[!note]` or `[!warning]`.\n\n## Code\n```rust\nfn main() {\n    println!(\"hello, sandbox\");\n}\n```\n\n## Tables\n| Key | Action |\n| --- | --- |\n| ⌘O | Go to file |\n| ⌘P | Command palette |\n\nBack to [[Start here]].\n"),
        ("Guides/Links and graph.md", "# Links and graph\n\nEvery `[[link]]` becomes an edge in the graph. This note links to [[Start here]] and [[Formatting]], so all three show up as backlinks in the right sidebar.\n\nA link to a note that doesn't exist yet, like [[An idea for later]], creates the note when you click it.\n\nTags such as #sandbox group notes too.\n"),
        ("Daily note.md", "# Daily note\n\n- Tried the sandbox #sandbox\n- See [[Links and graph]]\n"),
    ];
    for (name, body) in notes { std::fs::write(dir.join(name), body)?; }
    Ok(())
}

fn safe_rel(p: &str) -> Option<PathBuf> {
    use std::path::Component;
    if p.is_empty() || p.contains('\0') { return None; }
    let path = PathBuf::from(p);
    if path.components().all(|c| matches!(c, Component::Normal(_))) { Some(path) } else { None }
}

fn json_response(status: u16, body: &str) -> String {
    let reason = match status { 200 => "OK", 400 => "Bad Request", 403 => "Forbidden", 404 => "Not Found", 409 => "Conflict", _ => "Error" };
    format!(
        "HTTP/1.1 {status} {reason}\r\n\
        Content-Type: application/json; charset=utf-8\r\n\
        Cache-Control: no-store\r\n\
        Connection: close\r\n\
        Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn html_response(status: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} OK\r\n\
        Content-Type: text/html; charset=utf-8\r\n\
        Cache-Control: no-store\r\n\
        Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

pub fn render_app_page() -> String {
    let html = r##"
<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Rust Vault — Workspace</title>
<script src="https://cdn.tailwindcss.com?plugins=forms,container-queries"></script>
<script>
window.RV_BUILD = '__RV_BUILD__';
(function () {
  // Show startup/runtime code errors on screen instead of failing silently.
  function show(msg) {
    try {
      var d = document.getElementById('rv-err-banner');
      if (!d) {
        d = document.createElement('div'); d.id = 'rv-err-banner'; d.title = 'Click to dismiss';
        d.style.cssText = 'position:fixed;left:50%;bottom:32px;transform:translateX(-50%);z-index:99999;max-width:680px;padding:8px 14px;border-radius:8px;background:#7B0015;color:#fff;font:13px -apple-system,BlinkMacSystemFont,sans-serif;box-shadow:0 6px 20px rgba(0,0,0,.3);cursor:pointer';
        d.onclick = function () { d.remove(); };
        (document.body || document.documentElement).appendChild(d);
      }
      d.textContent = 'rust-vault error: ' + msg + ' (details in the browser console)';
    } catch (_) {}
  }
  // "ResizeObserver loop ..." is a browser notice that layout settled a frame later (embeds and
  // images resizing do this); it is not an error in the page, so it gets no toast.
  window.addEventListener('error', function (e) { if (e.message && !/ResizeObserver loop/.test(e.message)) show(e.message + (e.lineno ? ' (line ' + e.lineno + ')' : '')); });
  // Only code bugs, not failed API requests (those already show their own messages).
  window.addEventListener('unhandledrejection', function (e) { var r = e.reason; if (r instanceof TypeError || r instanceof ReferenceError || r instanceof SyntaxError) show(r.message); });
  window.rvReportError = show;
})();
</script>
<script src="/assets/rv-editor.js"></script>
<script>
globalThis.tailwind = globalThis.tailwind || {};
globalThis.tailwind.config = {
  darkMode: 'class',
  theme: {
    extend: {
      colors: {
        'accent': '#9E1C28',
        'success': '#1F6347',
        'warning': '#B4532A',
        'light-primary': '#7B0015',
        'light-on-primary': '#FFFFFF',
        'light-primary-container': '#9E1C28',
        'light-on-primary-container': '#FFB0AD',
        'light-secondary': '#8B4C56',
        'light-on-secondary': '#FFFFFF',
        'light-secondary-container': '#FEAEB9',
        'light-on-secondary-container': '#7A3E48',
        'light-tertiary': '#00414C',
        'light-on-tertiary': '#FFFFFF',
        'light-tertiary-container': '#005A68',
        'light-on-tertiary-container': '#8CCFDF',
        'light-error': '#BA1A1A',
        'light-on-error': '#FFFFFF',
        'light-error-container': '#FFDAD6',
        'light-on-error-container': '#93000A',
        'light-background': '#FCF9F9',
        'light-on-background': '#1B1B1C',
        'light-surface': '#FCF9F9',
        'light-surface-dim': '#DCD9D9',
        'light-surface-bright': '#FCF9F9',
        'light-surface-container-lowest': '#FFFFFF',
        'light-surface-container-low': '#F6F3F3',
        'light-surface-container': '#F0EDED',
        'light-surface-container-high': '#EAE7E7',
        'light-surface-container-highest': '#E4E2E2',
        'light-on-surface': '#1B1B1C',
        'light-surface-variant': '#FEDAD8',
        'light-on-surface-variant': '#594140',
        'light-outline': '#8D706F',
        'light-outline-variant': '#E1BFBD',
        'light-inverse-surface': '#303031',
        'light-inverse-on-surface': '#F3F0F0',
        'light-inverse-primary': '#FFB3B1',
        'dark-primary': '#FFB3B1',
        'dark-on-primary': '#680011',
        'dark-primary-container': '#9E1C28',
        'dark-on-primary-container': '#FFB0AD',
        'dark-secondary': '#FFB2BC',
        'dark-on-secondary': '#531F29',
        'dark-secondary-container': '#6F353F',
        'dark-on-secondary-container': '#EEA0AB',
        'dark-tertiary': '#8ED1E1',
        'dark-on-tertiary': '#00363F',
        'dark-tertiary-container': '#005A68',
        'dark-on-tertiary-container': '#8CCFDF',
        'dark-error': '#FFB4AB',
        'dark-on-error': '#690005',
        'dark-error-container': '#93000A',
        'dark-on-error-container': '#FFDAD6',
        'dark-background': '#131314',
        'dark-on-background': '#E4E2E2',
        'dark-surface': '#131314',
        'dark-surface-dim': '#131314',
        'dark-surface-bright': '#393939',
        'dark-surface-container-lowest': '#0E0E0F',
        'dark-surface-container-low': '#1B1B1C',
        'dark-surface-container': '#1F2020',
        'dark-surface-container-high': '#2A2A2A',
        'dark-surface-container-highest': '#353535',
        'dark-on-surface': '#E4E2E2',
        'dark-surface-variant': '#594140',
        'dark-on-surface-variant': '#E1BFBD',
        'dark-outline': '#A88988',
        'dark-outline-variant': '#594140',
        'dark-inverse-surface': '#E4E2E2',
        'dark-inverse-on-surface': '#303031',
        'dark-inverse-primary': '#B12B34',
      },
      borderRadius: { 'sm': '2px', 'DEFAULT': '4px', 'md': '6px', 'lg': '8px', 'full': '9999px' },
      spacing: {
        'gutter-2xs': '2px', 'gutter-xs': '4px', 'gutter-sm': '8px', 'gutter-md': '12px',
        'gutter-lg': '16px', 'gutter-xl': '24px', 'gutter-2xl': '32px', 'section': '48px', 'page-margin': '32px',
      },
      fontFamily: {
        'display': ['"Space Grotesk"', 'sans-serif'],
        'headline': ['"Space Grotesk"', 'sans-serif'],
        'body': ['"Newsreader"', 'sans-serif'],
        'label': ['"Space Grotesk"', 'sans-serif'],
        'mono': ['"Space Mono"', 'monospace'],
      },
      fontSize: {
        'display-lg': ['36px', { lineHeight: '44px', letterSpacing: '-0.5px', fontWeight: '700' }],
        'display-lg-mobile': ['28px', { lineHeight: '34px', letterSpacing: '-0.25px', fontWeight: '700' }],
        'headline-lg': ['28px', { lineHeight: '34px', letterSpacing: '-0.25px', fontWeight: '600' }],
        'headline-md': ['20px', { lineHeight: '28px', letterSpacing: '-0.15px', fontWeight: '600' }],
        'headline-sm': ['16px', { lineHeight: '22px', letterSpacing: '0px', fontWeight: '600' }],
        'body-lg': ['18px', { lineHeight: '28px', letterSpacing: '0px', fontWeight: '400' }],
        'body-md': ['16px', { lineHeight: '24px', letterSpacing: '0px', fontWeight: '400' }],
        'body-sm': ['13px', { lineHeight: '18px', letterSpacing: '0px', fontWeight: '400' }],
        'label-lg': ['14px', { lineHeight: '20px', letterSpacing: '0px', fontWeight: '500' }],
        'label-md': ['12px', { lineHeight: '16px', letterSpacing: '0.1px', fontWeight: '500' }],
        'label-sm': ['11px', { lineHeight: '14px', letterSpacing: '0.4px', fontWeight: '600' }],
        'mono-md': ['13px', { lineHeight: '20px', letterSpacing: '0px', fontWeight: '400' }],
        'mono-sm': ['11px', { lineHeight: '16px', letterSpacing: '0px', fontWeight: '400' }],
      },
    },
  },
};
</script>
<style>
.material-symbols-outlined{display:inline-block;width:1em;height:1em;line-height:1!important;box-sizing:content-box;overflow:hidden;white-space:nowrap;direction:ltr;vertical-align:middle}
[hidden]{display:none!important}
::-webkit-scrollbar{width:6px;height:6px}
::-webkit-scrollbar-track{background:transparent}
::-webkit-scrollbar-thumb{background:#E1BFBD;border-radius:3px}
.dark ::-webkit-scrollbar-thumb{background:#594140}
#editor-textarea{resize:none;outline:none;tab-size:4;caret-color:#9E1C28}
#editor-textarea::selection{background:rgba(158,28,40,0.15)}
.dark #editor-textarea::selection{background:rgba(255,179,177,0.2)}
.prose-vault h1{font-family:'Space Grotesk';font-size:36px;line-height:44px;letter-spacing:-0.5px;font-weight:700;padding-bottom:12px;margin-bottom:16px}
.prose-vault h2{font-family:'Space Grotesk';font-size:20px;line-height:28px;font-weight:600;margin-top:28px;margin-bottom:12px;display:flex;align-items:center;gap:8px}
.prose-vault h3{font-family:'Space Grotesk';font-size:16px;line-height:22px;font-weight:600;margin-top:20px;margin-bottom:8px}
.prose-vault p{font-family:'Newsreader',serif;font-size:16px;line-height:24px;margin:8px 0}
.prose-vault a{text-decoration:underline;text-underline-offset:4px}
.prose-vault code{font-family:'Space Mono';font-size:13px;padding:1px 6px;border-radius:4px}
.prose-vault pre{padding:14px 16px;border-radius:8px;overflow-x:auto;margin:12px 0;position:relative}
.prose-vault pre code{background:transparent;border:none;padding:0;font-size:13px;line-height:20px}
.prose-vault blockquote{border-left:3px solid #9E1C28;padding:8px 16px;margin:12px 0;font-style:italic;border-radius:0 8px 8px 0}
.prose-vault ul,.prose-vault ol{padding-left:24px;margin:8px 0}
.prose-vault li{margin:4px 0;font-family:'Newsreader',serif;font-size:16px;line-height:24px}
.prose-vault img{max-width:100%;border-radius:8px;margin:8px 0}
.prose-vault hr{border:none;height:1px;margin:24px 0}
.prose-vault table{border-collapse:collapse;width:100%;margin:12px 0;font-size:14px}
.prose-vault th,.prose-vault td{border:1px solid;padding:8px 12px;text-align:left}
.prose-vault th{font-weight:600;font-size:12px;text-transform:uppercase;letter-spacing:0.5px}
.prose-vault input[type="checkbox"]{pointer-events:none}
.prose-vault .callout{border:1px solid #E1BFBD;border-radius:6px;padding:16px;margin:12px 0}
.dark .prose-vault .callout{border-color:#594140}
.prose-vault .callout-title{display:flex;align-items:center;gap:6px;font-family:'Space Grotesk';font-weight:600;color:#9E1C28;margin-bottom:4px}
.prose-vault .embed-card{border:1px dashed #E1BFBD;border-radius:6px;padding:12px 16px;margin:8px 0 12px}
.dark .prose-vault .embed-card{border-color:#594140}
#graph-canvas{width:100%;height:100%;display:block}
.canvas-grid{background-image:radial-gradient(circle,rgba(141,112,111,0.25) 1px,transparent 1px);background-size:20px 20px}
.dark .canvas-grid{background-image:radial-gradient(circle,rgba(168,137,136,0.2) 1px,transparent 1px)}
@keyframes edgeFlow{to{stroke-dashoffset:-24}}
@keyframes nodePulse{0%,100%{transform:scale(1);opacity:.45}50%{transform:scale(1.35);opacity:.15}}
@media(max-width:768px){
  #desktop-shell{display:none!important}
  #mobile-shell{display:flex!important}
}
@media(min-width:769px){
  #mobile-shell{display:none!important}
  #desktop-shell{display:flex!important}
}
/* ---- Settings window ---- */
.rvs-overlay{--rvs-bg:#fbf9f8;--rvs-nav:#f3efee;--rvs-card:#ffffff;--rvs-line:rgba(0,0,0,.08);--rvs-text:#1f1a1a;--rvs-muted:#6f6464;--rvs-hover:rgba(0,0,0,.05);--rvs-acc:var(--rvs-accent,#7b0015);--rvs-acc-soft:rgba(123,0,21,.10);
  position:fixed;inset:0;z-index:58;background:rgba(0,0,0,.35);align-items:center;justify-content:center;padding:2.5vh 2.5vw}
.dark .rvs-overlay{--rvs-bg:#1e1e1e;--rvs-nav:#262626;--rvs-card:#2a2a2a;--rvs-line:rgba(255,255,255,.08);--rvs-text:#e6e1e1;--rvs-muted:#a39b9b;--rvs-hover:rgba(255,255,255,.06);--rvs-acc:var(--rvs-accent,#ffb3b3);--rvs-acc-soft:rgba(255,179,179,.12)}
.rvs-overlay:not([hidden]){display:flex}
.rvs-window{width:min(1100px,100%);height:min(820px,100%);background:var(--rvs-bg);color:var(--rvs-text);border-radius:12px;box-shadow:0 20px 60px rgba(0,0,0,.35);border:1px solid var(--rvs-line);display:flex;flex-direction:column;overflow:hidden;font-size:14px}
.rvs-titlebar{height:38px;flex:none;display:flex;align-items:center;justify-content:center;position:relative;border-bottom:1px solid var(--rvs-line);background:var(--rvs-nav);color:var(--rvs-muted);font-size:13px}
.rvs-close{position:absolute;left:10px;top:9px;width:20px;height:20px;border-radius:50%;display:flex;align-items:center;justify-content:center;color:var(--rvs-muted)}
.rvs-close:hover{background:var(--rvs-hover);color:var(--rvs-text)}
.rvs-close .material-symbols-outlined{font-size:16px}
.rvs-body{flex:1;display:flex;min-height:0}
.rvs-nav{width:230px;flex:none;background:var(--rvs-nav);border-right:1px solid var(--rvs-line);padding:12px 8px;overflow-y:auto}
.rvs-search{display:flex;align-items:center;gap:6px;background:var(--rvs-card);border:1px solid var(--rvs-line);border-radius:6px;padding:0 8px;height:30px;margin-bottom:10px}
.rvs-search .material-symbols-outlined{font-size:16px;color:var(--rvs-muted)}
.rvs-search input{flex:1;min-width:0;border:0;background:transparent;font-size:13px;color:var(--rvs-text);padding:0;outline:none;box-shadow:none}
.rvs-nav-head{font-size:11.5px;font-weight:600;color:var(--rvs-muted);padding:12px 10px 4px}
.rvs-nav-item{width:100%;display:flex;align-items:center;gap:8px;padding:5px 10px;border-radius:5px;font-size:13.5px;color:var(--rvs-text);text-align:left}
.rvs-nav-item .material-symbols-outlined{font-size:17px;color:var(--rvs-muted)}
.rvs-nav-item:hover{background:var(--rvs-hover)}
.rvs-nav-item.active{background:var(--rvs-acc-soft);color:var(--rvs-acc);font-weight:500}
.rvs-nav-item.active .material-symbols-outlined{color:var(--rvs-acc)}
.rvs-content{flex:1;overflow-y:auto;padding:28px 36px 48px;min-width:0}
.rvs-section{margin-bottom:26px}
.rvs-section-title{font-size:15px;font-weight:600;margin:0 0 8px 2px}
.rvs-card{background:var(--rvs-card);border:1px solid var(--rvs-line);border-radius:10px;overflow:hidden;margin-bottom:12px}
.rvs-pad{padding:16px 18px}
.rvs-row{display:flex;align-items:center;justify-content:space-between;gap:24px;padding:12px 16px;border-top:1px solid var(--rvs-line);min-height:52px}
.rvs-card>.rvs-row:first-child{border-top:0}
.rvs-row-na .rvs-name{color:var(--rvs-muted)}
.rvs-info{min-width:0;flex:1}
.rvs-name{font-size:14px;font-weight:500}
.rvs-desc{font-size:12.5px;color:var(--rvs-muted);margin-top:2px;line-height:1.45}
.rvs-accent{color:var(--rvs-acc)}
.rvs-ctl{flex:none;display:flex;align-items:center;gap:8px}
.rvs-toggle{width:38px;height:22px;border-radius:11px;background:rgba(127,127,127,.35);position:relative;transition:background .15s;flex:none}
.rvs-toggle::after{content:"";position:absolute;top:2px;left:2px;width:18px;height:18px;border-radius:50%;background:#fff;box-shadow:0 1px 2px rgba(0,0,0,.3);transition:transform .15s}
.rvs-toggle.on{background:var(--rvs-acc)}
.dark .rvs-toggle.on{background:#b3263a}
.rvs-toggle.on::after{transform:translateX(16px)}
.rvs-select,.rvs-text{background:var(--rvs-bg);color:var(--rvs-text);border:1px solid var(--rvs-line);border-radius:6px;font-size:13px;padding:4px 28px 4px 10px;height:30px;max-width:260px}
.rvs-text{padding-right:10px;width:220px}
.rvs-select:focus,.rvs-text:focus{outline:2px solid var(--rvs-acc-soft);border-color:var(--rvs-acc);box-shadow:none}
.rvs-slider{display:flex;align-items:center;gap:10px}
.rvs-slider input{width:160px;accent-color:var(--rvs-acc)}
.rvs-slider-val{font-size:12px;color:var(--rvs-muted);min-width:44px;text-align:right;font-variant-numeric:tabular-nums}
.rvs-btns{display:flex;align-items:center;gap:8px}
.rvs-btn{height:30px;padding:0 14px;border-radius:6px;font-size:13px;background:var(--rvs-bg);border:1px solid var(--rvs-line);color:var(--rvs-text);white-space:nowrap}
.rvs-btn:hover{background:var(--rvs-hover)}
.rvs-btn.primary{background:var(--rvs-acc);color:#fff;border-color:transparent}
.dark .rvs-btn.primary{background:#b3263a}
.rvs-btn.warn{color:#c2410c;border-color:rgba(194,65,12,.45)}
.rvs-icon-btn{width:28px;height:28px;border-radius:6px;display:flex;align-items:center;justify-content:center;color:var(--rvs-muted)}
.rvs-icon-btn:hover{background:var(--rvs-hover);color:var(--rvs-text)}
.rvs-icon-btn .material-symbols-outlined{font-size:19px}
.rvs-color{width:34px;height:26px;border:1px solid var(--rvs-line);border-radius:6px;padding:1px;background:transparent}
.rvs-empty{padding:28px 16px;text-align:center;color:var(--rvs-muted);font-size:13px}
.rvs-hk-top{display:flex;align-items:center;gap:8px;margin-bottom:10px}
.rvs-hk-top .rvs-search{flex:1;margin:0}
.rvs-hk-search{margin-bottom:12px}
.rvs-hk-kb{color:var(--rvs-muted)}
.rvs-chips{display:flex;gap:6px;margin-bottom:12px;flex-wrap:wrap}
.rvs-chip{padding:3px 12px;border-radius:14px;font-size:12.5px;border:1px solid var(--rvs-line);background:var(--rvs-card);color:var(--rvs-text)}
.rvs-chip.active{background:var(--rvs-acc-soft);border-color:var(--rvs-acc);color:var(--rvs-acc)}
.rvs-hk-ctl{gap:6px}
.rvs-kbd{display:inline-flex;align-items:center;gap:2px;height:24px;padding:0 4px 0 8px;border-radius:5px;background:var(--rvs-bg);border:1px solid var(--rvs-line);font-size:12px;font-family:ui-monospace,monospace}
.rvs-kbd-default{padding-right:8px;color:var(--rvs-muted)}
.rvs-kbd-wait{padding-right:8px;color:var(--rvs-acc);border-color:var(--rvs-acc)}
.rvs-kbd-x{display:flex;color:var(--rvs-muted)}
.rvs-kbd-x .material-symbols-outlined{font-size:14px}
.rvs-blank{font-size:12px;color:var(--rvs-muted);font-style:italic}
.rvs-row-head{border-bottom:1px solid var(--rvs-line)}
.rvs-grid{display:grid;grid-template-columns:1fr 1fr;gap:16px;margin:18px 0}
.rvs-grid-item{display:flex;gap:10px}
.rvs-grid-item>.material-symbols-outlined{color:var(--rvs-acc)}
.rvs-center{justify-content:center}
.rvs-doc-backlinks{margin-top:3rem;padding-top:1rem;border-top:1px solid rgba(127,127,127,.25);font-size:.9em}
.rvs-doc-bl-head{font-weight:600;margin-bottom:.5rem}
.rvs-doc-bl-head span{color:rgba(127,127,127,.9);font-weight:400;margin-left:.4rem}
.rvs-doc-backlinks button{display:block;padding:2px 0;color:inherit;text-decoration:underline;text-decoration-color:rgba(127,127,127,.4)}
/* ---- Layout: ribbon, explorer bar, view header, menus, mentions ---- */
.rv-ib{width:30px;height:30px;border-radius:6px;display:flex;align-items:center;justify-content:center;color:#6f6464;flex:none}
.dark .rv-ib{color:#a39b9b}
.rv-ib:hover{background:rgba(127,127,127,.14);color:inherit}
.rv-ib:disabled{opacity:.35;pointer-events:none}
.rv-ib .material-symbols-outlined{font-size:19px}
.rv-ribbon{width:44px;flex:none;display:flex;flex-direction:column;justify-content:space-between;align-items:center;padding:8px 0;border-right:1px solid rgba(127,127,127,.18)}
.rv-ribbon-group{display:flex;flex-direction:column;gap:4px;align-items:center}
.rv-explorer-bar{display:flex;justify-content:center;gap:2px;padding:2px 0 8px;margin-bottom:4px;border-bottom:1px solid rgba(127,127,127,.15)}
.rv-view-header{height:38px;flex:none;display:flex;align-items:center;gap:8px;padding:0 10px;border-bottom:1px solid rgba(127,127,127,.15)}
.rv-view-header[hidden]{display:none}
.rv-vh-nav,.rv-vh-actions{display:flex;gap:2px}
.rv-vh-title{flex:1;text-align:center;font-size:13.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;cursor:text}
.rv-vh-title::before{content:attr(data-crumb);opacity:.55}
.rv-menu{position:fixed;z-index:80;min-width:230px;padding:5px;border-radius:8px;background:#fff;border:1px solid rgba(0,0,0,.1);box-shadow:0 10px 30px rgba(0,0,0,.2);font-size:13px;color:#1f1a1a}
.dark .rv-menu{background:#2a2a2a;border-color:rgba(255,255,255,.1);color:#e6e1e1}
.rv-menu-item{width:100%;display:flex;align-items:center;gap:10px;padding:5px 10px;border-radius:5px;text-align:left}
.rv-menu-item:hover{background:rgba(127,127,127,.14)}
.rv-menu-item .material-symbols-outlined{font-size:17px;opacity:.75}
.rv-menu-item.danger{color:#c0262d}
.rv-menu-sep{height:1px;margin:4px 6px;background:rgba(127,127,127,.2)}
.rv-mentions{margin-bottom:10px}
.rv-mentions summary{list-style:none;display:flex;align-items:center;gap:4px;cursor:pointer;font-size:13px;font-weight:500;padding:3px 0}
.rv-mentions summary::-webkit-details-marker{display:none}
.rv-mentions .rv-chev{font-size:16px;transition:transform .12s}
.rv-mentions[open] .rv-chev{transform:rotate(90deg)}
.rv-count{margin-left:auto;font-size:11px;opacity:.6;font-variant-numeric:tabular-nums}
.rv-mention-list{padding:2px 0 0 18px;display:flex;flex-direction:column;gap:1px}
.rv-mention{display:flex;align-items:center;gap:6px;padding:3px 6px;border-radius:4px;font-size:13px;text-align:left}
.rv-mention:hover{background:rgba(127,127,127,.12)}
.rv-mention .material-symbols-outlined{font-size:14px;opacity:.6}
.rv-recovery{display:flex;gap:12px;height:420px}
.rv-rec-list{width:200px;flex:none;overflow-y:auto;display:flex;flex-direction:column;gap:2px;font-size:12.5px}
.rv-rec-list button{text-align:left;padding:5px 8px;border-radius:5px}
.rv-rec-list button:hover{background:rgba(127,127,127,.12)}
.rv-rec-list button.active{background:rgba(123,0,21,.12)}
.rv-rec-view{flex:1;min-width:0;display:flex;flex-direction:column;gap:8px}
.rv-rec-pre{flex:1;overflow:auto;margin:0;padding:10px;border-radius:6px;background:rgba(127,127,127,.08);font:12px/1.5 ui-monospace,monospace;white-space:pre-wrap}
.rv-rec-view .rvs-btns{justify-content:flex-end}
.rv-rec-view .rvs-btn{background:transparent;border:1px solid rgba(127,127,127,.3);color:inherit}
.rv-rec-view .rvs-btn.primary{background:#7b0015;color:#fff}
/* ---- Classic three-column layout ---- */
.rv-classic{--rv-bg1:#ffffff;--rv-bg2:#f6f6f6;--rv-line:#e3e3e3;--rv-text:#222222;--rv-muted:#6b6b6b;--rv-faint:#9a9a9a;--rv-hover:rgba(0,0,0,.05);--rv-active:rgba(0,0,0,.07);--rv-link:#9e1c28;--rv-accent:var(--rvs-accent,#7b0015);
  background:var(--rv-bg1);color:var(--rv-text);font-family:-apple-system,BlinkMacSystemFont,"Inter","Segoe UI",Roboto,"Helvetica Neue",sans-serif}
.dark .rv-classic{--rv-bg1:#1e1e1e;--rv-bg2:#262626;--rv-line:#363636;--rv-text:#dadada;--rv-muted:#a3a3a3;--rv-faint:#6e6e6e;--rv-hover:rgba(255,255,255,.06);--rv-active:rgba(255,255,255,.09);--rv-link:#f0768a;--rv-accent:var(--rvs-accent,#e0566c)}
.rv-classic .rv-top-header{display:none!important}
.rv-gone{display:none!important}
.rv-spacer{flex:1}
.rv-app{flex:1;display:flex;min-height:0}
.rv-app .rv-ribbon{background:var(--rv-bg2);border-right:1px solid var(--rv-line)}
.rv-left,.rv-right{flex:none;display:flex;flex-direction:column;background:var(--rv-bg2);min-height:0}
.rv-left{width:260px;border-right:1px solid var(--rv-line)}
.rv-right{width:300px;border-left:1px solid var(--rv-line)}
.rv-left[hidden],.rv-right[hidden]{display:none!important}
.rv-center{flex:1;min-width:0;display:flex;flex-direction:column;background:var(--rv-bg1)}
.rv-side-top{height:40px;flex:none;display:flex;align-items:center;gap:2px;padding:0 8px}
.rv-side-tabs{display:flex;gap:2px}
.rv-classic .rv-ib{color:var(--rv-muted)}
.rv-classic .rv-ib:hover{background:var(--rv-hover);color:var(--rv-text)}
.rv-classic .rv-ib.active{background:var(--rv-active);color:var(--rv-text)}
.rv-side-body{flex:1;min-height:0;overflow-y:auto;display:flex;flex-direction:column}
/* File explorer */
.rv-classic #sidebar{width:auto!important;border:0!important;background:transparent!important;padding:0 8px 12px!important;flex:1;overflow-y:auto}
.rv-classic #sidebar[hidden]{display:none!important}
.rv-classic .rv-explorer-bar{border:0;padding:2px 0 10px;margin:0}
.rv-classic #sidebar .sidebar-file{height:28px;padding:0 8px 0 24px;border-radius:5px;color:var(--rv-muted)!important;background:transparent!important;font-weight:400!important;gap:6px}
.rv-classic #sidebar .rv-tree-children .sidebar-file{padding-left:12px}
.rv-classic #sidebar .sidebar-file:hover{background:var(--rv-hover)!important;color:var(--rv-text)!important}
.rv-classic #sidebar .sidebar-file.bg-light-surface-variant{background:var(--rv-active)!important;color:var(--rv-text)!important}
.rv-classic #sidebar .sidebar-file>:not(.truncate){display:none!important}
.rv-classic #sidebar .sidebar-file .truncate{font-size:14px;line-height:28px}
.rv-classic #sidebar .folder-toggle{padding:4px 8px 4px 4px!important;margin:0!important;color:var(--rv-muted)!important;border-radius:5px}
.rv-classic #sidebar .folder-toggle:hover{background:var(--rv-hover);color:var(--rv-text)!important}
.rv-classic #sidebar .folder-toggle *{text-transform:none!important;letter-spacing:normal!important;font-size:14px!important;font-weight:400!important}
.rv-classic #sidebar .folder-toggle .folder-chev{font-size:18px!important;width:18px;opacity:.7}
.rv-classic #sidebar .folder-toggle>.font-mono{display:none}
.rv-classic #sidebar .pt-gutter-md{padding-top:0!important}
.rv-classic #sidebar .rv-tree-children{margin-left:13px!important;padding-left:4px!important;border-color:var(--rv-line)!important}
.rv-classic #sidebar>div{gap:1px!important}
/* Left search / bookmarks */
.rv-left-panel{padding:0 10px 12px;display:flex;flex-direction:column;gap:2px}
.rv-left-search-box{margin:2px 0 10px}
.rv-classic .rvs-search{background:var(--rv-bg1);border-color:var(--rv-line)}
.rv-classic .rvs-search input{color:var(--rv-text)}
.rv-result-count{font-size:12px;color:var(--rv-faint);padding:0 4px 6px}
.rv-dim{margin-left:auto;font-size:11px;color:var(--rv-faint);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:45%}
.rv-empty-note{font-size:13px;color:var(--rv-faint);padding:4px 6px}
/* Vault bar */
.rv-vault-bar{height:48px;flex:none;display:flex;align-items:center;gap:2px;padding:0 8px;border-top:1px solid var(--rv-line)}
.rv-vault-btn{display:flex;align-items:center;gap:6px;padding:4px 8px;border-radius:6px;font-size:14px;font-weight:600;color:var(--rv-text);min-width:0}
.rv-vault-btn:hover{background:var(--rv-hover)}
.rv-vault-btn .material-symbols-outlined{font-size:16px;color:var(--rv-muted)}
.rv-vault-btn span:last-child{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
/* Tab bar */
.rv-classic #tab-bar{height:40px!important;background:var(--rv-bg2)!important;border-bottom:1px solid var(--rv-line)!important;padding:6px 8px 0;align-items:stretch!important;gap:4px!important;overflow:visible!important}
.rv-classic #tab-bar[hidden]{display:flex!important}
.rv-classic #tab-bar>.rv-ib{align-self:center;margin-top:-6px}
.rv-classic #tab-list{height:100%!important;gap:2px}
.rv-classic #tab-list>div{height:100%;min-width:120px;max-width:240px;flex:0 1 220px;padding:0 6px 0 12px!important;border:0!important;border-radius:8px 8px 0 0;background:transparent!important;color:var(--rv-muted)!important;font-size:13px!important;font-weight:400!important;letter-spacing:0!important;justify-content:space-between}
.rv-classic #tab-list>div:hover{background:var(--rv-hover)!important}
.rv-classic #tab-list>div.bg-light-surface-container-lowest{background:var(--rv-bg1)!important;color:var(--rv-text)!important;box-shadow:0 0 0 1px var(--rv-line);clip-path:inset(-1px -1px 0 -1px)}
.rv-classic #tab-list>div>.material-symbols-outlined{display:none}
.rv-classic #tab-list>div>.truncate{max-width:none!important;flex:1}
.rv-classic #tab-list .tab-close{width:22px;height:22px;border-radius:4px;color:var(--rv-muted)}
.rv-classic #tab-list .tab-close .material-symbols-outlined{font-size:16px}
.rv-classic #btn-new-tab{width:30px!important;height:30px!important;align-self:center;margin-top:-6px;border-radius:6px;color:var(--rv-muted)!important;background:transparent!important}
.rv-classic #btn-new-tab:hover{background:var(--rv-hover)!important}
/* View header */
.rv-classic .rv-view-header{height:44px;border:0;padding:0 12px;background:var(--rv-bg1)}
.rv-classic .rv-vh-title{text-align:left;padding-left:6px;font-size:14px;color:var(--rv-text);flex:1}
/* Note panes */
.rv-classic #workspace-view{background:var(--rv-bg1)}
.rv-classic #workspace-view>main{background:var(--rv-bg1)!important}
.rv-classic #pane-editor>div.h-10,.rv-classic #pane-preview>div.h-10{display:none!important}
.rv-classic #pane-editor{border-color:var(--rv-line)!important}
.rv-classic #line-numbers{display:none}
.rv-classic.rv-show-ln #line-numbers{display:block}
.rv-classic #editor-textarea{font-family:-apple-system,BlinkMacSystemFont,"Inter","Segoe UI",sans-serif;font-size:16px;line-height:1.6!important;padding:20px 40px 40vh!important;color:var(--rv-text)!important;caret-color:var(--rv-accent)}
.rv-classic #preview-content{padding:8px 40px 40vh!important;color:var(--rv-text)!important;font-family:-apple-system,BlinkMacSystemFont,"Inter","Segoe UI",sans-serif;font-size:16px;line-height:1.6}
.rv-classic .prose-vault h1,.rv-classic .prose-vault h2,.rv-classic .prose-vault h3,.rv-classic .prose-vault p,.rv-classic .prose-vault li{font-family:inherit}
.rv-classic .prose-vault h1{font-size:2em;line-height:1.2;letter-spacing:-.01em;margin:.6em 0 .5em;padding:0}
.rv-classic .prose-vault h2{font-size:1.6em;line-height:1.25;margin:1.2em 0 .5em}
.rv-classic .prose-vault h3{font-size:1.3em;line-height:1.3;margin:1em 0 .4em}
.rv-classic .prose-vault p,.rv-classic .prose-vault li{font-size:inherit;line-height:inherit}
.rv-classic .prose-vault p{margin:0 0 1em}
.rv-classic .prose-vault a{color:var(--rv-link)!important;text-decoration-color:color-mix(in srgb,var(--rv-link) 45%,transparent);text-underline-offset:3px}
.rv-classic .rv-inline-title{font-size:2em;font-weight:700;line-height:1.2;letter-spacing:-.01em;margin:.6em 0 .5em;color:var(--rv-text)}
/* Right sidebar */
.rv-right-tools{height:36px;flex:none;display:flex;justify-content:center;gap:4px;align-items:center}
.rv-right-tools[hidden]{display:none}
.rv-right-panel-body{padding:6px 16px 16px;font-size:14px;color:var(--rv-text)}
.rv-classic .rv-mentions summary{font-size:14px;font-weight:600;color:var(--rv-text);padding:6px 0}
.rv-classic .rv-mentions:not([open]) summary{color:var(--rv-faint);font-weight:500}
.rv-classic .rv-mentions .rv-chev{display:none}
.rv-classic .rv-count{font-size:13px;opacity:1;color:var(--rv-faint);font-weight:400}
.rv-classic .rv-mention-list{padding-left:0}
.rv-classic .rv-mention-list .rvs-desc,.rv-classic .rv-right-panel-body .rvs-desc{font-size:14px;color:var(--rv-faint)}
.rv-classic .rv-mention{color:var(--rv-text)}
.rv-classic .rv-mentions+.rv-mentions{margin-top:28px}
.rv-bl-filter{margin:0 0 10px}
.rv-props{display:flex;flex-direction:column;gap:6px}
.rv-prop{display:flex;gap:10px;font-size:13px}
.rv-prop-k{width:40%;color:var(--rv-muted);overflow:hidden;text-overflow:ellipsis}
.rv-prop-v{flex:1;word-break:break-word}
/* Status bar: small and anchored bottom-right */
.rv-classic>footer{position:fixed;right:0;bottom:0;height:24px!important;width:auto;padding:0 10px!important;border:1px solid var(--rv-line)!important;border-right:0!important;border-bottom:0!important;border-top-left-radius:8px;background:var(--rv-bg2)!important;color:var(--rv-faint)!important;font-family:inherit!important;font-size:11.5px!important;z-index:30}
.rv-classic>footer .rv-footer-old{display:none!important}
.rv-classic>footer>div{gap:12px!important}
/* Graph view inside the centre column */
.rv-classic #graph-view{background:var(--rv-bg1)!important}
.rv-graph-search{position:absolute;top:12px;left:12px;z-index:5}
/* ---- Split panes ---- */
.rv-center.rv-center-split{flex-direction:row}
.rv-pane{display:flex;flex-direction:column;min-width:0;min-height:0}
#rv-pane-a{flex:1 1 0}
.rv-pane-b{flex:0 0 50%;background:var(--rv-bg1)}
.rv-pane-b[hidden],.rv-split-handle[hidden]{display:none!important}
.rv-split-handle{flex:none;width:5px;margin:0 -2px;cursor:col-resize;position:relative;z-index:5}
.rv-split-handle::after{content:"";position:absolute;left:2px;top:0;bottom:0;width:1px;background:var(--rv-line)}
.rv-split-handle:hover::after,.rv-resizing .rv-split-handle::after{background:var(--rv-accent);width:2px;left:1.5px}
.rv-resizing{cursor:col-resize;user-select:none}
.rv-resizing iframe,.rv-resizing canvas{pointer-events:none}
.rv-tabbar-b{height:40px;flex:none;display:flex;align-items:stretch;gap:4px;padding:6px 8px 0;background:var(--rv-bg2);border-bottom:1px solid var(--rv-line)}
.rv-tabbar-b>.rv-ib{align-self:center;margin-top:-6px}
.rv-b-tabs{display:flex;gap:2px;min-width:0}
.rv-b-tab{display:flex;align-items:center;gap:6px;min-width:110px;max-width:240px;flex:0 1 220px;padding:0 6px 0 12px;border-radius:8px 8px 0 0;font-size:13px;color:var(--rv-muted);cursor:pointer;user-select:none}
.rv-b-tab:hover{background:var(--rv-hover)}
.rv-b-tab.active{background:var(--rv-bg1);color:var(--rv-text);box-shadow:0 0 0 1px var(--rv-line);clip-path:inset(-1px -1px 0 -1px)}
.rv-b-tab-title{flex:1;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.rv-tab-ic{font-size:15px}
.rv-b-tab-x{width:22px;height:22px;border-radius:4px;display:flex;align-items:center;justify-content:center;color:var(--rv-muted)}
.rv-b-tab-x:hover{background:var(--rv-hover)}
.rv-b-tab-x .material-symbols-outlined{font-size:16px}
.rv-b-body{flex:1;min-height:0;overflow:auto;position:relative}
.rv-b-pad{padding:20px 40px}
.rv-b-read{max-width:760px;margin:0 auto;padding:8px 40px 40vh;font-size:16px;line-height:1.6;color:var(--rv-text)}
.rv-b-editor{display:block;width:100%;max-width:760px;margin:0 auto;height:100%;border:0;outline:none;resize:none;background:transparent;color:var(--rv-text);font:16px/1.6 -apple-system,BlinkMacSystemFont,"Inter","Segoe UI",sans-serif;padding:20px 40px 40vh;caret-color:var(--rv-accent)}
.rv-b-editor:focus{box-shadow:none}
.rv-b-graph{position:absolute;inset:0}
.rv-b-graph canvas{display:block;cursor:grab}
.rv-b-newtab{display:flex;flex-direction:column;align-items:center;justify-content:center;gap:8px;height:100%}
.rv-b-newtab-btn{display:flex;align-items:center;gap:10px;width:220px;padding:8px 14px;border-radius:8px;font-size:14px;color:var(--rv-text)}
.rv-b-newtab-btn:hover{background:var(--rv-hover)}
.rv-b-newtab-btn .material-symbols-outlined{font-size:18px;color:var(--rv-muted)}
/* Internal links */
.rv-classic a.rv-ilink{color:var(--rv-link)!important;text-decoration:none;cursor:pointer}
.rv-classic a.rv-ilink:hover{text-decoration:underline}
.rv-classic a.rv-ilink.rv-unresolved{opacity:.6}
/* Reading view tidy-up */
.rv-classic #preview-content article>footer{display:none}
.rv-classic #preview-content h2>.material-symbols-outlined{display:none}
.rv-classic #preview-content h1{border:0!important}
/* ---- Graph controls, backlink context, tab separators ---- */
.rv-g-ctrls{position:absolute;top:10px;right:12px;display:flex;flex-direction:column;gap:6px;z-index:3}
.rv-g-panel{position:absolute;top:10px;right:52px;width:250px;max-height:calc(100% - 20px);overflow:auto;z-index:3;padding:10px 12px;border-radius:8px;background:var(--rv-bg2);border:1px solid var(--rv-line);box-shadow:0 8px 24px rgba(0,0,0,.25);font-size:13px;color:var(--rv-text)}
.rv-g-head{font-weight:600;margin:10px 0 6px}
.rv-g-head:first-child{margin-top:0}
.rv-g-row{display:flex;align-items:center;justify-content:space-between;gap:10px;padding:4px 0;color:var(--rv-muted)}
.rv-g-row input[type=range]{width:110px;accent-color:var(--rv-accent)}
.rv-g-panel .rvs-search{margin:0 0 4px}
.rv-g-panel .rvs-toggle.on{background:var(--rv-accent)}
.rv-bl-context{margin:0 0 6px 26px;padding:6px 8px;border-radius:6px;background:var(--rv-hover);font-size:12.5px;line-height:1.45;color:var(--rv-muted);white-space:pre-wrap;word-break:break-word}
.rv-classic #btn-new-tab,.rv-tabbar-b>.rv-ib:first-of-type{position:relative;margin-left:6px}
.rv-classic #btn-new-tab::before,.rv-tabbar-b>.rv-ib:first-of-type::before{content:"";position:absolute;left:-5px;top:7px;bottom:7px;width:1px;background:var(--rv-line)}
/* ---- Live Preview editor ---- */
.rv-live-on>#rv-ta-holder{position:absolute!important;width:1px!important;height:1px!important;overflow:hidden!important;opacity:0!important;pointer-events:none!important;clip-path:inset(50%)}
.rv-live-on{position:relative}
.rv-cm-mount{flex:1;min-height:0;overflow-y:auto;background:var(--rv-bg1,transparent)}
.rv-cm-title{font-size:calc(var(--rv-editor-size,16px)*2);font-weight:700;line-height:1.2;letter-spacing:-.01em;padding:28px 40px 4px;color:var(--rv-text);cursor:text;outline:none}
.rv-cm-title[hidden]{display:none}
.rv-readable .rv-cm-title{max-width:760px;margin:0 auto;box-sizing:border-box}
.cm-rv{background:transparent;color:var(--rv-text);font-size:var(--rv-editor-size,16px);height:auto}
.cm-rv.cm-focused{outline:none}
.cm-rv .cm-scroller{overflow:visible;font-family:-apple-system,BlinkMacSystemFont,"Inter","Segoe UI",sans-serif;line-height:1.6}
.cm-rv .cm-content{padding:8px 40px 40vh 48px;caret-color:var(--rv-accent);max-width:none}
.rv-readable .cm-rv .cm-content{max-width:760px;margin:0 auto;box-sizing:border-box;flex-grow:1}
.cm-rv .cm-line{padding:0}
.cm-rv .cm-cursor{border-left:2px solid var(--rv-accent)}
.cm-rv .cm-selectionBackground,.cm-rv.cm-focused .cm-selectionBackground,.cm-rv ::selection{background:color-mix(in srgb,var(--rv-accent) 22%,transparent)!important}
.cm-rv .cm-placeholder{color:var(--rv-faint)}
.cm-rv .cm-gutters{background:transparent;border:0;color:var(--rv-faint)}
.cm-rv .cm-selectionMatch{background:color-mix(in srgb,var(--rv-accent) 10%,transparent)}
/* rendered syntax */
.cm-rv-live .cm-rv-h{font-weight:700;line-height:1.25;color:var(--rv-text)}
.cm-rv-live .cm-rv-h1{font-size:2em;padding-top:.5em}
.cm-rv-live .cm-rv-h2{font-size:1.6em;padding-top:.45em}
.cm-rv-live .cm-rv-h3{font-size:1.37em;padding-top:.4em}
.cm-rv-live .cm-rv-h4{font-size:1.25em}
.cm-rv-live .cm-rv-h5{font-size:1.12em}
.cm-rv-live .cm-rv-h6{font-size:1.12em;color:var(--rv-muted)}
.cm-rv .cm-rv-mark,.cm-rv .cm-rv-url,.cm-rv .cm-rv-fence{color:var(--rv-faint)}
.cm-rv .cm-rv-em{font-style:italic}
.cm-rv .cm-rv-strong{font-weight:700}
.cm-rv .cm-rv-strike{text-decoration:line-through;color:var(--rv-muted)}
.cm-rv .cm-rv-code{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:.88em;background:var(--rv-hover);border-radius:4px;padding:.1em .25em}
.cm-rv .cm-rv-codeblock{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:.88em;background:var(--rv-hover);padding:0 16px!important}
.cm-rv .cm-rv-codeblock-begin{border-radius:6px 6px 0 0;padding-top:6px!important}
.cm-rv .cm-rv-codeblock-end{border-radius:0 0 6px 6px;padding-bottom:6px!important}
.cm-rv .cm-rv-quote{border-left:3px solid var(--rv-accent);padding-left:14px!important;color:var(--rv-muted)}
.cm-rv .cm-rv-wikilink,.cm-rv .cm-rv-link{color:var(--rv-link);cursor:pointer;text-decoration:underline;text-decoration-color:color-mix(in srgb,var(--rv-link) 40%,transparent);text-underline-offset:3px}
.cm-rv .cm-rv-wikilink{text-decoration:none}
.cm-rv .cm-rv-wikilink:hover,.cm-rv .cm-rv-link:hover{text-decoration:underline}
.cm-rv .cm-rv-unresolved{opacity:.65}
.cm-rv .cm-rv-link-src,.cm-rv .cm-rv-link-bare{color:var(--rv-link)}
.cm-rv .cm-rv-embed{color:var(--rv-muted);background:var(--rv-hover);border-radius:4px}
.cm-rv .cm-rv-tag{color:var(--rv-link);background:color-mix(in srgb,var(--rv-link) 12%,transparent);border-radius:10px;padding:.05em .45em}
.cm-rv .cm-rv-hl{background:color-mix(in srgb,#f5d04a 45%,transparent);border-radius:2px}
.cm-rv .cm-rv-bullet{display:inline-block;width:1.1em;color:var(--rv-muted);text-align:center}
.cm-rv .cm-rv-listmark{color:var(--rv-muted)}
.cm-rv .cm-rv-task{width:1em;height:1em;margin:0 .45em 0 0;vertical-align:-.12em;accent-color:var(--rv-accent);cursor:pointer}
/* The Tailwind forms plugin draws checkboxes itself: the ticked fill is the text colour (blue by
   default) and accent-color is ignored. Give every checkbox in the app the accent instead. */
.rv-classic input[type=checkbox],#rv-app input[type=checkbox]{color:var(--rv-accent);--tw-ring-color:var(--rv-accent);border-color:var(--rv-faint);border-radius:3px}
.rv-classic input[type=checkbox]:checked,#rv-app input[type=checkbox]:checked{border-color:transparent}
/* ---------- Sketchpad ---------- */
.rvsk{background:var(--rv-bg1);color:var(--rv-text);user-select:none;-webkit-user-select:none}
.rvsk-svg{position:absolute;inset:0;width:100%;height:100%;touch-action:none;cursor:crosshair;
  background-image:radial-gradient(circle,var(--rv-line) 1.1px,transparent 1.3px)}
.rvsk-svg[data-tool=select]{cursor:default}.rvsk-svg[data-tool=hand],.rvsk-svg.panning{cursor:grab}.rvsk-svg.panning{cursor:grabbing}
.rvsk-svg[data-tool=text]{cursor:text}.rvsk-svg[data-tool=eraser]{cursor:cell}
.rvsk-selbox{fill:none;stroke:var(--rv-accent)}
.rvsk-handle{fill:var(--rv-bg1);stroke:var(--rv-accent)}
.rvsk-marquee{fill:color-mix(in srgb,var(--rv-accent) 8%,transparent);stroke:var(--rv-accent)}
.rvsk-bar{position:absolute;top:12px;left:50%;transform:translateX(-50%);display:flex;gap:2px;padding:4px;border-radius:10px;
  background:var(--rv-bg2);border:1px solid var(--rv-line);box-shadow:0 6px 24px rgba(0,0,0,.12);z-index:3;max-width:calc(100% - 24px);overflow-x:auto}
.rvsk-tool{position:relative;width:34px;height:34px;flex:none;border-radius:7px;display:grid;place-items:center;color:var(--rv-muted)}
.rvsk-tool:hover{background:var(--rv-hover);color:var(--rv-text)}
.rvsk-tool.on{background:color-mix(in srgb,var(--rv-accent) 16%,transparent);color:var(--rv-accent)}
.rvsk-tool .material-symbols-outlined{font-size:19px}
.rvsk-tool kbd{position:absolute;right:3px;bottom:1px;font:9px var(--rv-f-mono,ui-monospace);color:var(--rv-faint)}
.rvsk-lock{margin-right:4px;border-right:1px solid var(--rv-line);border-radius:7px 0 0 7px}
.rvsk-props{position:absolute;top:64px;left:12px;width:208px;max-height:calc(100% - 128px);overflow-y:auto;padding:12px;border-radius:10px;
  background:var(--rv-bg2);border:1px solid var(--rv-line);box-shadow:0 6px 24px rgba(0,0,0,.12);z-index:3;display:flex;flex-direction:column;gap:10px}
.rvsk-props[hidden]{display:none}
.rvsk-plabel{font-size:11px;letter-spacing:.04em;color:var(--rv-muted);margin-bottom:5px;display:flex;justify-content:space-between}
.rvsk-pbtns{display:flex;flex-wrap:wrap;gap:4px}
.rvsk-pbtns button{min-width:28px;height:28px;padding:0 6px;border-radius:6px;border:1px solid var(--rv-line);background:var(--rv-bg1);color:var(--rv-text);font-size:12px;display:grid;place-items:center}
.rvsk-pbtns button:hover{border-color:var(--rv-faint)}
.rvsk-pbtns button.on{border-color:var(--rv-accent);box-shadow:0 0 0 1px var(--rv-accent) inset;color:var(--rv-accent)}
.rvsk-pbtns button .material-symbols-outlined{font-size:16px}
.rvsk-pbtns i{display:block;width:16px;height:16px;border-radius:4px;border:1px solid rgba(0,0,0,.15)}
.rvsk-pbtns i.none{background:repeating-linear-gradient(135deg,transparent 0 4px,var(--rv-faint) 4px 5px)!important}
.rvsk-pbtns b{display:block;width:16px;background:currentColor;border-radius:2px}
.rvsk-pbtns b.ln{height:2px}.rvsk-pbtns b.dashed{background:repeating-linear-gradient(90deg,currentColor 0 4px,transparent 4px 7px)}
.rvsk-pbtns b.dotted{background:repeating-linear-gradient(90deg,currentColor 0 2px,transparent 2px 5px)}
.rvsk-props input[type=range]{width:100%;accent-color:var(--rv-accent)}
.rvsk-foot{position:absolute;left:12px;bottom:12px;display:flex;gap:8px;z-index:3}
.rvsk-group{display:flex;border-radius:8px;background:var(--rv-bg2);border:1px solid var(--rv-line);overflow:hidden}
.rvsk-group button{height:32px;min-width:32px;padding:0 8px;display:grid;place-items:center;color:var(--rv-muted);font:12px var(--rv-f-mono,ui-monospace)}
.rvsk-group button:hover{background:var(--rv-hover);color:var(--rv-text)}
.rvsk-group .material-symbols-outlined{font-size:18px}
.rvsk-acts{position:absolute;bottom:12px;right:12px;z-index:3}
.rvsk-acts button{height:34px;padding:0 12px;border-radius:8px;display:flex;align-items:center;gap:6px;font-size:13px;background:var(--rv-bg2);border:1px solid var(--rv-line);color:var(--rv-text)}
.rvsk-acts button:hover{border-color:var(--rv-faint)}.rvsk-acts .material-symbols-outlined{font-size:17px}
.rvsk-empty{position:absolute;left:50%;top:50%;transform:translate(-50%,-50%);color:var(--rv-faint);font-size:14px;pointer-events:none;text-align:center;max-width:320px}
.rvsk-empty[hidden]{display:none}
.rvsk-text{user-select:text;-webkit-user-select:text;position:absolute;z-index:4;margin:0;padding:0;border:0;outline:1px dashed var(--rv-accent);background:transparent;resize:none;overflow:hidden;white-space:pre;min-width:40px}
@media (max-width:700px){.rvsk-props{top:auto;bottom:56px;left:8px;right:8px;width:auto;max-height:40%}.rvsk-tool kbd{display:none}}
/* ---------- GitHub sync ---------- */
.rvg{flex:1;overflow-y:auto;padding:28px 32px 48px;background:var(--rv-bg1);color:var(--rv-text)}
.rvg-head{display:flex;align-items:flex-start;justify-content:space-between;gap:20px;max-width:1080px;margin:0 auto 22px}
.rvg-title{display:flex;gap:14px;align-items:center}
.rvg-logo{width:40px;height:40px;flex:none}.rvg-logo svg{width:100%;height:100%}
.rvg-crumb{font-size:18px;color:var(--rv-muted)}.rvg-crumb span{margin:0 4px;color:var(--rv-faint)}.rvg-crumb b{color:var(--rv-text)}
.rvg-sub{font-size:13px;color:var(--rv-muted);margin-top:2px}
.rvg-head-r{display:flex;align-items:center;gap:10px;flex:none}
.rvg-pill{display:inline-flex;align-items:center;gap:7px;height:28px;padding:0 12px;border-radius:99px;font-size:12.5px;border:1px solid var(--rv-line);background:var(--rv-bg2)}
.rvg-pill i{width:7px;height:7px;border-radius:50%;background:var(--rv-faint)}
.rvg-pill.ok i{background:#2E9D5B}.rvg-pill.warn i{background:#D9822B}.rvg-pill.off i{background:var(--rv-accent)}
.rvg-steps{display:grid;grid-template-columns:repeat(5,1fr);gap:10px;max-width:1080px;margin:0 auto 18px}
.rvg-step{display:flex;gap:10px;align-items:center;text-align:left;padding:12px;border-radius:10px;border:1px solid var(--rv-line);background:var(--rv-bg2);color:var(--rv-muted)}
.rvg-step b{display:block;font-size:13px;color:var(--rv-text);font-weight:600}.rvg-step small{font-size:11.5px}
.rvg-step:hover{border-color:var(--rv-faint)}
.rvg-step.on{border-color:var(--rv-accent);background:color-mix(in srgb,var(--rv-accent) 10%,var(--rv-bg2))}
.rvg-num{width:26px;height:26px;flex:none;border-radius:50%;display:grid;place-items:center;font-size:12px;font-weight:600;background:var(--rv-bg1);border:1px solid var(--rv-line);color:var(--rv-text)}
.rvg-step.on .rvg-num{background:var(--rv-accent);border-color:transparent;color:#fff}
.rvg-step.done .rvg-num{color:#2E9D5B}.rvg-num .material-symbols-outlined{font-size:16px}
.rvg-body{display:grid;grid-template-columns:1.6fr 1fr;gap:16px;max-width:1080px;margin:0 auto}
.rvg-card{border:1px solid var(--rv-line);border-radius:12px;background:var(--rv-bg2);padding:22px}
.rvg-kicker{font-size:11px;letter-spacing:.08em;text-transform:uppercase;color:var(--rv-accent);margin-bottom:6px}
.rvg-card h3{margin:0 0 6px;font-size:18px}.rvg-desc{margin:0 0 14px;color:var(--rv-muted);font-size:13.5px;line-height:1.55}
.rvg-card code{font:12px var(--rv-f-mono,ui-monospace);background:var(--rv-bg1);border:1px solid var(--rv-line);border-radius:4px;padding:1px 5px}
.rvg-field{display:block;margin:0 0 12px}.rvg-field span{display:block;font-size:12px;color:var(--rv-muted);margin-bottom:5px}
.rvg-field input{width:100%;height:34px;padding:0 10px;border-radius:7px;border:1px solid var(--rv-line);background:var(--rv-bg1);color:var(--rv-text);font-size:13px}
.rvg-field input:focus{outline:2px solid color-mix(in srgb,var(--rv-accent) 35%,transparent);border-color:var(--rv-accent)}
.rvg-hint{font-size:12px;color:var(--rv-faint);margin:-4px 0 12px}
.rvg-actions{display:flex;flex-wrap:wrap;gap:8px;margin:4px 0 12px}
.rvg-btn{display:inline-flex;align-items:center;gap:6px;height:34px;padding:0 14px;border-radius:8px;font-size:13px;border:1px solid var(--rv-line);background:var(--rv-bg1);color:var(--rv-text);text-decoration:none;cursor:pointer}
.rvg-btn:hover{border-color:var(--rv-faint)}.rvg-btn[disabled]{opacity:.6;cursor:default}
.rvg-btn.primary{background:var(--rv-accent);border-color:transparent;color:#fff}.rvg-btn.primary:hover{filter:brightness(1.1)}
.rvg-btn.danger{color:#D0453F}.rvg-btn .material-symbols-outlined{font-size:17px}
.rvg-choices{display:grid;gap:6px;margin-bottom:14px}
.rvg-choice{display:flex;align-items:center;gap:10px;padding:10px 12px;border-radius:8px;border:1px solid var(--rv-line);background:var(--rv-bg1);font-size:13.5px;cursor:pointer}
.rvg-choice.on{border-color:var(--rv-accent)}.rvg-choice input{accent-color:var(--rv-accent)}
.rvg-log{white-space:pre-wrap;font:12px/1.5 var(--rv-f-mono,ui-monospace);background:var(--rv-bg1);border:1px solid var(--rv-line);border-left:3px solid #2E9D5B;border-radius:6px;padding:10px 12px;margin:4px 0 12px}
.rvg-log.err{border-left-color:#D0453F}
.rvg-help{font-size:13px;line-height:1.55;padding:12px 14px;border-radius:8px;background:color-mix(in srgb,#D9822B 12%,var(--rv-bg1));border:1px solid color-mix(in srgb,#D9822B 40%,transparent)}
.rvg-facts{display:grid;grid-template-columns:max-content 1fr;gap:8px 18px;margin:0 0 18px;font-size:13.5px}
.rvg-facts dt{color:var(--rv-muted)}.rvg-facts dd{margin:0}.rvg-facts a{color:var(--rv-link)}
.rvg-commits{list-style:none;padding:0;margin:0 0 14px;border:1px solid var(--rv-line);border-radius:8px;overflow:hidden}
.rvg-commits li{display:flex;gap:10px;align-items:baseline;padding:8px 12px;border-top:1px solid var(--rv-line);font-size:13px}
.rvg-commits li:first-child{border-top:0}.rvg-commits li span{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.rvg-commits small{color:var(--rv-faint);flex:none}
.rvg-why h4{margin:0 0 8px;font-size:14px}.rvg-why h4+ul,.rvg-why h4+p{margin-bottom:18px}
.rvg-why ul{margin:0;padding-left:18px;display:grid;gap:6px;font-size:13px;color:var(--rv-muted)}
.rvg-why p{font-size:13px;color:var(--rv-muted);line-height:1.55;margin:0}
@media (max-width:900px){.rvg-steps{grid-template-columns:1fr 1fr}.rvg-body{grid-template-columns:1fr}.rvg{padding:18px}}
/* Graph in a narrow pane: the inspector docks along the bottom so it never covers the stats panel. */
#graph-view{container-type:inline-size;container-name:rvgraph}
@container rvgraph (max-width: 620px){
  #graph-inspector{top:auto;bottom:64px;left:16px;right:16px;width:auto;max-height:45%;overflow-y:auto}
}
.cm-rv .cm-rv-done{color:var(--rv-faint);text-decoration:line-through}
.cm-rv .cm-rv-hr{display:inline-block;width:100%;height:1px;background:var(--rv-line);vertical-align:middle}
.cm-rv .cm-rv-fm{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:.85em;color:var(--rv-muted)}
.cm-rv .cm-rv-props{margin:4px 0 14px;padding:8px 0;border-bottom:1px solid var(--rv-line);font-size:.875em;cursor:text}
.cm-rv .cm-rv-props-head{font-weight:600;color:var(--rv-muted);margin-bottom:6px}
.cm-rv .cm-rv-prop{display:flex;gap:12px;padding:3px 0}
.cm-rv .cm-rv-prop-k{width:9em;color:var(--rv-muted);flex:none;overflow:hidden;text-overflow:ellipsis}
.cm-rv .cm-rv-prop-v{color:var(--rv-text)}
/* search panel and [[ suggestions */
.cm-rv .cm-panels{background:var(--rv-bg2);color:var(--rv-text);border-color:var(--rv-line)!important}
.cm-rv .cm-panel.cm-search{font-size:13px;padding:6px 10px}
.cm-rv .cm-panel.cm-search input,.cm-rv .cm-panel.cm-search button{font-size:13px;border-radius:5px;border:1px solid var(--rv-line);background:var(--rv-bg1);color:var(--rv-text)}
.cm-rv .cm-searchMatch{background:color-mix(in srgb,#f5d04a 40%,transparent)}
.cm-tooltip.cm-tooltip-autocomplete{background:var(--rv-bg2,#fff);border:1px solid var(--rv-line,#ddd);border-radius:8px;box-shadow:0 8px 24px rgba(0,0,0,.2);overflow:hidden}
.cm-tooltip.cm-tooltip-autocomplete>ul{font-family:-apple-system,BlinkMacSystemFont,"Inter",sans-serif;font-size:13px;max-height:16em}
.cm-tooltip.cm-tooltip-autocomplete>ul>li{padding:4px 10px!important;color:var(--rv-text)}
.cm-tooltip.cm-tooltip-autocomplete>ul>li[aria-selected]{background:color-mix(in srgb,var(--rv-accent) 22%,transparent);color:var(--rv-text)}
.cm-tooltip .cm-completionDetail{color:var(--rv-faint);font-style:normal;margin-left:8px}
.rv-b-cm{height:100%}
.cm-rv .cm-rv-img-wrap{display:inline-block;max-width:100%;vertical-align:bottom;cursor:pointer;line-height:0}
.cm-rv .cm-rv-img{max-width:100%;height:auto;border-radius:6px;margin:4px 0}
.cm-rv .cm-rv-img-missing{line-height:1.5;color:var(--rv-faint);background:var(--rv-hover);border:1px dashed var(--rv-line);border-radius:6px;padding:6px 12px;font-size:.85em}
.cm-rv .cm-rv-table-wrap{overflow-x:auto;margin:6px 0;cursor:text}
.cm-rv .cm-rv-table{border-collapse:collapse;font-size:.94em;min-width:40%}
.cm-rv .cm-rv-table th,.cm-rv .cm-rv-table td{border:1px solid var(--rv-line);padding:5px 12px;text-align:left;vertical-align:top}
.cm-rv .cm-rv-table th{font-weight:600;background:var(--rv-hover)}
.cm-rv .cm-rv-table td:hover,.cm-rv .cm-rv-table th:hover{background:color-mix(in srgb,var(--rv-accent) 6%,transparent)}
.cm-rv .cm-rv-table code{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:.88em;background:var(--rv-hover);border-radius:4px;padding:.1em .25em}
.cm-rv .cm-rv-table mark{background:color-mix(in srgb,#f5d04a 45%,transparent);color:inherit}
.cm-rv .cm-rv-table-src{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:.88em}

/* New tab page (both panes): compact outlined buttons */
.rv-nt{display:flex;flex-direction:column;align-items:center;justify-content:center;gap:10px;height:100%;width:100%}
#new-tab-page{position:relative!important;background:var(--rv-bg1)!important}
#new-tab-page>.rv-nt{position:absolute;inset:0;height:auto;width:auto}
.rv-nt-btn{display:inline-flex;align-items:center;gap:10px;padding:7px 12px 7px 14px;border:1px solid var(--rv-line);border-radius:9px;background:transparent;color:var(--rv-text);font-size:14px;line-height:1.2;cursor:pointer;transition:background .12s,border-color .12s}
.rv-nt-btn:hover{background:var(--rv-hover);border-color:color-mix(in srgb,var(--rv-text) 25%,transparent)}
.rv-nt-btn .material-symbols-outlined{font-size:18px;color:var(--rv-muted)}
.rv-nt-btn kbd{margin-left:2px;padding:2px 6px;border-radius:5px;background:var(--rv-hover);color:var(--rv-muted);font:500 12px/1.2 -apple-system,BlinkMacSystemFont,"Inter",sans-serif}
/* Close buttons only on the active tab, or on hover */
.rv-classic #tab-list>div:not(.bg-light-surface-container-lowest) .tab-close,.rv-b-tab:not(.active) .rv-b-tab-x{visibility:hidden}
.rv-classic #tab-list>div:hover .tab-close,.rv-b-tab:hover .rv-b-tab-x{visibility:visible}

/* Callouts (Live Preview) */
.cm-rv-callout{--co:68,138,255;margin:6px 0;border-radius:6px;background:rgba(var(--co),.1);border-left:3px solid rgba(var(--co),.8);padding:10px 14px;cursor:text}
.cm-rv-callout-blue{--co:68,138,255}.cm-rv-callout-teal{--co:0,191,188}.cm-rv-callout-cyan{--co:0,184,212}.cm-rv-callout-green{--co:8,185,78}
.cm-rv-callout-orange{--co:236,117,0}.cm-rv-callout-red{--co:233,49,71}.cm-rv-callout-purple{--co:120,82,238}.cm-rv-callout-gray{--co:158,158,158}
.cm-rv-callout-title{display:flex;align-items:center;gap:8px;font-weight:600;color:rgb(var(--co))}
.cm-rv-callout-icon{font-size:18px!important}
.cm-rv-callout-fold{margin-left:auto;font-size:18px!important;cursor:pointer;transition:transform .15s;color:var(--rv-muted)}
.cm-rv-callout.is-collapsed .cm-rv-callout-fold{transform:rotate(-90deg)}
.cm-rv-callout.is-collapsed .cm-rv-callout-body{display:none}
.cm-rv-callout-body{margin-top:6px;color:var(--rv-text)}
.cm-rv-callout-body p{margin:.3em 0}.cm-rv-callout-body ul,.cm-rv-callout-body ol{margin:.3em 0;padding-left:1.4em}
.cm-rv-callout-body ul{list-style:disc}.cm-rv-callout-body ol{list-style:decimal}.cm-rv-callout-body ul.cm-rv-tasks{list-style:none;padding-left:.2em}
.cm-rv-callout-body code{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:.88em;background:var(--rv-hover);border-radius:4px;padding:.1em .25em}
.cm-rv .cm-rv-callout-src{background:rgba(var(--co),.07)}
.cm-rv .cm-rv-callout-src.cm-rv-quote{border-left-color:rgba(var(--co),.8)}
/* Embeds (both views) */
.cm-rv-embed-box{margin:6px 0;border-left:2px solid var(--rv-accent);padding:4px 0 4px 16px;cursor:text}
.cm-rv-embed-head{display:flex;align-items:center;gap:8px;font-size:.8em;color:var(--rv-muted);margin-bottom:4px}
.cm-rv-embed-name{font-weight:600;cursor:pointer}
.cm-rv-embed-name:hover{color:var(--rv-link)}
.cm-rv-embed-open{font-size:15px!important;cursor:pointer;opacity:.6}.cm-rv-embed-open:hover{opacity:1}
.cm-rv-embed-body{max-height:480px;overflow:auto;font-size:.95em}
.cm-rv-embed-body h1,.cm-rv-embed-body h2,.cm-rv-embed-body h3{font-weight:700;margin:.4em 0}
.cm-rv-embed-body h1{font-size:1.5em}.cm-rv-embed-body h2{font-size:1.3em}.cm-rv-embed-body h3{font-size:1.15em}
.cm-rv-embed-body p{margin:.35em 0}.cm-rv-embed-body ul{list-style:disc;padding-left:1.4em}.cm-rv-embed-body ol{list-style:decimal;padding-left:1.4em}
.cm-rv-embed-body img{max-width:100%;border-radius:6px}
.cm-rv-embed-body a,.cm-rv-embed-body .rv-ilink{color:var(--rv-link)}
.cm-rv-embed-empty{color:var(--rv-faint);font-style:italic}
.cm-rv-embed-missing .cm-rv-embed-body{color:var(--rv-faint);cursor:pointer}
.cm-rv-media{width:100%;max-width:100%;border:0;border-radius:6px}
iframe.cm-rv-media{height:560px;background:#fff}
/* Heading fold arrows: in the left margin, visible on hover */
.cm-rv .cm-gutters{position:absolute;left:0;height:100%}
.cm-rv .cm-foldGutter .cm-gutterElement{opacity:0;transition:opacity .12s;cursor:pointer;padding:0 4px;display:flex;align-items:center}
.cm-rv .cm-scroller:hover .cm-foldGutter .cm-gutterElement{opacity:.45}
.cm-rv .cm-foldGutter .cm-gutterElement:hover{opacity:1!important}
.cm-rv-fold{font-size:16px!important;color:var(--rv-muted)}
.cm-rv-fold.is-closed{opacity:1}
.cm-rv .cm-foldGutter .cm-gutterElement:has(.is-closed){opacity:1}
.cm-rv-folded{display:inline-block;margin:0 6px;padding:0 6px;border-radius:4px;background:var(--rv-hover);color:var(--rv-muted);cursor:pointer;font-size:.85em}
/* ---- Canvas ---- */
.rvc-host{flex:1;display:flex;min-height:0;position:relative;overflow:hidden}
.rvc-host[hidden]{display:none!important}
.rvc{--rvc-edge:color-mix(in srgb,var(--rv-text) 45%,transparent);position:relative;flex:1;overflow:hidden;outline:none;touch-action:none;user-select:none;
  background-color:var(--rv-bg1);background-image:radial-gradient(circle,color-mix(in srgb,var(--rv-text) 16%,transparent) 1px,transparent 1.2px)}
.rvc.is-panning,.rvc.is-panning *{cursor:grab!important}
.rvc-world{position:absolute;left:0;top:0;transform-origin:0 0}
.rvc-edges{position:absolute;left:0;top:0;width:1px;height:1px;overflow:visible;pointer-events:none;z-index:2}
.rvc-edge-hit{fill:none;stroke:transparent;stroke-width:16;pointer-events:stroke;cursor:pointer}
.rvc-edge-line{fill:none;stroke-width:2.5;pointer-events:none}
.rvc-edge.is-selected .rvc-edge-line{stroke-width:4;filter:drop-shadow(0 0 3px color-mix(in srgb,var(--rv-accent) 60%,transparent))}
.rvc-edge-label{width:max-content;max-width:160px;margin:0 auto;padding:2px 8px;border-radius:6px;background:var(--rv-bg1);font-size:13px;color:var(--rv-text);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;pointer-events:none}
.rvc-temp-edge{fill:none;stroke:var(--rv-accent);stroke-width:2.5;stroke-dasharray:6 5}
.rvc-node-layer{position:absolute;left:0;top:0}
.rvc-node{--c:var(--rvc-default,120,120,120);position:absolute;box-sizing:border-box;border-radius:10px;background:var(--rv-bg1);
  border:2px solid color-mix(in srgb,rgb(var(--c)) 45%,var(--rv-line));box-shadow:0 1px 3px rgba(0,0,0,.12);cursor:default;z-index:3}
.rvc-node:not(.rvc-group){background:linear-gradient(rgba(var(--c),.07),rgba(var(--c),.07)),var(--rv-bg1)}
.rvc-node[style*="--c"]{border-color:rgb(var(--c))}
.rvc-node.is-selected{outline:2px solid var(--rv-accent);outline-offset:3px}
.rvc-group{background:rgba(var(--c),.06);border-style:solid;z-index:1;box-shadow:none}
.rvc-group-label{position:absolute;bottom:100%;left:0;margin-bottom:6px;padding:2px 10px;border-radius:6px;font-size:15px;font-weight:600;color:var(--rv-text);
  background:rgba(var(--c),.18);white-space:nowrap;max-width:100%;overflow:hidden;text-overflow:ellipsis}
.rvc-body{position:absolute;inset:0;overflow:auto;padding:10px 16px;font-size:15px;line-height:1.5;color:var(--rv-text)}
.rvc-group .rvc-body{display:none}
.rvc-body h1{font-size:1.6em;font-weight:700;margin:.2em 0}.rvc-body h2{font-size:1.35em;font-weight:700;margin:.2em 0}.rvc-body h3,.rvc-body h4,.rvc-body h5,.rvc-body h6{font-size:1.15em;font-weight:700;margin:.2em 0}
.rvc-body p{margin:.25em 0}.rvc-body ul{list-style:disc;padding-left:1.3em}.rvc-body ol{list-style:decimal;padding-left:1.3em}.rvc-body ul.cm-rv-tasks{list-style:none;padding-left:.1em}
.rvc-body code{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:.88em;background:var(--rv-hover);border-radius:4px;padding:.1em .25em}
.rvc-body mark{background:color-mix(in srgb,#f5d04a 45%,transparent);color:inherit}
.rvc-body .cm-rv-wikilink,.rvc-body .cm-rv-link,.rvc-body a,.rvc-url{color:var(--rv-link);cursor:pointer}
.rvc-placeholder{color:var(--rv-faint);font-style:italic}
.rvc-file .rvc-body,.rvc-link .rvc-body{padding:0;display:flex;flex-direction:column}
.rvc-file-head{display:flex;align-items:center;gap:6px;padding:8px 14px;font-size:13px;font-weight:600;color:var(--rv-muted);border-bottom:1px solid var(--rv-line);flex:none}
.rvc-file-head .material-symbols-outlined{font-size:16px}
.rvc-file-body{flex:1;overflow:auto;padding:8px 16px;font-size:14px}
.rvc-file-body h1{font-size:1.4em}.rvc-file-body h2{font-size:1.2em}.rvc-file-body ul{list-style:disc;padding-left:1.3em}
.rvc-url{display:block;padding:10px 14px;font-size:14px;word-break:break-all}
.rvc-img{width:100%;height:100%;object-fit:contain;display:block;border-radius:8px}
.rvc-node.is-editing .rvc-body{padding:4px 6px;user-select:text;cursor:text}
.rvc-node.is-editing{outline:2px solid var(--rv-accent);outline-offset:3px;z-index:5}
.rvc-node.is-editing .cm-rv .cm-content{padding:6px 8px}
.rvc-node.is-editing .cm-rv .cm-gutters{display:none}
.rvc-ta{width:100%;height:100%;border:0;outline:0;resize:none;background:transparent;color:var(--rv-text);font:inherit}
.rvc-resize{position:absolute;right:-6px;bottom:-6px;width:14px;height:14px;cursor:nwse-resize;opacity:0}
.rvc-node:hover .rvc-resize,.rvc-node.is-selected .rvc-resize{opacity:1}
.rvc-resize::after{content:'';position:absolute;right:5px;bottom:5px;width:7px;height:7px;border-right:2px solid var(--rv-muted);border-bottom:2px solid var(--rv-muted);border-radius:0 0 2px 0}
.rvc-dot{position:absolute;width:12px;height:12px;border-radius:50%;background:var(--rv-bg1);border:2px solid var(--rv-accent);opacity:0;cursor:crosshair;transition:opacity .12s,transform .12s;z-index:4}
.rvc-node:hover>.rvc-dot,.rvc-node.is-selected>.rvc-dot{opacity:1}
.rvc-dot:hover{transform:scale(1.35);background:var(--rv-accent)}
.rvc-dot[data-side=top]{top:-7px;left:calc(50% - 6px)}.rvc-dot[data-side=bottom]{bottom:-7px;left:calc(50% - 6px)}
.rvc-dot[data-side=left]{left:-7px;top:calc(50% - 6px)}.rvc-dot[data-side=right]{right:-7px;top:calc(50% - 6px)}
.rvc-node.is-editing>.rvc-dot,.rvc-node.is-editing>.rvc-resize{display:none}
.rvc-marquee{position:absolute;border:1px solid var(--rv-accent);background:color-mix(in srgb,var(--rv-accent) 10%,transparent);pointer-events:none;z-index:6}
.rvc-empty{position:absolute;inset:0;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:6px;color:var(--rv-faint);font-size:14px;pointer-events:none}
.rvc-empty[hidden]{display:none}
.rvc-empty-title{font-size:18px;font-weight:600;color:var(--rv-muted)}
.rvc-controls{position:absolute;top:12px;right:12px;display:flex;flex-direction:column;gap:2px;padding:4px;border-radius:10px;background:var(--rv-bg2);border:1px solid var(--rv-line);box-shadow:0 4px 14px rgba(0,0,0,.12);z-index:8}
.rvc-sep{height:1px;background:var(--rv-line);margin:3px 2px}
.rvc-zoom-label{font-size:10px;text-align:center;color:var(--rv-faint);padding-top:2px;font-variant-numeric:tabular-nums}
.rvc-toolbar{position:absolute;bottom:16px;left:50%;transform:translateX(-50%);display:flex;gap:2px;padding:4px;border-radius:10px;background:var(--rv-bg2);border:1px solid var(--rv-line);box-shadow:0 4px 14px rgba(0,0,0,.14);z-index:8}
.rvc-seltools{position:absolute;display:flex;align-items:center;gap:2px;padding:4px;border-radius:10px;background:var(--rv-bg2);border:1px solid var(--rv-line);box-shadow:0 4px 14px rgba(0,0,0,.16);z-index:9}
.rvc-seltools[hidden]{display:none}
.rvc-colors{display:flex;gap:4px;padding:0 6px 0 4px;border-right:1px solid var(--rv-line);margin-right:2px}
.rvc-swatch{width:16px;height:16px;border-radius:50%;border:1px solid rgba(0,0,0,.15);cursor:pointer}
.rvc-swatch.none{background:linear-gradient(135deg,transparent 45%,#e93147 45%,#e93147 55%,transparent 55%),var(--rv-bg1)}
.rvc-swatch:hover{transform:scale(1.15)}
.rv-file-badge{margin-left:auto;padding-left:8px;font-size:10px;font-weight:600;letter-spacing:.06em;color:var(--rv-faint)}
.sidebar-file.rv-canvas-active{background:var(--rv-active)!important;color:var(--rv-text)!important}
.cm-rv-callout-body h1,.cm-rv-callout-body h2,.cm-rv-callout-body h3,.cm-rv-callout-body h4,.cm-rv-callout-body h5,.cm-rv-callout-body h6{font-weight:700;font-size:1.05em;margin:.3em 0}

.rv-server-notice{position:fixed;top:10px;left:50%;transform:translateX(-50%);z-index:9999;display:flex;align-items:center;gap:10px;padding:8px 10px 8px 14px;border-radius:10px;
  background:var(--rv-bg2,#262626);color:var(--rv-text,#ddd);border:1px solid var(--rv-line,#444);box-shadow:0 8px 24px rgba(0,0,0,.25);font-size:13px}
.rv-server-notice[hidden]{display:none}
.rv-server-notice .material-symbols-outlined{font-size:18px;color:var(--rv-accent,#c33)}
.rv-server-reload{padding:4px 12px;border-radius:7px;background:var(--rv-accent,#7B0015);color:#fff;font-weight:600}
.rv-props-in-note #file-properties{display:none!important}


.rvb-table tfoot td{position:sticky;bottom:0;background:var(--rv-bg1,#fff);border-top:1px solid var(--rvb-line);border-bottom:0;height:32px;font-size:12.5px;cursor:pointer}
.rvb-table tfoot td:hover{background:var(--rv-hover,rgba(0,0,0,.04))}
.rvb-sum-name{color:var(--rv-faint,#9a9a9a);margin-right:4px}
.rvb-sum-val{font-weight:600;font-variant-numeric:tabular-nums}
.rvb-sum-add{color:var(--rv-faint,#9a9a9a);opacity:0;transition:opacity .12s}
.rvb-table:hover .rvb-sum-add{opacity:1}
.rvb-in-b{display:flex;flex-direction:column;min-height:0}
.rvb-in-b .rvb-b-mount{flex:1;min-height:0;display:flex;flex-direction:column}
.rvb-in-b .rvb-toolbar{padding:6px 8px}
.rvb-in-b .rvb-btn>span:not(.material-symbols-outlined){display:none}

.rv-ctx{z-index:9500}
.rv-canvas-embed{display:flex;align-items:center;gap:10px;padding:14px 16px;border:1px solid var(--rv-line,#e3e3e3);border-radius:8px;margin:8px 0;color:var(--rv-text,#222)}
.rv-canvas-embed .material-symbols-outlined{color:var(--rv-accent,#7b0015)}
.rv-canvas-embed span:nth-child(2){font-weight:600;flex:1}
.cm-rv-embed-body .rvb-embed{margin:0;border:0;border-radius:0}

.rvb-map-wrap{position:relative;height:100%;min-height:420px;display:flex;flex-direction:column}
.rvb-map{flex:1;min-height:380px;background:var(--rv-bg2,#f2f2f2);z-index:0}
.rvb-embed .rvb-map-wrap,.cm-rv-codewidget-base .rvb-map-wrap{min-height:360px;height:360px}
.rvb-map-note{position:absolute;left:12px;bottom:12px;z-index:500;max-width:calc(100% - 24px);padding:6px 10px;border-radius:7px;background:var(--rv-bg1,#fff);border:1px solid var(--rv-line,#e3e3e3);box-shadow:0 2px 8px rgba(0,0,0,.08);font-size:12.5px;color:var(--rv-muted,#6b6b6b)}
.rvb-map-note code{font-size:12px;background:var(--rv-hover,rgba(0,0,0,.05));padding:0 4px;border-radius:3px}
.rvb-pin{background:none;border:0}
.rvb-pin span{display:block;width:22px;height:22px;margin-top:2px;border-radius:50% 50% 50% 0;transform:rotate(-45deg);background:var(--pin);border:2px solid #fff;box-shadow:0 1px 4px rgba(0,0,0,.35)}
.rvb-pin span::after{content:"";position:absolute;left:6px;top:6px;width:6px;height:6px;border-radius:50%;background:#fff}
.rvb-popup{min-width:160px;display:flex;flex-direction:column;gap:4px;font-size:13px}
.leaflet-container .rvb-popup a.rvb-link{color:var(--rv-link,#9e1c28)}
.leaflet-container{font:inherit}
.dark .leaflet-popup-content-wrapper,.dark .leaflet-popup-tip{background:#2a2a2a;color:#e6e1e1}

/* Split down (stacked panes) */
.rv-center.rv-center-split.rv-split-down{flex-direction:column}
.rv-split-down .rv-split-handle{width:auto;height:5px;margin:-2px 0;cursor:row-resize}
.rv-split-down .rv-split-handle::after{left:0;right:0;top:2px;bottom:auto;width:auto;height:1px}
.rv-split-down .rv-split-handle:hover::after,.rv-resizing.rv-split-down .rv-split-handle::after{height:2px;top:1.5px;width:auto;left:0}
.rv-resizing-v,.rv-resizing-v *{cursor:row-resize!important}
.rv-split-down .rv-pane{min-height:0}
/* Pop-out window: just the file */
.rv-popout .rv-left,.rv-popout .rv-right,.rv-popout .rv-ribbon,.rv-popout #rv-pane-b,.rv-popout #rv-split-handle,.rv-popout #rv-left,.rv-popout #rv-right{display:none!important}
/* Menus: submenu arrow, tick, explorer flash */
.rv-menu-chev{margin-left:auto;font-size:16px!important;opacity:.6}
.rv-submenu{z-index:90}
.sidebar-file.rv-flash{animation:rv-flash 1.2s ease}
@keyframes rv-flash{0%,40%{background:color-mix(in srgb,var(--rv-accent,#7b0015) 22%,transparent)}100%{background:transparent}}

/* Explorer drag and drop */
#sidebar .rv-dragging{opacity:.45}
#sidebar .rv-drop-target,#sidebar.rv-drop-target{outline:2px solid color-mix(in srgb,var(--rv-accent,#7b0015) 60%,transparent);outline-offset:-2px;border-radius:5px;background:color-mix(in srgb,var(--rv-accent,#7b0015) 8%,transparent)}
#sidebar [data-folder].rv-flash{animation:rv-flash 1.2s ease}

/* Tab drag and drop */
.rv-tab-dragging{opacity:.45}
#tab-list>div,#rv-b-tabs>div{position:relative}
.rv-tab-drop-before::before{content:"";position:absolute;left:-2px;top:6px;bottom:6px;width:2px;border-radius:1px;background:var(--rv-accent,#7b0015);z-index:3}
#tab-list.rv-tab-drop-end>div:last-child::after,#rv-b-tabs.rv-tab-drop-end>div:last-child::after{content:"";position:absolute;right:-2px;top:6px;bottom:6px;width:2px;border-radius:1px;background:var(--rv-accent,#7b0015);z-index:3}
/* Slash command menu: hotkeys right-aligned */
.cm-tooltip-autocomplete .cm-completionDetail{margin-left:auto;padding-left:16px;font-style:normal;opacity:.6}
.cm-tooltip-autocomplete li{display:flex;align-items:center}
/* ---------- Icon font (bundled) ---------- */
@font-face{font-family:"Material Symbols Outlined";font-style:normal;font-weight:100 700;font-display:block;src:url(/assets/fonts/material-symbols-outlined.woff2) format("woff2")}
.material-symbols-outlined{font-family:"Material Symbols Outlined";font-weight:normal;font-style:normal;font-size:24px;line-height:1;letter-spacing:normal;text-transform:none;display:inline-block;white-space:nowrap;word-wrap:normal;direction:ltr;-webkit-font-feature-settings:"liga";font-feature-settings:"liga";-webkit-font-smoothing:antialiased}
/* ---------- Fonts: bundled, system or Google ---------- */
:root{--rv-f-ui:"Space Grotesk",system-ui,sans-serif;--rv-f-text:"Newsreader",Georgia,serif;--rv-f-mono:"Space Mono",ui-monospace,monospace}
html[data-rv-fonts=system]{--rv-f-ui:-apple-system,BlinkMacSystemFont,system-ui,"Segoe UI","Helvetica Neue",sans-serif;--rv-f-text:ui-serif,"Iowan Old Style",Charter,Georgia,serif;--rv-f-mono:ui-monospace,"SF Mono",Menlo,Consolas,monospace}
html[data-rv-fonts=system] .font-headline,html[data-rv-fonts=system] .font-label,html[data-rv-fonts=system] .font-display{font-family:var(--rv-f-ui)!important}
html[data-rv-fonts=system] .font-body{font-family:var(--rv-f-text)!important}
html[data-rv-fonts=system] .font-mono{font-family:var(--rv-f-mono)!important}
/* ---------- Stitch tokens ---------- */
html.rv-st{--st-primary:#7B0015;--st-primary-c:#9E1C28;--st-on-primary:#fff;--st-bg:#FCF9F9;--st-lowest:#FFFFFF;--st-low:#F6F3F3;--st-c:#F0EDED;--st-high:#EAE7E7;--st-highest:#E4E2E2;
  --st-text:#1B1B1C;--st-muted:#594140;--st-outline:#8D706F;--st-line:#E1BFBD;--st-variant:#FEDAD8;--st-success:#1F6347;--st-warning:#B4532A}
html.rv-st.dark{--st-primary:#FFB3B1;--st-primary-c:#9E1C28;--st-on-primary:#680011;--st-bg:#131314;--st-lowest:#0E0E0F;--st-low:#1B1B1C;--st-c:#1F2020;--st-high:#2A2A2A;--st-highest:#353535;
  --st-text:#E4E2E2;--st-muted:#E1BFBD;--st-outline:#A88988;--st-line:#594140;--st-variant:#594140;--st-success:#5DBB8E;--st-warning:#E39A6F}
html.rv-st .rv-classic{--rv-bg1:var(--st-bg);--rv-bg2:var(--st-low);--rv-line:var(--st-line);--rv-text:var(--st-text);--rv-muted:var(--st-muted);--rv-faint:var(--st-outline);
  --rv-hover:var(--st-high);--rv-active:var(--st-variant);--rv-link:var(--st-primary);--rv-accent:var(--rvs-accent,var(--st-primary));font-family:var(--rv-f-ui)}
html.rv-st body{background:var(--st-bg)}
html.rv-st ::-webkit-scrollbar{width:6px;height:6px}
html.rv-st ::-webkit-scrollbar-thumb{background:color-mix(in srgb,var(--st-outline) 30%,transparent);border-radius:9999px}
html.rv-st ::-webkit-scrollbar-thumb:hover{background:color-mix(in srgb,var(--st-primary) 45%,transparent)}
/* ---------- Top bar (Stitch only) ---------- */
.rv-st-top{display:none}
html.rv-st .rv-st-top{height:40px;flex:none;display:flex;align-items:center;justify-content:space-between;padding:0 10px;background:var(--st-low);border-bottom:1px solid var(--st-line);user-select:none}
.rv-st-group{display:flex;align-items:center;gap:6px}
.rv-st-divider{width:1px;height:16px;background:var(--st-line);margin:0 2px}
.rv-st-goto,.rv-st-theme{display:flex;align-items:center;gap:6px;padding:4px 8px;border-radius:4px;font-size:12px;font-weight:500;color:var(--st-muted)}
.rv-st-goto:hover,.rv-st-theme:hover{background:var(--st-high)}
.rv-st-goto .material-symbols-outlined,.rv-st-theme .material-symbols-outlined{font-size:15px}
.rv-st-goto kbd{font-family:var(--rv-f-mono);font-size:10px;padding:1px 4px;border-radius:4px;background:var(--st-c)}
.rv-st-badge{display:inline-flex;align-items:center;gap:6px;padding:2px 10px;border-radius:9999px;font-size:12px;font-weight:600;background:var(--st-variant);color:var(--st-primary)}
.rv-st-badge:hover{filter:brightness(.97)}
.rv-hex{width:14px;height:14px;flex:none}
html.rv-st .rv-st-top .rv-ib{color:var(--st-muted)}
/* Sidebars: hide per-sidebar collapse buttons (the top bar has them) and the ribbon */
html.rv-st #rv-ribbon{display:none!important}
html.rv-st .rv-side-top>.rv-ib:last-child{display:none}
.rv-tab-label{display:none}
html.rv-st .rv-left .rv-side-top{padding:6px 8px 0;height:auto;border-bottom:1px solid var(--st-line)}
html.rv-st .rv-left .rv-side-tabs{flex:1;gap:4px}
html.rv-st .rv-left .rv-side-tabs .rv-ib{flex:1;width:auto;height:auto;display:flex;align-items:center;justify-content:center;gap:6px;padding:6px 0;border-radius:4px 4px 0 0;border-bottom:2px solid transparent;font-size:12px;font-weight:500;color:var(--st-muted);background:transparent}
html.rv-st .rv-left .rv-side-tabs .rv-ib .material-symbols-outlined{font-size:15px}
html.rv-st .rv-left .rv-side-tabs .rv-ib.active{border-bottom-color:var(--st-primary);color:var(--st-primary);background:transparent}
html.rv-st .rv-left .rv-side-tabs .rv-ib:hover{background:var(--st-high)}
html.rv-st .rv-tab-label{display:inline}
html.rv-st .rv-left{width:256px}
html.rv-st .rv-right{width:288px}
html.rv-st .rv-right .rv-side-top{border-bottom:1px solid var(--st-line);height:40px}
html.rv-st #rv-right-tabs .rv-ib.active{background:var(--st-variant);color:var(--st-primary)}
.rv-right-title{display:none}
html.rv-st .rv-right-title{display:block;margin-left:auto;font-size:11px;font-weight:600;letter-spacing:.06em;text-transform:uppercase;color:var(--st-muted)}
html.rv-st .rv-right .rv-side-top>.rv-spacer{display:none}
html.rv-st #sidebar .sidebar-file{font-size:13px}
html.rv-st #sidebar .sidebar-file .truncate{font-size:13px!important}
html.rv-st #sidebar .sidebar-file.bg-light-surface-variant{background:var(--st-variant)!important;color:var(--st-primary)!important;font-weight:600!important}
html.rv-st #sidebar .folder-toggle *{font-size:13px!important;font-weight:500!important}
html.rv-st .rv-vault-bar{height:44px;padding:0 10px}
html.rv-st .rv-vault-btn{font-size:12px}
html.rv-st .rv-vault-btn .rv-hex{color:var(--st-primary)}
.rv-vault-btn .rv-hex{display:none}
html.rv-st .rv-vault-btn .rv-hex{display:block}
/* Tabs */
html.rv-st #tab-bar,html.rv-st .rv-tabbar-b{height:36px!important;padding:0 8px!important;align-items:center!important;background:var(--st-low)!important}
html.rv-st #tab-bar>.rv-ib,html.rv-st #btn-new-tab,html.rv-st .rv-tabbar-b>.rv-ib{margin-top:0!important}
html.rv-st #tab-list{height:auto!important;gap:4px}
html.rv-st #tab-list>div,html.rv-st .rv-b-tab{height:28px;min-width:0;max-width:200px;flex:0 1 auto;padding:0 6px 0 10px!important;border-radius:4px 4px 0 0!important;border-bottom:2px solid transparent!important;font-size:12px!important;gap:6px}
html.rv-st #tab-list>div.bg-light-surface-container-lowest,html.rv-st .rv-b-tab.active{background:var(--st-bg)!important;border-bottom-color:var(--st-primary)!important;color:var(--st-text)!important;font-weight:600!important;box-shadow:none!important;clip-path:none!important}
html.rv-st .rv-view-header{height:32px!important;border-bottom:1px solid color-mix(in srgb,var(--st-line) 50%,transparent)!important;font-size:12px}
html.rv-st .rv-vh-title{font-size:12px!important}
/* Note text: Newsreader for prose, Space Grotesk for headings, Space Mono for code */
html.rv-st #preview-content,html.rv-st #editor-textarea,html.rv-st .cm-content{font-family:var(--rv-f-text)!important;font-size:17px}
html.rv-st .prose-vault h1,html.rv-st .prose-vault h2,html.rv-st .prose-vault h3,html.rv-st .prose-vault h4,html.rv-st .cm-rv-h,html.rv-st .rv-inline-title,html.rv-st .rv-cm-title{font-family:var(--rv-f-ui)!important;letter-spacing:-.01em}
html.rv-st .prose-vault h3,html.rv-st .cm-rv-h3{color:var(--st-primary)}
html.rv-st code,html.rv-st pre,html.rv-st kbd,html.rv-st .cm-rv-code,html.rv-st .cm-inline-code{font-family:var(--rv-f-mono)!important}
/* Status bar: full width */
.rv-st-foot-left{display:none}
html.rv-st .rv-classic>footer{position:static!important;width:auto!important;height:28px!important;padding:0 12px!important;border:0!important;border-top:1px solid var(--st-line)!important;border-radius:0!important;background:var(--st-low)!important;color:var(--st-muted)!important;display:flex!important;justify-content:space-between!important;font-family:var(--rv-f-mono)!important;font-size:11px!important}
html.rv-st .rv-st-foot-left{display:flex;align-items:center;gap:12px;font-family:var(--rv-f-ui);font-size:11px}
.rv-st-ready{display:flex;align-items:center;gap:6px}
.rv-st-dot{width:6px;height:6px;border-radius:9999px;background:var(--st-success,#1F6347);flex:none}
.rv-st-dot.warn,html.rv-in-sandbox .rv-st-ready .rv-st-dot{background:var(--st-warning,#B4532A)}
.rv-st-chip{font-family:var(--rv-f-mono);font-size:10px;padding:0 6px;border-radius:4px;background:var(--st-c)}
.rv-st-chip[hidden]{display:none}
.rv-st-link{cursor:pointer}
.rv-st-link:hover{color:var(--st-primary,#7b0015)}
.rv-sync-btn{display:inline-flex;align-items:center;padding:1px;border-radius:4px;color:var(--st-warning,#B4532A)}
.rv-sync-btn.ok{color:var(--st-success,#1F6347)}
.rv-sync-btn[hidden]{display:none}
.rv-sync-btn:hover{background:var(--rv-hover,rgba(0,0,0,.06))}
.rv-sync-btn .material-symbols-outlined{font-size:14px}
/* Sandbox banner */
/* bottom right, above the status bar: clear of the tab bars and sidebar toolbars */
.rv-sandbox-banner{position:fixed;bottom:40px;right:16px;max-width:calc(100vw - 32px);z-index:70;display:flex;align-items:center;gap:12px;padding:10px 16px;border-radius:8px;border:1px solid var(--st-line,#E1BFBD);background:var(--st-lowest,#fff);color:var(--st-text,#1B1B1C);box-shadow:0 10px 25px -5px rgba(0,0,0,.15);font-size:12px;font-weight:500;font-family:var(--rv-f-ui)}
.dark .rv-sandbox-banner{background:#2A2A2A;border-color:#594140;color:#E4E2E2}
.rv-sb-exit{font-weight:600;color:var(--st-primary,#7B0015)}
.dark .rv-sb-exit{color:#FFB3B1}
.rv-sb-exit:hover{text-decoration:underline}
.rv-sb-close{display:flex;opacity:.7}
.rv-sb-close:hover{opacity:1}
.rv-sb-close .material-symbols-outlined{font-size:16px}
/* Help dialog and vault manager in Stitch colours */
.rv-st-logo{display:none}
.rv-logo-about{width:76px;height:76px;filter:drop-shadow(0 6px 14px rgba(123,0,21,.25))}
.rv-logo-box{width:84px;height:84px;display:flex;align-items:center;justify-content:center}
.rv-logo-box .rv-logo{width:84px;height:84px;filter:drop-shadow(0 6px 14px rgba(123,0,21,.25))}
.rv-st-badge .rv-hex,.rv-vault-btn .rv-hex{width:16px;height:16px}
.rv-vault-entry{display:flex;align-items:center;gap:6px;cursor:pointer}
.rv-ve-text{flex:1;min-width:0}
.rv-ve-x{display:flex;padding:2px;border-radius:4px;opacity:.6}
.rv-ve-x:hover{opacity:1;background:rgba(127,127,127,.18)}
.rv-ve-x .material-symbols-outlined{font-size:15px}
#about-modal button[disabled]{opacity:.45;cursor:not-allowed}
html.rv-st .rv-st-logo{display:flex;width:44px;height:44px;border-radius:10px;align-items:center;justify-content:center;background:var(--st-variant);color:var(--st-primary)}
html.rv-st .rv-st-logo .rv-hex{width:26px;height:26px}
html.rv-st .rv-st-logo-lg{width:56px;height:56px}
html.rv-st .rv-st-logo-lg .rv-hex{width:32px;height:32px}
html.rv-st #about-modal>div,html.rv-st #vault-manager-modal>div{background:var(--st-lowest)!important;color:var(--st-text)!important;border:1px solid var(--st-line);border-radius:12px!important}
html.rv-st #about-modal .text-gray-400,html.rv-st #vault-manager-modal .text-gray-400{color:var(--st-muted)!important}
html.rv-st #about-modal .bg-white\/5,html.rv-st #vault-manager-modal .bg-white\/5{background:var(--st-low)!important;border:1px solid color-mix(in srgb,var(--st-line) 70%,transparent)}
html.rv-st #about-modal button,html.rv-st #vault-manager-modal .bg-white\/10{background:var(--st-high)!important;color:var(--st-text)!important}
html.rv-st #rv-help-sandbox,html.rv-st #vault-manager-modal .bg-\[\#9E1C28\]{background:var(--st-primary)!important;color:var(--st-on-primary)!important}
html.rv-st #vault-manager-modal .border-white\/10{border-color:var(--st-line)!important}
html.rv-st #vault-manager-modal select{color:var(--st-text)!important;border-color:var(--st-line)!important}
html.rv-st #about-modal .w-3.h-3,html.rv-st #vault-manager-modal .w-3.h-3{display:none}
.rv-vault-entry{width:100%;text-align:left;padding:10px;border-radius:8px;font-size:12px}
.rv-vault-entry:hover{background:rgba(127,127,127,.12)}
.rv-vault-entry.current{background:rgba(158,28,40,.25)}
html.rv-st .rv-vault-entry.current{background:var(--st-variant);color:var(--st-primary)}
.rv-ve-name{font-weight:600}
.rv-ve-path{font-family:var(--rv-f-mono);font-size:10px;opacity:.7;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;margin-top:2px}
/* Stitch menus */
html.rv-st .rv-menu{background:var(--st-lowest);border-color:var(--st-line);font-family:var(--rv-f-ui)}
html.rv-st.dark .rv-menu{background:var(--st-high)}
/* ---------- Stacked tabs ---------- */
#rv-pane-a{position:relative}
#rv-pane-a.rv-stacked>:not(#tab-bar):not(#rv-view-header):not(#rv-spines){margin-left:var(--rv-spines)}
.rv-spines{position:absolute;left:0;bottom:0;top:84px;display:flex;z-index:4;background:var(--rv-bg2);border-right:1px solid var(--rv-line)}
html.rv-st .rv-spines{top:68px}
.rv-spine{width:36px;height:100%;padding:12px 0;display:flex;flex-direction:column;align-items:center;justify-content:space-between;gap:8px;border-right:1px solid color-mix(in srgb,var(--rv-line) 70%,transparent);color:var(--rv-muted);font-size:12px;font-weight:500;transition:background-color .16s ease,transform .16s ease}
.rv-spine:hover{background:var(--rv-hover);transform:translateX(2px)}
.rv-spine-dot{width:6px;height:6px;border-radius:9999px;background:var(--rv-faint);flex:none}
.rv-spine-title{writing-mode:vertical-rl;transform:rotate(180deg);max-height:12rem;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.rv-spine-x{font-size:14px!important;opacity:.6;border-radius:4px}
.rv-spine-x:hover{opacity:1;background:var(--rv-active)}
@keyframes rvStackSlide{from{opacity:0;transform:translateX(36px) scale(.985)}to{opacity:1;transform:none}}
#rv-pane-a.rv-stacked.rv-sliding>:not(#tab-bar):not(#rv-view-header):not(#rv-spines){animation:rvStackSlide 240ms cubic-bezier(.2,0,0,1) both;box-shadow:-8px 0 24px -10px rgba(123,0,21,.14)}
.dark #rv-pane-a.rv-stacked.rv-sliding>:not(#tab-bar):not(#rv-view-header):not(#rv-spines){box-shadow:-10px 0 28px -8px rgba(0,0,0,.55)}
@media (prefers-reduced-motion:reduce){#rv-pane-a.rv-sliding>*{animation:none!important}}
/* ---------- Bases ---------- */
.rvb-host{position:relative}
.rvb-page{flex:1;min-height:0;display:flex;flex-direction:column;overflow:hidden}
.rvb-page>div{flex:1;min-height:0;display:flex;flex-direction:column}
.rvb{--rvb-line:var(--rv-line,#e3e3e3);color:var(--rv-text,#222);font-size:14px;display:flex;flex-direction:column;min-height:0}
.rvb-toolbar{display:flex;align-items:center;gap:4px;padding:8px 14px;border-bottom:1px solid var(--rvb-line);flex:none;flex-wrap:wrap}
.rvb-toolbar .rv-spacer{flex:1}
.rvb-btn{display:inline-flex;align-items:center;gap:5px;height:28px;padding:0 9px;border-radius:6px;border:0;background:transparent;color:var(--rv-muted,#6b6b6b);font-size:13px;cursor:pointer}
.rvb-btn .material-symbols-outlined{font-size:17px}
.rvb-btn:hover{background:var(--rv-hover,rgba(0,0,0,.05));color:var(--rv-text,#222)}
.rvb-btn.on{color:var(--rv-accent,#7b0015)}
.rvb-viewbtn{color:var(--rv-text,#222);font-weight:600}
.rvb-caret{font-size:16px!important;color:var(--rv-faint,#9a9a9a)}
.rvb-new{border:1px solid var(--rvb-line)}
.rvb-results{color:var(--rv-faint,#9a9a9a);font-size:12.5px;margin-left:6px}
.rvb-search{height:28px;width:180px;padding:0 9px;border:1px solid var(--rvb-line);border-radius:6px;background:var(--rv-bg1,#fff);color:inherit;font-size:13px;outline:none}
.rvb-search:focus{border-color:var(--rv-accent,#7b0015)}
.rvb-body{flex:1;min-height:0;overflow:auto;padding:0 0 24px}
.rvb-empty{padding:40px 20px;text-align:center;color:var(--rv-faint,#9a9a9a)}
.rvb-table-wrap{overflow:auto}
.rvb-table{border-collapse:separate;border-spacing:0;table-layout:fixed;min-width:100%;width:max-content}
.rvb-table th{position:sticky;top:0;z-index:1;background:var(--rv-bg1,#fff);text-align:left;font-weight:500;font-size:12.5px;color:var(--rv-muted,#6b6b6b);height:32px;padding:0 10px;border-bottom:1px solid var(--rvb-line);border-right:1px solid var(--rvb-line);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;cursor:pointer;user-select:none}
.rvb-table th:hover{background:var(--rv-hover,rgba(0,0,0,.04))}
.rvb-th-sort{font-size:14px!important;vertical-align:-2px;margin-left:4px;color:var(--rv-accent,#7b0015)}
.rvb-resize{position:absolute;right:-3px;top:0;bottom:0;width:7px;cursor:col-resize;z-index:2}
.rvb-table th{position:sticky}
.rvb-table td{height:34px;padding:0 10px;border-bottom:1px solid var(--rvb-line);border-right:1px solid var(--rvb-line);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;vertical-align:middle}
.rvb-table tbody tr:hover td{background:var(--rv-hover,rgba(0,0,0,.03))}
.rvb-table td.rvb-editable{cursor:text}
.rvb-table td:has(.rvb-input){padding:0;box-shadow:inset 0 0 0 2px var(--rv-accent,#7b0015)}
.rvb-input{width:100%;height:33px;border:0;padding:0 10px;background:var(--rv-bg1,#fff);color:inherit;font:inherit;outline:none}
.rvb-group-row td{background:var(--rv-bg2,#f6f6f6)!important;font-weight:600;font-size:13px;height:32px}
.rvb-group-label{color:var(--rv-muted,#6b6b6b);font-weight:500;margin-right:2px}
.rvb-count{display:inline-block;margin-left:8px;padding:0 7px;border-radius:9px;background:var(--rv-hover,rgba(0,0,0,.06));color:var(--rv-muted,#6b6b6b);font-size:11.5px;font-weight:500}
.rvb-link{color:var(--rv-link,#9e1c28);text-decoration:none;cursor:pointer}
.rvb-link:hover{text-decoration:underline}
.rvb-note{font-weight:500}
.rvb-link.rv-unresolved{opacity:.6}
.rvb-pills{display:inline-flex;gap:4px;flex-wrap:nowrap}
.rvb-pill{padding:1px 8px;border-radius:10px;background:var(--rv-hover,rgba(0,0,0,.06));font-size:12.5px}
.rvb-check{accent-color:var(--rv-accent,#7b0015);cursor:pointer;vertical-align:middle}
.rvb-err{color:#c0392b;font-size:12px;cursor:help}
.rvb-group-head{padding:14px 18px 6px;font-weight:600;font-size:13px}
.rvb-cards{display:grid;grid-template-columns:repeat(auto-fill,minmax(210px,1fr));gap:12px;padding:14px 18px}
.rvb-card{border:1px solid var(--rvb-line);border-radius:10px;overflow:hidden;background:var(--rv-bg1,#fff);transition:box-shadow .12s,border-color .12s}
.rvb-card:hover{border-color:var(--rv-faint,#bbb);box-shadow:0 2px 10px rgba(0,0,0,.06)}
.rvb-card-cover{aspect-ratio:16/9;background:var(--rv-bg2,#f6f6f6)}
.rvb-card-cover img{width:100%;height:100%;object-fit:cover;display:block}
.rvb-card-body{padding:10px 12px 12px;display:flex;flex-direction:column;gap:5px}
.rvb-card-title{font-weight:600;font-size:14.5px;color:var(--rv-text,#222)}
.rvb-card-prop{display:flex;gap:8px;font-size:12.5px;min-width:0}
.rvb-card-k{color:var(--rv-faint,#9a9a9a);flex:none;max-width:45%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.rvb-card-v{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.rvb-list{list-style:none;margin:0;padding:6px 18px}
.rvb-list li{display:flex;align-items:center;gap:12px;padding:7px 4px;border-bottom:1px solid var(--rvb-line);font-size:14px}
.rvb-list li::before{content:"";width:5px;height:5px;border-radius:50%;background:var(--rv-faint,#9a9a9a);flex:none}
.rvb-list-prop{color:var(--rv-muted,#6b6b6b);font-size:12.5px}
.rvb-pop{position:fixed;z-index:9000;min-width:220px;max-width:min(560px,calc(100vw - 16px));max-height:70vh;overflow:auto;background:var(--rv-bg1,#fff);color:var(--rv-text,#222);border:1px solid var(--rv-line,#e3e3e3);border-radius:10px;box-shadow:0 10px 32px rgba(0,0,0,.16);padding:6px;font-size:13px}
.rvb-menu-item{display:flex;align-items:center;gap:9px;width:100%;padding:6px 9px;border:0;border-radius:6px;background:transparent;color:inherit;text-align:left;cursor:pointer;font-size:13px}
.rvb-menu-item .material-symbols-outlined{font-size:17px;color:var(--rv-muted,#6b6b6b)}
.rvb-menu-item:hover{background:var(--rv-hover,rgba(0,0,0,.05))}
.rvb-menu-item.danger,.rvb-menu-item.danger .material-symbols-outlined{color:#c0392b}
.rvb-check-ic{margin-left:auto;color:var(--rv-accent,#7b0015)!important}
.rvb-sep{height:1px;margin:5px 4px;background:var(--rv-line,#e3e3e3)}
.rvb-panel{padding:10px 12px;min-width:360px}
.rvb-panel-title{font-size:11.5px;font-weight:600;letter-spacing:.04em;text-transform:uppercase;color:var(--rv-faint,#9a9a9a);margin:6px 0 8px}
.rvb-panel-empty{color:var(--rv-faint,#9a9a9a);margin-bottom:6px}
.rvb-row{display:flex;align-items:center;gap:6px;margin-bottom:6px}
.rvb-sel,.rvb-val,.rvb-expr{height:28px;border:1px solid var(--rv-line,#e3e3e3);border-radius:6px;background:var(--rv-bg1,#fff);color:inherit;font-size:13px;padding:0 6px;min-width:0}
.rvb-sel.rvb-prop{flex:1.2}.rvb-sel.rvb-op{flex:1}.rvb-val{flex:1}
.rvb-expr{flex:1;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12.5px}
.rvb-expr.bad{border-color:#c0392b}
.rvb-conj{width:100%;margin-bottom:8px}
.rvb-fsec+.rvb-fsec{border-top:1px solid var(--rv-line,#e3e3e3);margin-top:8px;padding-top:4px}
.rvb-nested code{flex:1;font-size:11.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.rvb-x{flex:none;display:inline-flex;align-items:center;justify-content:center;width:26px;height:26px;border:0;border-radius:6px;background:transparent;color:var(--rv-faint,#9a9a9a);cursor:pointer}
.rvb-x:hover{background:var(--rv-hover,rgba(0,0,0,.05));color:var(--rv-text,#222)}
.rvb-x .material-symbols-outlined{font-size:16px}
.rvb-add-row{display:flex;gap:6px}
.rvb-add{display:inline-flex;align-items:center;gap:5px;padding:5px 8px;border:0;border-radius:6px;background:transparent;color:var(--rv-muted,#6b6b6b);cursor:pointer;font-size:13px}
.rvb-add:hover{background:var(--rv-hover,rgba(0,0,0,.05));color:var(--rv-text,#222)}
.rvb-add .material-symbols-outlined{font-size:17px}
.rvb-props-panel{min-width:290px}
.rvb-props-search{width:100%;margin-bottom:6px}
.rvb-props-list{max-height:46vh;overflow:auto}
.rvb-prop-row{display:flex;align-items:center;gap:8px;padding:4px 6px;border-radius:6px;cursor:pointer}
.rvb-prop-row:hover{background:var(--rv-hover,rgba(0,0,0,.05))}
.rvb-prop-row input{accent-color:var(--rv-accent,#7b0015)}
.rvb-prop-ic{font-size:16px!important;color:var(--rv-faint,#9a9a9a)}
.rvb-prop-name{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.rvb-drag{font-size:16px!important;color:var(--rv-faint,#9a9a9a);cursor:grab}
.rvb-fedit{width:22px;height:22px}
.rvb-embed,.cm-rv-codewidget-base{border:1px solid var(--rv-line,#e3e3e3);border-radius:8px;margin:10px 0;overflow:hidden;max-height:520px;display:flex;flex-direction:column}
.rvb-embed .rvb-body,.cm-rv-codewidget-base .rvb-body{padding-bottom:0}
.cm-rv-codewidget-base{white-space:normal;font-family:-apple-system,BlinkMacSystemFont,"Inter","Segoe UI",sans-serif;line-height:1.4}
</style>
</head>
<body class="bg-light-surface text-light-on-surface dark:bg-dark-surface dark:text-dark-on-surface font-headline antialiased">

<!-- ========== DESKTOP SHELL ========== -->
<div id="desktop-shell" class="h-screen flex flex-col overflow-hidden">

  <!-- Top Bar -->
  <header class="flex items-center justify-between gap-gutter-md border-b border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low px-gutter-lg h-12 shrink-0 z-20">
    <div class="flex items-center gap-gutter-lg shrink-0">
      <button id="btn-open-about" type="button" class="flex items-center gap-gutter-sm hover:opacity-80 transition-opacity">
        <div class="w-7 h-7 rounded bg-light-primary-container flex items-center justify-center shrink-0">
          <span class="material-symbols-outlined text-[16px] text-light-on-primary" style="font-variation-settings:'FILL' 1">diamond</span>
        </div>
        <span class="font-headline text-label-lg font-bold tracking-wider whitespace-nowrap">RUST VAULT</span>
      </button>
      <!-- Search: workspace mode -->
      <button id="open-quick-switcher" type="button" class="inline-flex items-center justify-between gap-gutter-lg w-56 px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant text-light-on-surface-variant dark:text-dark-on-surface-variant hover:border-light-primary transition-colors">
        <span class="inline-flex items-center gap-gutter-xs">
          <span class="material-symbols-outlined text-[16px]">search</span>
          <span class="text-body-sm">Search notes...</span>
        </span>
        <kbd class="font-mono text-mono-sm px-gutter-xs rounded-sm bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant">&#8984;K</kbd>
      </button>
      <!-- Search: graph mode (highlight) -->
      <div id="graph-search-box" hidden class="inline-flex items-center justify-between gap-gutter-sm w-60 px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant focus-within:border-dark-primary transition-colors">
        <span class="material-symbols-outlined text-[16px] text-light-on-surface-variant dark:text-dark-on-surface-variant">search</span>
        <input id="graph-search-input" type="search" placeholder="Highlight characters..." class="w-full bg-transparent border-0 p-0 font-headline text-body-sm text-light-on-surface dark:text-dark-on-surface placeholder:text-dark-on-surface-variant focus:ring-0">
        <kbd class="font-mono text-mono-sm px-gutter-xs rounded-sm bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant text-light-on-surface-variant dark:text-dark-on-surface-variant shrink-0">&#8984;K</kbd>
      </div>
    </div>
    <div class="flex items-center gap-gutter-sm shrink-0">
      <button id="btn-new-note" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-primary-container text-light-on-primary hover:bg-light-primary transition-colors whitespace-nowrap">
        <span class="material-symbols-outlined text-[16px]">add</span>
        <span class="text-label-md">New</span>
      </button>
      <button id="btn-toggle-graph" type="button" aria-pressed="false" class="inline-flex items-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant hover:border-light-primary transition-colors whitespace-nowrap">
        <span class="material-symbols-outlined text-[16px] text-light-primary-container dark:text-dark-primary">hub</span>
        <span class="text-label-md">Graph</span>
      </button>
      <button id="btn-toggle-theme" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant hover:border-light-primary transition-colors whitespace-nowrap">
        <span class="material-symbols-outlined text-[16px]">contrast</span>
        <span id="theme-label" class="text-label-md">Theme</span>
      </button>
      <button id="btn-open-settings" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant hover:border-light-primary transition-colors whitespace-nowrap">
        <span class="material-symbols-outlined text-[16px]">settings</span>
        <span class="text-label-md">Settings</span>
      </button>
      <button id="btn-open-canvas" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant hover:border-light-primary transition-colors whitespace-nowrap">
        <span class="material-symbols-outlined text-[16px]">draw</span>
        <span class="text-label-md">Canvas</span>
      </button>
      <button id="btn-open-publish" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant hover:border-light-primary transition-colors whitespace-nowrap">
        <span class="material-symbols-outlined text-[16px]">rocket_launch</span>
        <span class="text-label-md">Publish</span>
      </button>
      <button id="btn-open-sync" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant hover:border-light-primary transition-colors whitespace-nowrap">
        <span class="material-symbols-outlined text-[16px]">sync</span>
        <span class="text-label-md">Sync</span>
      </button>
    </div>
    <div id="view-mode-group" class="flex items-center gap-gutter-xs p-gutter-2xs rounded bg-light-surface-container dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant shrink-0">
      <button type="button" data-view-mode="split" aria-pressed="true" class="view-mode-btn px-gutter-sm py-gutter-2xs rounded-sm bg-light-surface-container-lowest dark:bg-dark-surface-container-high text-light-primary dark:text-dark-primary text-label-md border border-light-outline-variant dark:border-dark-outline-variant">Split</button>
      <button type="button" data-view-mode="editor" aria-pressed="false" class="view-mode-btn px-gutter-sm py-gutter-2xs rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant text-label-md">Editor</button>
      <button type="button" data-view-mode="preview" aria-pressed="false" class="view-mode-btn px-gutter-sm py-gutter-2xs rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant text-label-md">Preview</button>
    </div>
    <!-- Graph-mode close button -->
    <div id="graph-close-slot" hidden class="flex items-center gap-gutter-sm shrink-0">
      <button id="btn-close-graph-top" type="button" class="px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant font-headline text-label-md hover:border-dark-primary whitespace-nowrap">Close</button>
    </div>
  </header>

  <!-- TAB BAR -->
  <div id="tab-bar" class="h-9 border-b border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low flex items-center gap-0 overflow-x-auto shrink-0 z-10">
    <div id="tab-list" class="flex items-center h-full"></div>
    <button id="btn-new-tab" type="button" class="w-8 h-full flex items-center justify-center hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high text-light-on-surface-variant dark:text-dark-on-surface-variant shrink-0" title="New tab">
      <span class="material-symbols-outlined text-[16px]">add</span>
    </button>
  </div>

  <!-- TAB CONTEXT MENU -->
  <div id="tab-ctx-menu" hidden class="fixed z-50 w-40 rounded-lg bg-light-surface-container dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant shadow-lg py-gutter-2xs">
    <button type="button" data-tab-ctx="pin" class="w-full flex items-center gap-gutter-sm px-gutter-md py-gutter-xs hover:bg-light-surface-container-high dark:hover:bg-dark-surface-container-high text-body-sm text-left">
      <span class="material-symbols-outlined text-[14px]">push_pin</span><span id="tab-ctx-pin-label">Pin tab</span>
    </button>
    <button type="button" data-tab-ctx="close" class="w-full flex items-center gap-gutter-sm px-gutter-md py-gutter-xs hover:bg-light-surface-container-high dark:hover:bg-dark-surface-container-high text-body-sm text-left">
      <span class="material-symbols-outlined text-[14px]">close</span><span>Close tab</span>
    </button>
    <button type="button" data-tab-ctx="close-others" class="w-full flex items-center gap-gutter-sm px-gutter-md py-gutter-xs hover:bg-light-surface-container-high dark:hover:bg-dark-surface-container-high text-body-sm text-left">
      <span class="material-symbols-outlined text-[14px]">tab_close</span><span>Close others</span>
    </button>
  </div>

  <!-- NEW TAB PAGE (shown when a tab with type 'new' is active) -->
  <div id="new-tab-page" hidden class="flex-1 flex items-center justify-center bg-light-surface-container-lowest dark:bg-dark-surface">
    <div class="flex flex-col items-center gap-gutter-md">
      <button type="button" data-newtab-action="note" class="flex items-center gap-gutter-md w-56 px-gutter-lg py-gutter-sm rounded-lg bg-light-surface-container dark:bg-dark-surface-container hover:bg-light-surface-container-high dark:hover:bg-dark-surface-container-high transition-colors">
        <span class="material-symbols-outlined text-[18px] text-light-on-surface-variant dark:text-dark-on-surface-variant">edit_note</span>
        <span class="text-body-md text-light-on-surface dark:text-dark-on-surface">New note</span>
        <kbd class="ml-auto font-mono text-mono-sm px-gutter-xs rounded-sm bg-light-surface-container-low dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant text-light-on-surface-variant">&#8984;N</kbd>
      </button>
      <button type="button" data-newtab-action="base" class="flex items-center gap-gutter-md w-56 px-gutter-lg py-gutter-sm rounded-lg bg-light-surface-container dark:bg-dark-surface-container hover:bg-light-surface-container-high dark:hover:bg-dark-surface-container-high transition-colors">
        <span class="material-symbols-outlined text-[18px] text-light-on-surface-variant dark:text-dark-on-surface-variant">grid_view</span>
        <span class="text-body-md text-light-on-surface dark:text-dark-on-surface">New base</span>
      </button>
      <button type="button" data-newtab-action="sketch" hidden></button>
      <button type="button" data-newtab-action="canvas" class="flex items-center gap-gutter-md w-56 px-gutter-lg py-gutter-sm rounded-lg bg-light-surface-container dark:bg-dark-surface-container hover:bg-light-surface-container-high dark:hover:bg-dark-surface-container-high transition-colors">
        <span class="material-symbols-outlined text-[18px] text-light-on-surface-variant dark:text-dark-on-surface-variant">dashboard</span>
        <span class="text-body-md text-light-on-surface dark:text-dark-on-surface">New canvas</span>
      </button>
      <button type="button" data-newtab-action="goto" class="flex items-center gap-gutter-md w-56 px-gutter-lg py-gutter-sm rounded-lg bg-light-surface-container dark:bg-dark-surface-container hover:bg-light-surface-container-high dark:hover:bg-dark-surface-container-high transition-colors">
        <span class="material-symbols-outlined text-[18px] text-light-on-surface-variant dark:text-dark-on-surface-variant">search</span>
        <span class="text-body-md text-light-on-surface dark:text-dark-on-surface">Go to file</span>
        <kbd class="ml-auto font-mono text-mono-sm px-gutter-xs rounded-sm bg-light-surface-container-low dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant text-light-on-surface-variant">&#8984;O</kbd>
      </button>
    </div>
  </div>

  <!-- BASE / DATABASE VIEW -->
  <div id="base-view" hidden class="flex-1 flex flex-col min-h-0 bg-light-surface-container-lowest dark:bg-dark-surface">
    <div class="h-10 px-gutter-lg border-b border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low flex items-center gap-gutter-md shrink-0">
      <div class="flex items-center gap-gutter-xs">
        <span class="material-symbols-outlined text-[16px] text-light-on-surface-variant">grid_view</span>
        <span class="text-label-sm">View</span>
        <span class="material-symbols-outlined text-[12px] text-light-on-surface-variant">expand_more</span>
      </div>
      <button type="button" class="flex items-center gap-gutter-2xs text-label-sm text-light-on-surface-variant hover:text-light-on-surface"><span class="material-symbols-outlined text-[14px]">swap_vert</span>Sort</button>
      <button type="button" class="flex items-center gap-gutter-2xs text-label-sm text-light-on-surface-variant hover:text-light-on-surface"><span class="material-symbols-outlined text-[14px]">workspaces</span>Group</button>
      <button type="button" class="flex items-center gap-gutter-2xs text-label-sm text-light-on-surface-variant hover:text-light-on-surface"><span class="material-symbols-outlined text-[14px]">filter_alt</span>Filter</button>
      <button type="button" class="flex items-center gap-gutter-2xs text-label-sm text-light-on-surface-variant hover:text-light-on-surface"><span class="material-symbols-outlined text-[14px]">tune</span>Properties</button>
      <button type="button" class="flex items-center gap-gutter-2xs text-label-sm text-light-on-surface-variant hover:text-light-on-surface"><span class="material-symbols-outlined text-[14px]">search</span>Search</button>
      <button type="button" class="flex items-center gap-gutter-2xs text-label-sm text-light-on-surface-variant hover:text-light-on-surface"><span class="material-symbols-outlined text-[14px]">add</span>New</button>
      <span id="base-results-count" class="ml-auto text-label-sm text-light-on-surface-variant"></span>
    </div>
    <div class="flex-1 overflow-auto">
      <table class="w-full text-left">
        <thead>
          <tr class="border-b border-light-outline-variant dark:border-dark-outline-variant text-label-sm text-light-on-surface-variant">
            <th class="px-gutter-lg py-gutter-xs font-normal"><span class="material-symbols-outlined text-[14px] align-middle mr-1">description</span>file name</th>
          </tr>
        </thead>
        <tbody id="base-table-body" class="text-body-sm"></tbody>
      </table>
    </div>
  </div>

  <!-- WORKSPACE VIEW -->
  <div id="workspace-view" class="flex-1 flex min-h-0">
    <aside id="sidebar" aria-label="Vault navigation" class="w-56 shrink-0 border-r border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low flex flex-col overflow-y-auto p-gutter-sm gap-gutter-xs"></aside>
    <main class="flex-1 flex min-w-0 bg-light-surface-container-lowest dark:bg-dark-surface-container-lowest">
      <!-- Editor Pane -->
      <section id="pane-editor" aria-label="Markdown editor" class="flex-1 flex flex-col min-w-0 border-r border-light-outline-variant dark:border-dark-outline-variant">
        <div id="file-properties" hidden class="border-b border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container dark:bg-dark-surface-container">
          <button id="toggle-properties" type="button" class="w-full flex items-center gap-gutter-xs px-gutter-lg py-gutter-xs text-label-sm text-light-on-surface-variant hover:text-light-on-surface">
            <span class="material-symbols-outlined text-[14px]" id="prop-chevron">expand_more</span>
            <span class="uppercase tracking-wider">Properties</span>
            <span id="prop-count" class="ml-auto font-mono text-mono-sm"></span>
          </button>
          <div id="prop-entries" class="px-gutter-lg pb-gutter-sm flex flex-col gap-gutter-xs"></div>
        </div>
        <div class="h-10 px-gutter-lg border-b border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low flex items-center justify-between shrink-0">
          <div class="flex items-center gap-gutter-xs">
            <span class="material-symbols-outlined text-[15px] text-light-on-surface-variant">edit</span>
            <span class="text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Editor</span>
          </div>
          <div class="flex items-center gap-gutter-2xs">
            <button type="button" onclick="insertMd('heading')" title="Heading" class="w-7 h-7 inline-flex items-center justify-center rounded-sm text-light-on-surface-variant hover:text-light-on-surface hover:bg-light-surface-container"><span class="material-symbols-outlined text-[15px]">title</span></button>
            <button type="button" onclick="insertMd('task')" title="Task list" class="w-7 h-7 inline-flex items-center justify-center rounded-sm text-light-on-surface-variant hover:text-light-on-surface hover:bg-light-surface-container"><span class="material-symbols-outlined text-[15px]">check_box</span></button>
            <button type="button" onclick="insertMd('link')" title="Wikilink" class="w-7 h-7 inline-flex items-center justify-center rounded-sm text-light-primary-container hover:bg-light-surface-container"><span class="material-symbols-outlined text-[15px]">link</span></button>
            <button type="button" onclick="insertMd('code')" title="Code" class="w-7 h-7 inline-flex items-center justify-center rounded-sm text-light-on-surface-variant hover:text-light-on-surface hover:bg-light-surface-container"><span class="material-symbols-outlined text-[15px]">code</span></button>
          </div>
        </div>
        <div class="flex-1 flex overflow-hidden">
          <div id="line-numbers" class="select-none text-right text-light-on-surface-variant dark:text-dark-on-surface-variant font-mono text-mono-md tabular-nums py-gutter-xl pr-gutter-sm pl-gutter-md shrink-0 overflow-hidden border-r border-light-outline-variant/50 dark:border-dark-outline-variant/50" style="line-height:1.625"></div>
          <textarea id="editor-textarea" class="flex-1 bg-transparent text-light-on-surface dark:text-dark-on-surface border-0 py-gutter-xl px-gutter-lg font-mono text-mono-md focus:ring-0 placeholder:text-light-on-surface-variant" style="line-height:1.625;resize:none;outline:none" placeholder="Select a note to edit..." spellcheck="false"></textarea>
        </div>
      </section>
      <!-- Preview Pane -->
      <section id="pane-preview" aria-label="Rendered preview" class="flex-1 flex flex-col min-w-0">
        <div class="h-10 px-gutter-lg border-b border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low flex items-center justify-between shrink-0">
          <div class="flex items-center gap-gutter-xs">
            <span class="w-2 h-2 rounded-full bg-light-primary-container dark:bg-dark-primary"></span>
            <span class="text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Preview</span>
          </div>
          <div id="preview-tags" class="flex items-center gap-gutter-xs"></div>
        </div>
        <div id="preview-content" class="prose-vault flex-1 overflow-y-auto p-gutter-2xl text-light-on-surface dark:text-dark-on-surface">
          <p class="text-light-on-surface-variant font-body text-body-md">Select a note to preview</p>
        </div>
      </section>
    </main>
    <!-- RIGHT SIDEBAR -->
    <div id="right-sidebar" class="flex shrink-0">
      <div class="w-9 border-l border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low flex flex-col items-center pt-gutter-sm gap-gutter-2xs">
        <button type="button" data-right-panel="search" title="Search" class="right-panel-btn w-7 h-7 flex items-center justify-center rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container"><span class="material-symbols-outlined text-[16px]">search</span></button>
        <button type="button" data-right-panel="bookmarks" title="Bookmarks" class="right-panel-btn w-7 h-7 flex items-center justify-center rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container"><span class="material-symbols-outlined text-[16px]">bookmark</span></button>
        <button type="button" data-right-panel="tags" title="Tags" class="right-panel-btn w-7 h-7 flex items-center justify-center rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container"><span class="material-symbols-outlined text-[16px]">sell</span></button>
        <button type="button" data-right-panel="outline" title="Outline" class="right-panel-btn w-7 h-7 flex items-center justify-center rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container"><span class="material-symbols-outlined text-[16px]">format_list_bulleted</span></button>
        <button type="button" data-right-panel="backlinks" title="Backlinks" class="right-panel-btn w-7 h-7 flex items-center justify-center rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container"><span class="material-symbols-outlined text-[16px]">link</span></button>
      </div>
      <aside id="right-panel-content" hidden class="w-56 border-l border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-lowest dark:bg-dark-surface-container-lowest flex flex-col overflow-y-auto">
        <div class="h-8 px-gutter-sm border-b border-light-outline-variant dark:border-dark-outline-variant flex items-center justify-between shrink-0">
          <span id="right-panel-title" class="text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant"></span>
          <button id="btn-close-right-panel" type="button" class="w-5 h-5 flex items-center justify-center text-light-on-surface-variant hover:text-light-on-surface"><span class="material-symbols-outlined text-[14px]">close</span></button>
        </div>
        <div id="right-panel-body" class="flex-1 p-gutter-sm text-body-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">
          <p>No headings found.</p>
        </div>
      </aside>
    </div>
  </div>

  <!-- GRAPH VIEW -->
  <div id="graph-view" hidden class="flex-1 relative bg-light-surface dark:bg-dark-surface overflow-hidden">
    <!-- Stats & Filter Panel -->
    <aside id="stats-panel" class="absolute top-gutter-lg left-gutter-lg w-60 rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant p-gutter-md flex flex-col gap-gutter-md z-10"></aside>
    <!-- Concept Inspector -->
    <aside id="graph-inspector" hidden class="absolute top-gutter-lg right-gutter-lg w-64 rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant p-gutter-md flex flex-col gap-gutter-md z-10">
      <div class="flex flex-col gap-gutter-xs">
        <div class="flex items-center justify-between gap-gutter-xs">
          <span id="insp-folder" class="font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant"></span>
          <span id="insp-chars" class="font-mono text-mono-sm text-light-primary-container dark:text-dark-primary tabular-nums"></span>
        </div>
        <h2 id="insp-title" class="text-headline-sm text-light-on-surface dark:text-dark-on-surface"></h2>
        <p id="insp-desc" class="font-body text-body-sm text-light-on-surface-variant dark:text-dark-on-surface-variant"></p>
      </div>
      <div id="insp-tags" class="flex flex-wrap gap-gutter-xs"></div>
      <div class="pt-gutter-sm border-t border-light-outline-variant dark:border-dark-outline-variant flex flex-col gap-gutter-xs">
        <span class="text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Direct links</span>
        <div id="insp-links" class="flex flex-wrap gap-gutter-xs"></div>
      </div>
      <button id="insp-open" type="button" class="w-full inline-flex items-center justify-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-dark-primary-container text-light-on-primary hover:bg-light-primary transition-colors">
        <span class="text-label-md">Open note in editor</span>
      </button>
    </aside>
    <canvas id="graph-canvas"></canvas>
    <div class="absolute bottom-gutter-md left-gutter-lg flex items-center gap-gutter-md px-gutter-md py-gutter-xs rounded bg-dark-surface-container border border-dark-outline-variant font-mono text-mono-sm text-dark-on-surface-variant tabular-nums z-10">
      <span id="graph-info">0 nodes, 0 edges</span>
      <span>&middot;</span>
      <span id="graph-mode-label">Click any concept to inspect</span>
    </div>
  </div>

  <!-- SETTINGS VIEW (modal window; content rendered by the settings module) -->
  <div id="settings-view" hidden class="rvs-overlay" role="dialog" aria-modal="true" aria-labelledby="rvs-title">
    <div class="rvs-window">
      <div class="rvs-titlebar">
        <button type="button" class="rvs-close" title="Close" aria-label="Close settings"><span class="material-symbols-outlined">close</span></button>
        <span id="rvs-title">Settings</span>
      </div>
      <div class="rvs-body">
        <aside class="rvs-nav">
          <div class="rvs-search"><span class="material-symbols-outlined">search</span><input id="settings-search" type="search" placeholder="Search settings..." autocomplete="off"></div>
          <div id="rvs-nav-list"></div>
        </aside>
        <section id="rvs-content" class="rvs-content"></section>
      </div>
    </div>
  </div>

  <!-- CANVAS VIEW (Excalidraw Sketchpad) -->
  <!-- SKETCH VIEW -->
  <div id="sketch-view" hidden class="rvsk flex-1 relative overflow-hidden min-h-0"></div>
  <div id="canvas-view" hidden class="flex-1 relative canvas-grid bg-light-surface-container-lowest dark:bg-dark-surface overflow-hidden flex items-center justify-center min-h-0">
    <!-- Enhanced Excalidraw Tool Palette -->
    <div class="absolute top-gutter-lg left-1/2 -translate-x-1/2 z-30 flex flex-col items-end gap-gutter-xs">
      <nav aria-label="Drawing tools" class="flex items-center gap-gutter-2xs p-gutter-xs rounded-lg bg-light-surface-container-low dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant">
        <button type="button" data-tool="lock" aria-pressed="false" title="Keep selected tool active" class="tool-btn relative w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">lock_open</span></button>
        <span class="w-px h-5 bg-light-outline-variant dark:bg-dark-outline-variant mx-gutter-2xs" aria-hidden="true"></span>
        <button type="button" data-tool="hand" aria-pressed="false" title="Hand (Panning)" class="tool-btn relative w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">pan_tool</span></button>
        <button type="button" data-tool="select" aria-pressed="true" title="Selection (V)" class="tool-btn relative w-9 h-9 rounded flex items-center justify-center bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary border border-light-primary dark:border-dark-primary"><span class="material-symbols-outlined text-[18px]">arrow_selector_tool</span><span class="absolute bottom-0.5 right-1 font-mono text-mono-sm opacity-75">V</span></button>
        <button type="button" data-tool="rect" aria-pressed="false" title="Rectangle (R)" class="tool-btn relative w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">crop_square</span><span class="absolute bottom-0.5 right-1 font-mono text-mono-sm">R</span></button>
        <button type="button" data-tool="diamond" aria-pressed="false" title="Diamond (D)" class="tool-btn relative w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">diamond</span><span class="absolute bottom-0.5 right-1 font-mono text-mono-sm">D</span></button>
        <button type="button" data-tool="circle" aria-pressed="false" title="Ellipse (O)" class="tool-btn relative w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">circle</span><span class="absolute bottom-0.5 right-1 font-mono text-mono-sm">O</span></button>
        <button type="button" data-tool="arrow" aria-pressed="false" title="Arrow (A)" class="tool-btn relative w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">arrow_right_alt</span><span class="absolute bottom-0.5 right-1 font-mono text-mono-sm">A</span></button>
        <button type="button" data-tool="line" aria-pressed="false" title="Line (L)" class="tool-btn relative w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">horizontal_rule</span><span class="absolute bottom-0.5 right-1 font-mono text-mono-sm">L</span></button>
        <button type="button" data-tool="draw" aria-pressed="false" title="Draw (P)" class="tool-btn relative w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">draw</span><span class="absolute bottom-0.5 right-1 font-mono text-mono-sm">P</span></button>
        <button type="button" data-tool="text" aria-pressed="false" title="Text (T)" class="tool-btn relative w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">title</span><span class="absolute bottom-0.5 right-1 font-mono text-mono-sm">T</span></button>
        <button type="button" data-tool="note" aria-pressed="false" title="Insert note (N)" class="tool-btn relative w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">sticky_note_2</span><span class="absolute bottom-0.5 right-1 font-mono text-mono-sm">N</span></button>
        <button type="button" data-tool="eraser" aria-pressed="false" title="Eraser (E)" class="tool-btn relative w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">ink_eraser</span><span class="absolute bottom-0.5 right-1 font-mono text-mono-sm">E</span></button>
        <span class="w-px h-5 bg-light-outline-variant dark:bg-dark-outline-variant mx-gutter-2xs" aria-hidden="true"></span>
        <button id="btn-more-tools" type="button" aria-expanded="false" title="More tools" class="w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">more_vert</span></button>
        <span class="w-px h-5 bg-light-outline-variant dark:bg-dark-outline-variant mx-gutter-2xs" aria-hidden="true"></span>
        <button id="btn-open-library" type="button" title="Library" class="w-9 h-9 rounded flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="material-symbols-outlined text-[18px]">collections_bookmark</span></button>
      </nav>
      <!-- More Tools Dropdown -->
      <div id="more-tools-menu" hidden class="w-64 rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant p-gutter-xs flex flex-col gap-gutter-2xs">
        <button type="button" class="w-full px-gutter-sm py-gutter-xs rounded-sm flex items-center justify-between text-light-on-surface dark:text-dark-on-surface hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="inline-flex items-center gap-gutter-sm font-headline text-body-sm"><span class="material-symbols-outlined text-[16px] text-light-on-surface-variant">image</span>Insert image</span></button>
        <button type="button" class="w-full px-gutter-sm py-gutter-xs rounded-sm flex items-center justify-between text-light-on-surface dark:text-dark-on-surface hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="inline-flex items-center gap-gutter-sm font-headline text-body-sm"><span class="material-symbols-outlined text-[16px] text-light-on-surface-variant">tag</span>Frame tool</span><span class="font-mono text-mono-sm text-light-on-surface-variant">F</span></button>
        <button type="button" class="w-full px-gutter-sm py-gutter-xs rounded-sm flex items-center justify-between text-light-on-surface dark:text-dark-on-surface hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="inline-flex items-center gap-gutter-sm font-headline text-body-sm"><span class="material-symbols-outlined text-[16px] text-light-on-surface-variant">auto_fix_high</span>Draw to shape</span><span class="font-mono text-mono-sm text-light-on-surface-variant">Shift+X</span></button>
        <button type="button" class="w-full px-gutter-sm py-gutter-xs rounded-sm flex items-center justify-between text-light-on-surface dark:text-dark-on-surface hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="inline-flex items-center gap-gutter-sm font-headline text-body-sm"><span class="material-symbols-outlined text-[16px] text-light-on-surface-variant">stylus_laser_pointer</span>Laser pointer</span><span class="font-mono text-mono-sm text-light-on-surface-variant">K</span></button>
        <div class="my-gutter-2xs pt-gutter-xs border-t border-light-outline-variant dark:border-dark-outline-variant px-gutter-sm"><span class="font-headline text-label-sm uppercase tracking-wider text-light-primary-container dark:text-dark-primary">Generate</span></div>
        <button type="button" data-open-generate="text" class="w-full px-gutter-sm py-gutter-xs rounded-sm flex items-center justify-between text-light-on-surface dark:text-dark-on-surface hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="inline-flex items-center gap-gutter-sm font-headline text-body-sm"><span class="material-symbols-outlined text-[16px] text-light-primary-container dark:text-dark-primary">schema</span>Text to diagram</span><span class="px-gutter-xs py-gutter-2xs rounded-sm bg-light-primary-container text-light-on-primary font-mono text-mono-sm">AI</span></button>
        <button type="button" data-open-generate="mermaid" class="w-full px-gutter-sm py-gutter-xs rounded-sm flex items-center justify-between text-light-on-surface dark:text-dark-on-surface hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="inline-flex items-center gap-gutter-sm font-headline text-body-sm"><span class="material-symbols-outlined text-[16px] text-light-primary-container dark:text-dark-primary">account_tree</span>Mermaid to Excalidraw</span></button>
        <button type="button" data-open-generate="wireframe" class="w-full px-gutter-sm py-gutter-xs rounded-sm flex items-center justify-between text-light-on-surface dark:text-dark-on-surface hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high"><span class="inline-flex items-center gap-gutter-sm font-headline text-body-sm"><span class="material-symbols-outlined text-[16px] text-light-primary-container dark:text-dark-primary">auto_awesome</span>Wireframe to code</span><span class="px-gutter-xs py-gutter-2xs rounded-sm bg-light-primary-container text-light-on-primary font-mono text-mono-sm">AI</span></button>
      </div>
    </div>
    <!-- Left Stroke & Fill Inspector -->
    <aside aria-label="Shape properties" class="absolute top-gutter-lg left-gutter-lg w-56 rounded-lg bg-light-surface-container-low dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant p-gutter-md flex flex-col gap-gutter-md z-10">
      <div class="flex items-center justify-between pb-gutter-xs border-b border-light-outline-variant dark:border-dark-outline-variant">
        <span id="selected-element-name" class="font-mono text-mono-sm text-light-primary-container dark:text-dark-primary truncate">s2 (owner)</span>
        <span class="font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">Selected</span>
      </div>
      <div class="flex flex-col gap-gutter-xs">
        <span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Stroke</span>
        <div class="flex items-center gap-gutter-xs">
          <button type="button" data-stroke="#1B1B1C" class="prop-stroke w-6 h-6 rounded-sm bg-light-on-surface dark:bg-dark-on-surface border border-light-outline-variant dark:border-dark-outline-variant"></button>
          <button type="button" data-stroke="#7B0015" class="prop-stroke w-6 h-6 rounded-sm bg-light-primary-container dark:bg-dark-primary border-2 border-light-on-surface dark:border-dark-on-surface"></button>
          <button type="button" data-stroke="#8B4C56" class="prop-stroke w-6 h-6 rounded-sm bg-light-secondary dark:bg-dark-secondary border border-light-outline-variant dark:border-dark-outline-variant"></button>
          <button type="button" data-stroke="#005A68" class="prop-stroke w-6 h-6 rounded-sm bg-light-tertiary dark:bg-dark-tertiary border border-light-outline-variant dark:border-dark-outline-variant"></button>
        </div>
      </div>
      <div class="flex flex-col gap-gutter-xs">
        <span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Background</span>
        <div class="flex items-center gap-gutter-xs">
          <button type="button" data-fill="transparent" class="prop-fill w-6 h-6 rounded-sm bg-light-surface-container-lowest dark:bg-dark-surface border border-light-outline dark:border-dark-outline"></button>
          <button type="button" data-fill="#FEDAD8" class="prop-fill w-6 h-6 rounded-sm bg-light-surface-variant dark:bg-dark-surface-variant border-2 border-light-primary dark:border-dark-primary"></button>
          <button type="button" data-fill="#F6F3F3" class="prop-fill w-6 h-6 rounded-sm bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant"></button>
          <button type="button" data-fill="#FFFFFF" class="prop-fill w-6 h-6 rounded-sm bg-light-surface-container-lowest dark:bg-dark-tertiary-container border border-light-outline-variant dark:border-dark-outline-variant"></button>
        </div>
      </div>
      <div class="flex flex-col gap-gutter-xs">
        <span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Stroke width</span>
        <div class="grid grid-cols-3 gap-gutter-xs">
          <button type="button" data-width="1.5" class="prop-width py-gutter-xs rounded-sm bg-light-surface-container-lowest dark:bg-dark-surface text-light-on-surface-variant dark:text-dark-on-surface-variant font-mono text-mono-sm border border-light-outline-variant dark:border-dark-outline-variant">1px</button>
          <button type="button" data-width="2.5" class="prop-width py-gutter-xs rounded-sm bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-mono text-mono-sm border border-light-primary dark:border-dark-primary">2px</button>
          <button type="button" data-width="4" class="prop-width py-gutter-xs rounded-sm bg-light-surface-container-lowest dark:bg-dark-surface text-light-on-surface-variant dark:text-dark-on-surface-variant font-mono text-mono-sm border border-light-outline-variant dark:border-dark-outline-variant">4px</button>
        </div>
      </div>
      <div class="flex flex-col gap-gutter-xs">
        <span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Sloppiness</span>
        <div class="grid grid-cols-3 gap-gutter-xs">
          <button type="button" data-sloppy="none" class="prop-sloppy py-gutter-xs rounded-sm bg-light-surface-container-lowest dark:bg-dark-surface text-light-on-surface-variant dark:text-dark-on-surface-variant font-headline text-label-sm border border-light-outline-variant dark:border-dark-outline-variant">Clean</button>
          <button type="button" data-sloppy="6 3" class="prop-sloppy py-gutter-xs rounded-sm bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-sm border border-light-primary dark:border-dark-primary">Sketch</button>
          <button type="button" data-sloppy="3 3" class="prop-sloppy py-gutter-xs rounded-sm bg-light-surface-container-lowest dark:bg-dark-surface text-light-on-surface-variant dark:text-dark-on-surface-variant font-headline text-label-sm border border-light-outline-variant dark:border-dark-outline-variant">Dashed</button>
        </div>
      </div>
      <div class="flex flex-col gap-gutter-xs">
        <div class="flex items-center justify-between"><span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Opacity</span><span id="prop-opacity-val" class="font-mono text-mono-sm tabular-nums">100%</span></div>
        <input id="prop-opacity" type="range" min="20" max="100" value="100" class="w-full accent-light-primary-container">
      </div>
      <div class="pt-gutter-sm border-t border-light-outline-variant dark:border-dark-outline-variant flex items-center justify-between gap-gutter-xs">
        <button id="btn-duplicate-el" type="button" title="Duplicate" class="flex-1 py-gutter-xs rounded-sm bg-light-surface-container-lowest dark:bg-dark-surface border border-light-outline-variant dark:border-dark-outline-variant flex items-center justify-center text-light-on-surface-variant dark:text-dark-on-surface-variant hover:border-light-primary"><span class="material-symbols-outlined text-[15px]">content_copy</span></button>
        <button id="btn-delete-el" type="button" title="Delete" class="flex-1 py-gutter-xs rounded-sm bg-light-surface-container-lowest dark:bg-dark-surface border border-light-outline-variant dark:border-dark-outline-variant flex items-center justify-center text-light-error hover:bg-light-error-container"><span class="material-symbols-outlined text-[15px]">delete</span></button>
      </div>
    </aside>
    <!-- Excalidraw Diagram -->
    <div id="canvas-viewport" class="w-full h-full flex items-center justify-center transition-transform duration-150 origin-center">
      <svg id="excali-svg" viewBox="0 0 960 600" class="w-full h-full select-none" role="img" aria-label="Excalidraw diagram of Rust ownership move semantics">
        <defs>
          <marker id="excali-arrow" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M 1 1 L 9 5 L 1 9" fill="none" stroke="#9E1C28" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></marker>
          <marker id="excali-arrow-teal" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M 1 1 L 9 5 L 1 9" fill="none" stroke="#005A68" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></marker>
        </defs>
        <text x="480" y="92" text-anchor="middle" fill="#7B0015" font-size="20" font-weight="700" font-family="Space Grotesk">Rust Move Semantics &#x2014; Stack vs Heap</text>
        <path d="M 310 102 Q 480 106 650 101" fill="none" stroke="#9E1C28" stroke-width="2" stroke-linecap="round"/>
        <g class="excali-el cursor-pointer" data-el-name="s1 (moved)" transform="translate(210,165)"><rect class="excali-shape" x="0" y="0" width="210" height="145" rx="8" fill="#F6F3F3" stroke="#8D706F" stroke-width="2" stroke-dasharray="6 4"/><text x="16" y="28" fill="#594140" font-size="13" font-weight="700" font-family="Space Mono">let s1 (moved)</text><line x1="0" y1="42" x2="210" y2="42" stroke="#E1BFBD" stroke-width="1.5"/><text x="16" y="68" fill="#594140" font-size="12" font-family="Space Mono">ptr  &#x2500;&#x25B6; 0x7ffe04</text><text x="16" y="94" fill="#594140" font-size="12" font-family="Space Mono">len  :   4</text><text x="16" y="120" fill="#594140" font-size="12" font-family="Space Mono">cap  :   4</text><path d="M 12 12 L 198 134 M 198 12 L 12 134" stroke="#BA1A1A" stroke-width="1.5" stroke-opacity="0.35"/></g>
        <path d="M 426 220 Q 495 180 554 220" fill="none" stroke="#9E1C28" stroke-width="2.2" marker-end="url(#excali-arrow)"/>
        <text x="490" y="182" text-anchor="middle" fill="#9E1C28" font-size="12" font-weight="600" font-family="Space Grotesk">move ownership</text>
        <g class="excali-el cursor-pointer" data-el-name="s2 (owner)" data-selected="true" transform="translate(560,165)"><rect class="excali-shape" x="0" y="0" width="210" height="145" rx="8" fill="#FEDAD8" stroke="#7B0015" stroke-width="2.5"/><text x="16" y="28" fill="#7B0015" font-size="13" font-weight="700" font-family="Space Mono">let s2 = s1 (owner)</text><line x1="0" y1="42" x2="210" y2="42" stroke="#9E1C28" stroke-width="1.5"/><text x="16" y="68" fill="#1B1B1C" font-size="12" font-family="Space Mono">ptr  &#x2500;&#x25B6; 0x7ffe04</text><text x="16" y="94" fill="#1B1B1C" font-size="12" font-family="Space Mono">len  :   4</text><text x="16" y="120" fill="#1B1B1C" font-size="12" font-family="Space Mono">cap  :   4</text></g>
        <path d="M 665 316 Q 665 365 595 395" fill="none" stroke="#005A68" stroke-width="2.2" marker-end="url(#excali-arrow-teal)"/>
        <g class="excali-el cursor-pointer" data-el-name="Heap" transform="translate(350,395)"><rect class="excali-shape" x="0" y="0" width="260" height="92" rx="8" fill="#FFFFFF" stroke="#005A68" stroke-width="2.2"/><text x="16" y="26" fill="#00414C" font-size="12" font-weight="700" font-family="Space Mono">Heap &#xb7; 0x7ffe04</text><g transform="translate(18,40)"><rect x="0" y="0" width="48" height="36" rx="4" fill="#F6F3F3" stroke="#005A68" stroke-width="1.5"/><text x="24" y="23" text-anchor="middle" fill="#1B1B1C" font-size="13" font-family="Space Mono">'r'</text><rect x="58" y="0" width="48" height="36" rx="4" fill="#F6F3F3" stroke="#005A68" stroke-width="1.5"/><text x="82" y="23" text-anchor="middle" fill="#1B1B1C" font-size="13" font-family="Space Mono">'u'</text><rect x="116" y="0" width="48" height="36" rx="4" fill="#F6F3F3" stroke="#005A68" stroke-width="1.5"/><text x="140" y="23" text-anchor="middle" fill="#1B1B1C" font-size="13" font-family="Space Mono">'s'</text><rect x="174" y="0" width="48" height="36" rx="4" fill="#F6F3F3" stroke="#005A68" stroke-width="1.5"/><text x="198" y="23" text-anchor="middle" fill="#1B1B1C" font-size="13" font-family="Space Mono">'t'</text></g></g>
        <g class="excali-el cursor-pointer" data-el-name="Zero-cost note" transform="translate(210,400)"><rect class="excali-shape" x="0" y="0" width="110" height="82" rx="4" fill="#FEDAD8" stroke="#9E1C28" stroke-width="1.5"/><text x="12" y="24" fill="#7B0015" font-size="11" font-weight="700" font-family="Space Grotesk">Zero-cost</text><text x="12" y="42" fill="#594140" font-size="10.5" font-family="Newsreader">Only s2 calls</text><text x="12" y="58" fill="#594140" font-size="10.5" font-family="Newsreader">Drop::drop()</text></g>
        <g id="canvas-user-layer"></g>
      </svg>
    </div>
    <!-- Library Drawer -->
    <aside id="library-drawer" hidden aria-label="Excalidraw Library" class="absolute top-gutter-lg right-gutter-lg bottom-16 w-72 rounded-lg bg-light-surface-container-low dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant p-gutter-md flex flex-col gap-gutter-md z-20">
      <div class="flex items-center justify-between pb-gutter-sm border-b border-light-outline-variant dark:border-dark-outline-variant">
        <div class="flex items-center gap-gutter-xs"><span class="material-symbols-outlined text-[16px] text-light-primary-container dark:text-dark-primary">collections_bookmark</span><span class="font-headline text-label-lg font-bold">Rust Library</span></div>
        <button id="close-library-drawer" type="button" class="w-7 h-7 rounded flex items-center justify-center text-light-on-surface-variant hover:bg-light-surface-container"><span class="material-symbols-outlined text-[16px]">close</span></button>
      </div>
      <p class="font-body text-body-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">Click any Rust architecture stencil to drop it onto the canvas.</p>
      <div class="flex flex-col gap-gutter-sm overflow-y-auto">
        <button type="button" data-lib-stencil="borrow" class="p-gutter-sm rounded bg-light-surface-container-lowest dark:bg-dark-surface border border-light-outline-variant hover:border-light-primary text-left flex flex-col gap-gutter-2xs"><span class="font-headline text-label-md">&amp;mut T Borrow Box</span><span class="font-mono text-mono-sm text-light-on-surface-variant">Exclusive mutable reference</span></button>
        <button type="button" data-lib-stencil="tokio" class="p-gutter-sm rounded bg-light-surface-container-lowest dark:bg-dark-surface border border-light-outline-variant hover:border-light-primary text-left flex flex-col gap-gutter-2xs"><span class="font-headline text-label-md">Tokio MPSC Channel</span><span class="font-mono text-mono-sm text-light-on-surface-variant">Sender &#x2500;&#x25B6; Receiver&lt;Msg&gt;</span></button>
        <button type="button" data-lib-stencil="lifetime" class="p-gutter-sm rounded bg-light-surface-container-lowest dark:bg-dark-surface border border-light-outline-variant hover:border-light-primary text-left flex flex-col gap-gutter-2xs"><span class="font-headline text-label-md">Lifetime 'a Scope</span><span class="font-mono text-mono-sm text-light-on-surface-variant">Lexical region frame</span></button>
        <button type="button" data-lib-stencil="drop" class="p-gutter-sm rounded bg-light-surface-container-lowest dark:bg-dark-surface border border-light-outline-variant hover:border-light-primary text-left flex flex-col gap-gutter-2xs"><span class="font-headline text-label-md">Drop::drop(&amp;mut self)</span><span class="font-mono text-mono-sm text-light-on-surface-variant">RAII destructor callout</span></button>
      </div>
    </aside>
    <!-- Bottom-Left Zoom & Undo -->
    <div class="absolute bottom-gutter-lg left-gutter-lg z-10 flex items-center gap-gutter-sm">
      <div class="flex items-center rounded bg-light-surface-container-low dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant p-gutter-2xs">
        <button id="btn-zoom-out" type="button" class="w-8 h-8 flex items-center justify-center rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant"><span class="material-symbols-outlined text-[16px]">remove</span></button>
        <span id="zoom-label" class="px-gutter-sm font-mono text-mono-sm tabular-nums">100%</span>
        <button id="btn-zoom-in" type="button" class="w-8 h-8 flex items-center justify-center rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant"><span class="material-symbols-outlined text-[16px]">add</span></button>
      </div>
      <div class="flex items-center rounded bg-light-surface-container-low dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant p-gutter-2xs">
        <button id="btn-undo" type="button" class="w-8 h-8 flex items-center justify-center rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant"><span class="material-symbols-outlined text-[16px]">undo</span></button>
        <button id="btn-redo" type="button" class="w-8 h-8 flex items-center justify-center rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant"><span class="material-symbols-outlined text-[16px]">redo</span></button>
      </div>
    </div>
    <!-- Bottom-Right Wikilink Embed Pill -->
    <div class="absolute bottom-gutter-lg right-gutter-lg z-10 flex items-center gap-gutter-sm px-gutter-md py-gutter-xs rounded bg-light-surface-container-low dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant">
      <span class="material-symbols-outlined text-[15px] text-light-primary-container dark:text-dark-primary">link</span>
      <span class="font-mono text-mono-sm">Embedded in [[Ownership &amp; Lifetimes]]</span>
    </div>
    <!-- Generate Diagram Modal -->
    <div id="generate-modal" hidden class="fixed inset-0 z-50 flex items-center justify-center p-gutter-xl bg-light-on-surface/40 dark:bg-dark-surface-container-lowest/70">
      <div role="dialog" aria-modal="true" class="w-full max-w-4xl rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant flex flex-col overflow-hidden">
        <div class="flex items-center justify-between px-gutter-lg border-b border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low">
          <div role="tablist" class="flex items-center gap-gutter-lg">
            <button type="button" role="tab" data-gen-tab="text" aria-selected="true" class="gen-tab-btn py-gutter-md border-b-2 border-light-primary dark:border-dark-primary text-light-on-surface dark:text-dark-on-surface font-headline text-label-lg inline-flex items-center gap-gutter-xs"><span>Text to diagram</span><span class="px-gutter-xs py-gutter-2xs rounded-full bg-light-primary-container text-light-on-primary font-mono text-mono-sm">AI Beta</span></button>
            <button type="button" role="tab" data-gen-tab="mermaid" aria-selected="false" class="gen-tab-btn py-gutter-md border-b-2 border-transparent text-light-on-surface-variant font-headline text-label-lg">Mermaid</button>
            <button type="button" role="tab" data-gen-tab="wireframe" aria-selected="false" class="gen-tab-btn py-gutter-md border-b-2 border-transparent text-light-on-surface-variant font-headline text-label-lg inline-flex items-center gap-gutter-xs"><span>Wireframe to code</span><span class="px-gutter-xs py-gutter-2xs rounded-full bg-light-surface-variant text-light-primary font-mono text-mono-sm">AI</span></button>
          </div>
          <button id="close-generate-modal" type="button" class="w-8 h-8 rounded flex items-center justify-center text-light-on-surface-variant hover:bg-light-surface-container"><span class="material-symbols-outlined text-[18px]">close</span></button>
        </div>
        <div id="gen-panel-text" class="p-gutter-xl flex flex-col justify-between gap-gutter-xl min-h-[420px]">
          <div class="flex items-center justify-between">
            <div class="flex items-center gap-gutter-xs">
              <button type="button" data-prompt-preset="Rust borrow checker lifetime flow" class="px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant text-light-primary font-headline text-label-sm">Borrow checker flow</button>
              <button type="button" data-prompt-preset="Tokio async task actor sequence" class="px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant text-light-primary font-headline text-label-sm">Tokio actor sequence</button>
            </div>
          </div>
          <div class="flex flex-col items-center text-center gap-gutter-sm max-w-lg mx-auto">
            <h2 class="font-headline text-headline-md text-balance">Let's design your diagram</h2>
            <p class="font-body text-body-md text-light-on-surface-variant text-pretty">Describe the diagram you want to create, and we'll generate it for you.</p>
          </div>
          <div class="flex items-center gap-gutter-sm px-gutter-md py-gutter-sm rounded-lg bg-light-surface-container-low dark:bg-dark-surface border border-light-primary dark:border-dark-primary">
            <input id="text-to-diagram-input" type="text" placeholder="Start typing your diagram idea here..." class="w-full bg-transparent border-0 p-0 font-mono text-mono-md placeholder:text-light-on-surface-variant focus:ring-0">
            <button id="btn-run-text-gen" type="button" class="w-8 h-8 rounded-full bg-light-primary-container text-light-on-primary flex items-center justify-center shrink-0"><span class="material-symbols-outlined text-[16px]">arrow_upward</span></button>
          </div>
          <div id="text-gen-preview" hidden class="flex flex-col gap-gutter-sm">
            <div id="text-gen-diagram" class="rounded border border-light-outline-variant bg-light-surface-container-lowest p-gutter-md flex items-center justify-center overflow-auto min-h-[200px]"></div>
            <div class="flex items-center justify-center gap-gutter-sm">
              <button id="btn-text-gen-insert" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-lg py-gutter-xs rounded-full bg-light-primary text-light-on-primary font-headline text-label-md hover:opacity-90 transition-opacity"><span class="material-symbols-outlined text-[16px]">add</span>Insert</button>
              <button id="btn-text-gen-copy" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-lg py-gutter-xs rounded-full bg-light-surface-container text-light-on-surface font-headline text-label-md hover:bg-light-surface-container-high transition-colors"><span class="material-symbols-outlined text-[16px]">content_copy</span>Copy Mermaid</button>
            </div>
          </div>
        </div>
        <div id="gen-panel-mermaid" hidden class="p-gutter-lg flex flex-col gap-gutter-md">
          <p class="font-body text-body-sm text-light-on-surface-variant">Currently only Flowchart, Sequence, Class, and Entity Relationship Diagrams are supported.</p>
          <div class="grid grid-cols-2 gap-gutter-md">
            <textarea id="mermaid-editor" rows="8" class="rounded border border-light-outline-variant bg-light-surface-container-low p-gutter-md font-mono text-mono-sm leading-relaxed resize-none focus:ring-1 focus:ring-light-primary focus:border-light-primary">flowchart LR
  Start([let s1 = String::from]) --&gt; Move{Move to s2?}
  Move --&gt;|move ownership| S2[let s2 = s1]
  S2 --&gt; Drop[s2 drops Heap]</textarea>
            <div id="mermaid-preview" class="rounded border border-light-outline-variant bg-light-surface-container-lowest p-gutter-md flex items-center justify-center overflow-auto">
              <div id="mermaid-preview-content"></div>
            </div>
          </div>
          <div class="flex items-center justify-center gap-gutter-sm pt-gutter-xs">
            <button id="btn-insert-mermaid" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-lg py-gutter-xs rounded bg-light-primary-container text-light-on-primary font-headline text-label-md">Insert <span class="material-symbols-outlined text-[16px]">arrow_forward</span></button>
          </div>
        </div>
        <div id="gen-panel-wireframe" hidden class="p-gutter-lg flex flex-col gap-gutter-md">
          <p class="font-body text-body-sm text-light-on-surface-variant">Generated Rust struct &amp; ownership stub from the active sketch.</p>
          <div class="rounded border border-light-outline-variant bg-light-surface-container-low p-gutter-md font-mono text-mono-sm leading-relaxed"><pre class="whitespace-pre-wrap">fn transfer_ownership() {
    let s1 = String::from("rust"); // Heap @ 0x7ffe04
    let s2 = s1;                   // Move: s1 invalidated
    println!("Active owner: {s2}");
} // Only s2 calls Drop::drop()</pre></div>
        </div>
      </div>
    </div>
  </div>

  <!-- PUBLISH & DOCS VIEW -->
  <div id="publish-view" hidden class="flex-1 flex flex-col min-h-0 overflow-hidden">
    <!-- Publish Control Bar -->
    <div class="flex items-center justify-between gap-gutter-md border-b border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container dark:bg-dark-surface-container px-gutter-lg h-10 shrink-0">
      <div class="flex items-center gap-gutter-md min-w-0">
        <button id="btn-domain-settings" type="button" class="flex items-center gap-gutter-xs px-gutter-sm py-gutter-2xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container-low border border-light-outline-variant dark:border-dark-outline-variant hover:border-light-primary transition-colors">
          <span class="material-symbols-outlined text-[14px] text-success">public</span>
          <span id="header-domain-text" class="font-mono text-mono-sm whitespace-nowrap">docs.rustvault.dev</span>
          <span class="material-symbols-outlined text-[14px] text-light-on-surface-variant dark:text-dark-on-surface-variant">expand_more</span>
        </button>
        <span class="px-gutter-sm py-gutter-2xs rounded-full bg-light-secondary-container dark:bg-dark-secondary-container text-light-on-secondary-container dark:text-dark-on-secondary-container font-headline text-label-sm whitespace-nowrap">Live &middot; 10 notes</span>
      </div>
      <div class="flex items-center gap-gutter-sm shrink-0">
        <button id="btn-toggle-password" type="button" aria-pressed="false" class="inline-flex items-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container-low border border-light-outline-variant dark:border-dark-outline-variant hover:border-light-primary transition-colors whitespace-nowrap">
          <span id="pw-icon" class="material-symbols-outlined text-[16px]">lock_open</span>
          <span id="pw-label" class="text-label-md">Public</span>
        </button>
        <button id="btn-publish-now" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-lg py-gutter-xs rounded bg-light-primary text-light-on-primary hover:bg-light-primary-container transition-colors whitespace-nowrap">
          <span class="material-symbols-outlined text-[16px]">rocket_launch</span>
          <span id="publish-label" class="text-label-md">Publish changes</span>
        </button>
      </div>
    </div>
    <!-- Collapsible Site Settings -->
    <div id="publish-settings-bar" hidden class="border-b border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low px-gutter-lg py-gutter-md">
      <div class="max-w-5xl mx-auto flex flex-wrap items-end gap-gutter-lg">
        <label class="flex flex-col gap-gutter-2xs flex-1 min-w-[220px]">
          <span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Custom domain</span>
          <input id="input-custom-domain" type="text" value="docs.rustvault.dev" class="px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant font-mono text-mono-sm">
        </label>
        <label class="flex items-center gap-gutter-xs py-gutter-xs cursor-pointer">
          <input id="chk-seo-index" type="checkbox" checked class="rounded-sm border-light-outline text-light-primary-container focus:ring-light-primary">
          <span class="text-label-md">Allow search indexing (SEO)</span>
        </label>
        <label class="flex items-center gap-gutter-xs py-gutter-xs cursor-pointer">
          <input id="chk-show-graph" type="checkbox" checked class="rounded-sm border-light-outline text-light-primary-container focus:ring-light-primary">
          <span class="text-label-md">Show Interactive Graph</span>
        </label>
        <button id="btn-save-domain" type="button" class="px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary hover:bg-light-primary-container text-label-md">Apply</button>
      </div>
    </div>
    <!-- 3-Column Docs Layout -->
    <div class="flex-1 grid grid-cols-[260px_1fr_288px] min-h-0 overflow-hidden">
      <!-- Left Nav Tree -->
      <aside class="border-r border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low p-gutter-md flex flex-col gap-gutter-md overflow-y-auto">
        <div class="relative flex items-center">
          <span class="material-symbols-outlined text-[17px] text-light-on-surface-variant dark:text-dark-on-surface-variant absolute left-2.5 pointer-events-none">search</span>
          <input id="docs-search" type="search" placeholder="Search page or heading..." class="w-full pl-8 pr-gutter-sm py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant placeholder:text-light-on-surface-variant dark:placeholder:text-dark-on-surface-variant font-headline text-body-sm focus:border-light-primary focus:ring-1 focus:ring-light-primary">
        </div>
        <nav class="flex flex-col gap-gutter-xs overflow-y-auto" id="docs-nav-tree">
          <div class="doc-folder flex flex-col gap-gutter-2xs">
            <button type="button" data-folder-toggle class="flex items-center gap-gutter-xs px-gutter-xs py-gutter-2xs rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant hover:text-light-on-surface dark:hover:text-dark-on-surface text-left">
              <span class="folder-chevron material-symbols-outlined text-[15px]">expand_more</span>
              <span class="font-headline text-label-sm uppercase tracking-wider">Core Rust</span>
            </button>
            <div class="folder-children flex flex-col gap-gutter-2xs pl-gutter-md">
              <button type="button" data-doc="ownership" class="doc-nav-item flex items-center px-gutter-sm py-gutter-xs rounded-sm border-l-2 border-light-primary dark:border-dark-primary bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary text-left">
                <span class="font-headline text-body-sm">Ownership &amp; Lifetimes</span>
              </button>
              <button type="button" data-doc="borrow" class="doc-nav-item flex items-center px-gutter-sm py-gutter-xs rounded-sm border-l-2 border-transparent text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container text-left">
                <span class="font-headline text-body-sm">Borrow Checker Rules</span>
              </button>
              <button type="button" data-doc="pinning" class="doc-nav-item flex items-center px-gutter-sm py-gutter-xs rounded-sm border-l-2 border-transparent text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container text-left">
                <span class="font-headline text-body-sm">Pinning &amp; Unpin</span>
              </button>
            </div>
          </div>
          <div class="doc-folder flex flex-col gap-gutter-2xs">
            <button type="button" data-folder-toggle class="flex items-center gap-gutter-xs px-gutter-xs py-gutter-2xs rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant hover:text-light-on-surface dark:hover:text-dark-on-surface text-left">
              <span class="folder-chevron material-symbols-outlined text-[15px]">expand_more</span>
              <span class="font-headline text-label-sm uppercase tracking-wider">Extending Vault</span>
            </button>
            <div class="folder-children flex flex-col gap-gutter-2xs pl-gutter-md">
              <button type="button" data-doc="plugins" class="doc-nav-item flex items-center px-gutter-sm py-gutter-xs rounded-sm border-l-2 border-transparent text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container text-left">
                <span class="font-headline text-body-sm">Community plugins</span>
              </button>
              <button type="button" data-doc="snippets" class="doc-nav-item flex items-center px-gutter-sm py-gutter-xs rounded-sm border-l-2 border-transparent text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container text-left">
                <span class="font-headline text-body-sm">CSS snippets</span>
              </button>
              <button type="button" data-doc="wasm" class="doc-nav-item flex items-center px-gutter-sm py-gutter-xs rounded-sm border-l-2 border-transparent text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container text-left">
                <span class="font-headline text-body-sm">WASM Plugin security</span>
              </button>
              <button type="button" data-doc="themes" class="doc-nav-item flex items-center px-gutter-sm py-gutter-xs rounded-sm border-l-2 border-transparent text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container text-left">
                <span class="font-headline text-body-sm">Themes</span>
              </button>
            </div>
          </div>
          <div class="doc-folder flex flex-col gap-gutter-2xs">
            <button type="button" data-folder-toggle class="flex items-center gap-gutter-xs px-gutter-xs py-gutter-2xs rounded-sm text-light-on-surface-variant dark:text-dark-on-surface-variant hover:text-light-on-surface dark:hover:text-dark-on-surface text-left">
              <span class="folder-chevron material-symbols-outlined text-[15px]">expand_more</span>
              <span class="font-headline text-label-sm uppercase tracking-wider">Getting started</span>
            </button>
            <div class="folder-children flex flex-col gap-gutter-2xs pl-gutter-md">
              <button type="button" data-doc="create-vault" class="doc-nav-item flex items-center px-gutter-sm py-gutter-xs rounded-sm border-l-2 border-transparent text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container text-left">
                <span class="font-headline text-body-sm">Create a vault</span>
              </button>
              <button type="button" data-doc="link-notes" class="doc-nav-item flex items-center px-gutter-sm py-gutter-xs rounded-sm border-l-2 border-transparent text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container text-left">
                <span class="font-headline text-body-sm">Link notes</span>
              </button>
              <button type="button" data-doc="sync-devices" class="doc-nav-item flex items-center px-gutter-sm py-gutter-xs rounded-sm border-l-2 border-transparent text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container text-left">
                <span class="font-headline text-body-sm">Sync notes across devices</span>
              </button>
            </div>
          </div>
          <p id="docs-search-empty" hidden class="px-gutter-xs font-headline text-body-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">No matching pages found.</p>
        </nav>
        <div class="mt-auto pt-gutter-md border-t border-light-outline-variant dark:border-dark-outline-variant flex items-center justify-between font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">
          <span id="footer-domain-status">Domain: active</span>
          <span id="footer-seo-status">SEO: OK</span>
        </div>
      </aside>
      <!-- Center Reading Pane -->
      <main class="bg-light-surface-container-lowest dark:bg-dark-surface p-gutter-2xl flex justify-center overflow-y-auto">
        <article class="w-full max-w-prose flex flex-col gap-gutter-xl" id="doc-article">
          <header class="flex flex-col gap-gutter-sm border-b border-light-outline-variant dark:border-dark-outline-variant pb-gutter-lg">
            <div class="flex items-center gap-gutter-sm">
              <span id="doc-breadcrumb" class="font-mono text-mono-sm text-light-secondary dark:text-dark-secondary">01-Core-Rust / Ownership &amp; Lifetimes</span>
              <span id="doc-updated" class="px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-container dark:bg-dark-surface-container font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">Updated 2026-12-16</span>
            </div>
            <h1 id="doc-title" class="font-headline text-display-lg text-balance">Ownership &amp; Lifetimes</h1>
            <p id="doc-lead" class="font-body text-body-lg text-light-on-surface-variant dark:text-dark-on-surface-variant text-pretty">
              How Rust guarantees memory safety at compile time without a garbage collector, using affine ownership and lexical/non-lexical borrow scopes.
            </p>
          </header>
          <div id="doc-sections" class="flex flex-col gap-gutter-xl">
            <section class="flex flex-col gap-gutter-sm">
              <h2 class="font-headline text-headline-md">1. Borrow Checker Invariants</h2>
              <p class="font-body text-body-md text-pretty">At any point in a function, a value may have either <strong>one mutable reference</strong> (<code class="font-mono text-mono-md px-gutter-xs py-gutter-2xs rounded bg-light-surface-container dark:bg-dark-surface-container text-light-primary dark:text-dark-primary">&amp;mut T</code>) or <strong>any number of shared references</strong> (<code class="font-mono text-mono-md px-gutter-xs py-gutter-2xs rounded bg-light-surface-container dark:bg-dark-surface-container text-light-primary dark:text-dark-primary">&amp;T</code>). References must always be valid.</p>
            </section>
            <section class="flex flex-col gap-gutter-sm">
              <h2 class="font-headline text-headline-md">2. Non-Lexical Lifetimes (NLL)</h2>
              <p class="font-body text-body-md text-pretty">A borrow's lifetime ends at its last use rather than the closing brace of its enclosing block.</p>
              <pre class="p-gutter-lg rounded bg-light-surface-container-low dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant font-mono text-mono-md overflow-x-auto">fn main() {
    let mut vault = String::from("rust-vault");
    let r1 = &amp;vault;
    println!("{r1}"); // r1's lifetime ends here

    let r2 = &amp;mut vault; // Valid under NLL
    r2.push_str("-docs");
}</pre>
            </section>
            <section class="flex flex-col gap-gutter-sm">
              <h2 class="font-headline text-headline-md">3. Lifetime Elision Rules</h2>
              <p class="font-body text-body-md text-pretty">The compiler infers omitted lifetimes when a function has a single input reference or a <code class="font-mono text-mono-md px-gutter-xs py-gutter-2xs rounded bg-light-surface-container dark:bg-dark-surface-container">&amp;self</code> receiver. See <button type="button" data-doc-link="borrow" class="text-light-secondary dark:text-dark-secondary underline hover:text-light-primary">[[Borrow Checker Rules]]</button> for edge cases.</p>
            </section>
          </div>
        </article>
      </main>
      <!-- Right Rail: Graph + TOC -->
      <aside class="border-l border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low p-gutter-lg flex flex-col gap-gutter-xl overflow-y-auto">
        <div id="pub-graph-widget" class="flex flex-col gap-gutter-sm">
          <div class="flex items-center justify-between">
            <span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Interactive Graph</span>
            <button id="btn-expand-pub-graph" type="button" class="inline-flex items-center justify-center w-6 h-6 rounded text-light-on-surface-variant dark:text-dark-on-surface-variant hover:text-light-primary hover:bg-light-surface-container">
              <span class="material-symbols-outlined text-[15px]">open_in_full</span>
            </button>
          </div>
          <div class="rounded border border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-lowest dark:bg-dark-surface-container p-gutter-sm">
            <svg id="local-graph-svg" viewBox="0 0 240 160" class="w-full h-40"></svg>
          </div>
        </div>
        <div class="flex flex-col gap-gutter-sm">
          <span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">On This Page</span>
          <nav id="toc-nav" class="flex flex-col gap-gutter-xs border-l border-light-outline-variant dark:border-dark-outline-variant pl-gutter-md"></nav>
        </div>
        <div class="mt-auto pt-gutter-md border-t border-light-outline-variant dark:border-dark-outline-variant font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">
          Powered by Rust Vault Publish
        </div>
      </aside>
    </div>
    <!-- Expanded Graph Modal -->
    <div id="pub-graph-modal" hidden class="fixed inset-0 z-50 flex items-center justify-center bg-light-on-surface/40 p-gutter-xl">
      <div class="w-full max-w-2xl rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant p-gutter-lg flex flex-col gap-gutter-md">
        <div class="flex items-center justify-between border-b border-light-outline-variant dark:border-dark-outline-variant pb-gutter-sm">
          <span class="font-headline text-headline-sm">Published Vault Graph &mdash; Click any node to open</span>
          <button id="btn-close-pub-graph-modal" type="button" class="inline-flex items-center justify-center w-8 h-8 rounded text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container">
            <span class="material-symbols-outlined text-[18px]">close</span>
          </button>
        </div>
        <svg id="modal-graph-svg" viewBox="0 0 480 300" class="w-full h-72 rounded bg-light-surface-container-low dark:bg-dark-surface-container-low border border-light-outline-variant dark:border-dark-outline-variant"></svg>
      </div>
    </div>
  </div>

  <!-- SYNC & SHARED VAULTS VIEW -->
  <div id="sync-view" hidden class="flex-1 flex min-h-0 overflow-hidden"><div id="rv-git" class="rvg"></div></div>

  <!-- Status Bar -->
  <footer class="h-7 px-gutter-lg border-t border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low flex items-center justify-between font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant shrink-0">
    <div class="flex items-center gap-gutter-lg tabular-nums">
      <!-- Vault Switcher -->
      <button id="vault-switcher-btn" type="button" class="inline-flex items-center gap-gutter-xs text-light-on-surface dark:text-dark-on-surface hover:opacity-80 relative">
        <span class="material-symbols-outlined text-[14px]">diamond</span>
        <span id="vault-name-label">Vault</span>
      </button>
      <span class="inline-flex items-center gap-gutter-xs">
        <span class="material-symbols-outlined text-[12px]">help_outline</span>
      </span>
      <span class="inline-flex items-center gap-gutter-xs">
        <span class="material-symbols-outlined text-[12px]">settings</span>
      </span>
    </div>
    <div class="flex items-center gap-gutter-md tabular-nums">
      <span id="status-backlinks">0 backlinks</span>
      <span class="material-symbols-outlined text-[12px]">edit</span>
      <span id="status-words">0 words</span>
      <span id="status-chars">0 characters</span>
      <span id="status-file" class="hidden"></span>
      <span id="status-save" class="text-light-primary-container dark:text-dark-primary font-bold"></span>
      <span id="status-view">Split View &middot; UTF-8</span>
    </div>
  </footer>
  <!-- VAULT SWITCHER POPUP -->
  <div id="vault-switcher-popup" hidden class="fixed bottom-8 left-4 z-50 w-48 rounded-lg bg-light-surface-container dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant shadow-lg py-gutter-xs">
    <button type="button" data-vault-action="current" class="w-full flex items-center gap-gutter-sm px-gutter-md py-gutter-xs hover:bg-light-surface-container-high dark:hover:bg-dark-surface-container-high text-body-sm text-left">
      <span class="material-symbols-outlined text-[14px] text-light-primary dark:text-dark-primary">check</span>
      <span id="vault-popup-name">Vault</span>
    </button>
    <div class="border-t border-light-outline-variant dark:border-dark-outline-variant my-gutter-2xs"></div>
    <button type="button" data-vault-action="manage" class="w-full flex items-center gap-gutter-sm px-gutter-md py-gutter-xs hover:bg-light-surface-container-high dark:hover:bg-dark-surface-container-high text-body-sm text-left">
      <span class="w-[14px]"></span>
      <span>Manage vaults...</span>
    </button>
  </div>
</div>

<!-- ABOUT DIALOG -->
<div id="about-modal" hidden class="fixed inset-0 z-[60] flex items-center justify-center p-gutter-xl bg-light-on-surface/50 dark:bg-black/60" onclick="if(event.target===this)this.hidden=true">
  <div class="w-full max-w-md rounded-2xl bg-[#1e1e2e] text-white flex flex-col overflow-hidden shadow-2xl">
    <div class="flex items-center gap-gutter-xs px-gutter-lg pt-gutter-md">
      <div class="w-3 h-3 rounded-full bg-[#ff5f57]"></div>
      <div class="w-3 h-3 rounded-full bg-[#febc2e]"></div>
      <div class="w-3 h-3 rounded-full bg-[#6b7280]"></div>
    </div>
    <div class="flex flex-col items-center gap-gutter-sm pt-gutter-xl pb-gutter-lg">
      <svg viewBox="0 0 80 80" class="w-16 h-16"><defs><linearGradient id="rv-grad" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#ff6b6b"/><stop offset="100%" stop-color="#7B0015"/></linearGradient></defs><polygon points="40,8 72,40 40,72 8,40" fill="url(#rv-grad)" rx="4"/><text x="40" y="46" text-anchor="middle" fill="white" font-size="20" font-weight="bold" font-family="Space Grotesk">RV</text></svg>
      <h2 class="text-xl font-bold tracking-wide" style="font-family:'Space Grotesk'">Rust Vault</h2>
      <p class="text-sm text-gray-400 rv-version-label"></p>
    </div>
    <div class="flex flex-col gap-gutter-xs px-gutter-xl pb-gutter-xl">
      <div class="flex items-center gap-gutter-md p-gutter-md rounded-xl bg-white/5 hover:bg-white/10 transition-colors">
        <span class="material-symbols-outlined text-[28px] text-gray-400">code</span>
        <div class="flex-1 min-w-0">
          <div class="font-semibold text-sm">GitHub repository</div>
          <div class="text-xs text-gray-400">View the source code and contribute.</div>
        </div>
        <button type="button" class="px-gutter-md py-gutter-2xs rounded-md bg-white/10 text-sm font-medium hover:bg-white/20 transition-colors">Visit</button>
      </div>
      <div class="flex items-center gap-gutter-md p-gutter-md rounded-xl bg-white/5 hover:bg-white/10 transition-colors">
        <span class="material-symbols-outlined text-[28px] text-gray-400">menu_book</span>
        <div class="flex-1 min-w-0">
          <div class="font-semibold text-sm">Docs</div>
          <div class="text-xs text-gray-400">Read the official Rust Vault documentation.</div>
        </div>
        <button type="button" class="px-gutter-md py-gutter-2xs rounded-md bg-white/10 text-sm font-medium hover:bg-white/20 transition-colors">Visit</button>
      </div>
      <div class="flex items-center gap-gutter-md p-gutter-md rounded-xl bg-white/5 hover:bg-white/10 transition-colors">
        <span class="material-symbols-outlined text-[28px] text-gray-400">forum</span>
        <div class="flex-1 min-w-0">
          <div class="font-semibold text-sm">Community</div>
          <div class="text-xs text-gray-400">Join the community for help and discussion.</div>
        </div>
        <button type="button" class="px-gutter-md py-gutter-2xs rounded-md bg-white/10 text-sm font-medium hover:bg-white/20 transition-colors">Join</button>
      </div>
      <div class="flex items-center gap-gutter-md p-gutter-md rounded-xl bg-white/5 hover:bg-white/10 transition-colors">
        <span class="material-symbols-outlined text-[28px] text-gray-400">science</span>
        <div class="flex-1 min-w-0">
          <div class="font-semibold text-sm">Sandbox vault</div>
          <div class="text-xs text-gray-400">Play around and experiment with features. Changes will not be saved.</div>
        </div>
        <button type="button" class="px-gutter-md py-gutter-2xs rounded-md bg-white/10 text-sm font-medium hover:bg-white/20 transition-colors">Open</button>
      </div>
    </div>
  </div>
</div>

<!-- COMMAND PALETTE -->
<div id="cmd-palette" hidden class="fixed inset-0 z-[55] flex items-start justify-center pt-20 bg-light-on-surface/30 dark:bg-black/50" onclick="if(event.target===this)this.hidden=true">
  <div class="w-full max-w-lg rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant shadow-xl flex flex-col overflow-hidden">
    <div class="flex items-center gap-gutter-sm px-gutter-md py-gutter-sm border-b border-light-outline-variant dark:border-dark-outline-variant">
      <span class="material-symbols-outlined text-[16px] text-light-on-surface-variant">terminal</span>
      <input id="cmd-input" type="text" placeholder="Type a command..." class="flex-1 bg-transparent border-0 p-0 font-headline text-body-md focus:ring-0 placeholder:text-light-on-surface-variant">
    </div>
    <div id="cmd-list" class="max-h-80 overflow-y-auto p-gutter-xs flex flex-col gap-gutter-2xs"></div>
  </div>
</div>

<!-- VAULT MANAGER DIALOG -->
<div id="vault-manager-modal" hidden class="fixed inset-0 z-[60] flex items-center justify-center p-gutter-xl bg-light-on-surface/50 dark:bg-black/60" onclick="if(event.target===this)this.hidden=true">
  <div class="w-full max-w-2xl rounded-2xl bg-[#1e1e2e] text-white flex overflow-hidden shadow-2xl" style="min-height:420px">
    <div class="w-56 border-r border-white/10 p-gutter-md flex flex-col gap-gutter-md">
      <div class="flex items-center gap-gutter-xs px-gutter-xs pt-gutter-xs">
        <span class="w-3 h-3 rounded-full bg-red-500"></span>
        <span class="w-3 h-3 rounded-full bg-yellow-500"></span>
        <span class="w-3 h-3 rounded-full bg-gray-500"></span>
      </div>
      <div id="vault-list" class="flex flex-col gap-gutter-xs mt-gutter-md">
        <div class="p-gutter-sm rounded-md bg-white/10">
          <div id="vault-list-name" class="font-semibold text-sm">Vault</div>
          <div id="vault-list-path" class="text-xs text-gray-400 truncate"></div>
        </div>
      </div>
    </div>
    <div class="flex-1 flex flex-col items-center justify-center gap-gutter-xl p-gutter-xl">
      <div class="flex flex-col items-center gap-gutter-sm">
        <div class="w-20 h-20 rounded-xl bg-gradient-to-br from-[#9E1C28] to-[#7B0015] flex items-center justify-center">
          <span class="material-symbols-outlined text-[40px] text-white" style="font-variation-settings:'FILL' 1">diamond</span>
        </div>
        <h2 class="text-2xl font-bold">Rust Vault</h2>
        <p class="text-sm text-gray-400 rv-version-label"></p>
      </div>
      <div class="w-full max-w-sm flex flex-col gap-gutter-sm">
        <div class="flex items-center justify-between p-gutter-sm rounded-lg bg-white/5">
          <div><div class="font-semibold text-sm">Create new vault</div><div class="text-xs text-gray-400">Create a new vault under a folder.</div></div>
          <button type="button" class="px-gutter-lg py-gutter-2xs rounded-md bg-[#9E1C28] text-sm font-medium hover:bg-[#7B0015] transition-colors">Create</button>
        </div>
        <div class="flex items-center justify-between p-gutter-sm rounded-lg bg-white/5">
          <div><div class="font-semibold text-sm">Open folder as vault</div><div class="text-xs text-gray-400">Choose an existing folder of Markdown files.</div></div>
          <button type="button" class="px-gutter-lg py-gutter-2xs rounded-md bg-white/10 text-sm font-medium hover:bg-white/20 transition-colors">Open</button>
        </div>
        <div class="flex items-center justify-between p-gutter-sm rounded-lg bg-white/5">
          <div><div class="font-semibold text-sm">Open vault from Rust Vault Sync</div><div class="text-xs text-gray-400">Set up a synced vault with existing remote vault.</div></div>
          <button type="button" class="px-gutter-lg py-gutter-2xs rounded-md bg-white/10 text-sm font-medium hover:bg-white/20 transition-colors">Sign in</button>
        </div>
      </div>
      <div class="flex items-center gap-gutter-sm text-sm text-gray-400 mt-auto">
        <span class="material-symbols-outlined text-[14px]">help_outline</span>
        <select class="bg-transparent border border-white/10 rounded px-gutter-sm py-gutter-2xs text-sm text-gray-300">
          <option>English</option>
        </select>
      </div>
    </div>
  </div>
</div>

<!-- ========== MOBILE SHELL ========== -->
<div id="mobile-shell" class="h-screen flex flex-col overflow-hidden">
  <header id="m-header" class="sticky top-0 z-20 flex items-center justify-between gap-gutter-sm border-b border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low px-gutter-md h-12 shrink-0">
    <div class="flex items-center gap-gutter-sm min-w-0">
      <button id="m-open-drawer" type="button" class="inline-flex items-center justify-center w-9 h-9 rounded text-light-on-surface-variant hover:bg-light-surface-container">
        <span class="material-symbols-outlined text-[20px]">menu</span>
      </button>
      <div class="flex items-center gap-gutter-xs min-w-0">
        <div class="w-6 h-6 rounded bg-light-primary-container flex items-center justify-center shrink-0">
          <span class="material-symbols-outlined text-[14px] text-light-on-primary" style="font-variation-settings:'FILL' 1">diamond</span>
        </div>
        <span class="text-label-md font-bold tracking-wider truncate">RUST VAULT</span>
      </div>
    </div>
    <div id="m-mode-switcher" class="flex items-center gap-gutter-2xs p-gutter-2xs rounded bg-light-surface-container dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant shrink-0">
      <button type="button" data-m-mode="preview" class="m-mode-btn px-gutter-sm py-gutter-2xs rounded-sm bg-light-surface-container-lowest text-light-primary text-label-sm border border-light-outline-variant" aria-pressed="true">Preview</button>
      <button type="button" data-m-mode="editor" class="m-mode-btn px-gutter-sm py-gutter-2xs rounded-sm text-light-on-surface-variant text-label-sm" aria-pressed="false">Editor</button>
    </div>
    <!-- Graph mode pills (shown when in graph) -->
    <div id="m-graph-pills" hidden class="flex items-center gap-gutter-xs shrink-0">
      <button id="m-toggle-flow" type="button" aria-pressed="true" class="inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-2xs rounded bg-light-surface-variant dark:bg-dark-surface-variant border border-light-primary dark:border-dark-primary text-light-primary dark:text-dark-primary font-headline text-label-sm">
        <span class="material-symbols-outlined text-[14px]">animation</span><span>Flow</span>
      </button>
      <button id="m-toggle-chars" type="button" aria-pressed="true" class="inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-2xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant text-light-on-surface dark:text-dark-on-surface font-headline text-label-sm">
        <span class="font-mono text-mono-sm">c</span><span>Chars</span>
      </button>
    </div>
  </header>

  <!-- Mobile graph search & cluster bar -->
  <section id="m-graph-bar" hidden class="border-b border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low px-gutter-md py-gutter-sm flex flex-col gap-gutter-sm shrink-0">
    <div class="flex items-center gap-gutter-sm px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant focus-within:border-dark-primary">
      <span class="material-symbols-outlined text-[16px] text-light-on-surface-variant dark:text-dark-on-surface-variant">search</span>
      <input id="m-graph-search" type="search" placeholder="Highlight characters..." class="w-full bg-transparent border-0 p-0 font-headline text-body-sm text-light-on-surface dark:text-dark-on-surface placeholder:text-dark-on-surface-variant focus:ring-0">
    </div>
    <div class="flex items-center justify-between gap-gutter-xs">
      <div id="m-cluster-filters" class="flex items-center gap-gutter-xs overflow-x-auto"></div>
      <span id="m-graph-count" class="font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant tabular-nums shrink-0"></span>
    </div>
  </section>

  <main class="flex-1 bg-light-surface-container-lowest dark:bg-dark-surface-container-lowest flex flex-col min-h-0">
    <div id="m-preview" class="flex-1 overflow-y-auto px-gutter-lg py-gutter-xl prose-vault text-light-on-surface dark:text-dark-on-surface">
      <p class="text-light-on-surface-variant font-body text-body-md">Select a note to preview</p>
    </div>
    <div id="m-editor" hidden class="flex-1 overflow-y-auto p-gutter-lg">
      <textarea id="m-editor-ta" class="w-full h-full font-mono text-mono-md bg-transparent border-0 resize-none focus:ring-0" style="line-height:1.625" spellcheck="false" placeholder="Select a note to edit..."></textarea>
    </div>
    <div id="m-graph" hidden class="flex-1 relative bg-light-surface dark:bg-dark-surface flex flex-col p-gutter-md min-h-0">
      <div class="flex-1 flex items-center justify-center min-h-0">
        <canvas id="m-graph-canvas" class="w-full h-full"></canvas>
      </div>
      <!-- Bottom concept inspector card -->
      <section id="m-graph-inspector" class="mt-gutter-sm rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant p-gutter-md flex flex-col gap-gutter-sm shrink-0">
        <div class="flex items-center justify-between gap-gutter-xs">
          <span id="m-insp-folder" class="font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant"></span>
          <span id="m-insp-chars" class="font-mono text-mono-sm text-light-primary-container dark:text-dark-primary tabular-nums"></span>
        </div>
        <div class="flex items-start justify-between gap-gutter-sm">
          <div class="flex flex-col gap-gutter-2xs min-w-0">
            <h1 id="m-insp-title" class="font-headline text-headline-sm text-light-on-surface dark:text-dark-on-surface">Select a node</h1>
            <p id="m-insp-desc" class="font-body text-body-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">Tap any concept to inspect it</p>
          </div>
        </div>
        <div class="flex items-center justify-between gap-gutter-sm pt-gutter-xs">
          <div id="m-insp-tags" class="flex items-center gap-gutter-xs"></div>
          <button id="m-insp-open" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-primary-container dark:bg-dark-primary-container text-light-on-primary font-headline text-label-md shrink-0">
            <span>Open note</span>
            <span class="material-symbols-outlined text-[15px]">arrow_forward</span>
          </button>
        </div>
      </section>
    </div>
    <!-- Mobile Quick Switcher (full screen) -->
    <div id="m-quick-switcher" hidden class="flex-1 flex flex-col min-h-0">
      <div class="border-b border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low px-gutter-md py-gutter-sm flex flex-col gap-gutter-sm shrink-0">
        <div class="flex items-center gap-gutter-sm">
          <button id="m-qs-back" type="button" class="inline-flex items-center justify-center w-9 h-9 rounded text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container shrink-0">
            <span class="material-symbols-outlined text-[20px]">arrow_back</span>
          </button>
          <div class="flex-1 flex items-center gap-gutter-sm px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-primary dark:border-dark-primary">
            <span class="material-symbols-outlined text-[16px] text-light-primary dark:text-dark-primary">search</span>
            <input id="m-qs-input" type="search" placeholder="Jump to note, tag, or command..." class="w-full bg-transparent border-0 p-0 font-headline text-body-sm text-light-on-surface dark:text-dark-on-surface placeholder:text-dark-on-surface-variant focus:ring-0">
            <button id="m-qs-clear" type="button" class="text-light-on-surface-variant dark:text-dark-on-surface-variant"><span class="material-symbols-outlined text-[16px]">close</span></button>
          </div>
        </div>
        <div class="flex items-center justify-between gap-gutter-xs">
          <div class="flex items-center gap-gutter-xs">
            <button type="button" data-m-scope="all" aria-pressed="true" class="m-scope-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-primary-container dark:bg-dark-primary-container text-light-on-primary font-headline text-label-sm">All</button>
            <button type="button" data-m-scope="notes" aria-pressed="false" class="m-scope-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-sm">Notes</button>
            <button type="button" data-m-scope="tags" aria-pressed="false" class="m-scope-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-sm">Tags</button>
            <button type="button" data-m-scope="commands" aria-pressed="false" class="m-scope-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-sm">Commands</button>
          </div>
          <span id="m-qs-count" class="font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant tabular-nums">FTS5</span>
        </div>
      </div>
      <div id="m-qs-results" class="flex-1 overflow-y-auto px-gutter-md py-gutter-md flex flex-col gap-gutter-lg min-h-0"></div>
      <footer class="sticky bottom-0 z-20 border-t border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low px-gutter-md py-gutter-sm flex items-center justify-between gap-gutter-sm shrink-0">
        <button id="m-qs-theme" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-xs rounded bg-light-surface-container dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant font-headline text-label-sm text-light-on-surface dark:text-dark-on-surface">
          <span class="material-symbols-outlined text-[15px]">contrast</span><span>Theme</span>
        </button>
        <button id="m-qs-open" type="button" class="flex-1 inline-flex items-center justify-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-primary-container dark:bg-dark-primary-container text-light-on-primary font-headline text-label-md">
          <span id="m-qs-open-label">Select a note</span>
          <span class="material-symbols-outlined text-[16px]">arrow_forward</span>
        </button>
      </footer>
    </div>
    <!-- Mobile Settings (full screen) -->
    <div id="m-settings" hidden class="flex-1 flex flex-col min-h-0 overflow-y-auto">
      <div class="px-gutter-md py-gutter-lg flex flex-col gap-gutter-xl">
        <section class="rounded-lg bg-light-surface-container-low dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant p-gutter-md flex items-center justify-between gap-gutter-sm">
          <div class="flex flex-col gap-gutter-2xs">
            <span class="font-headline text-label-lg font-bold text-light-on-surface dark:text-dark-on-surface">rust-vault</span>
            <span class="font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant tabular-nums" id="m-settings-info"></span>
          </div>
          <span class="px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-mono text-mono-sm">Indexed</span>
        </section>
        <div class="flex items-center gap-gutter-xs overflow-x-auto">
          <button type="button" data-mset-cat="all" aria-pressed="true" class="mset-cat-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-primary-container dark:bg-dark-primary-container text-light-on-primary font-headline text-label-sm shrink-0">All</button>
          <button type="button" data-mset-cat="editor" aria-pressed="false" class="mset-cat-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-sm shrink-0">Editor</button>
          <button type="button" data-mset-cat="plugins" aria-pressed="false" class="mset-cat-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-sm shrink-0">Plugins</button>
          <button type="button" data-mset-cat="maintenance" aria-pressed="false" class="mset-cat-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-sm shrink-0">Index</button>
        </div>
        <section data-mset-section="editor" class="flex flex-col gap-gutter-sm">
          <h2 class="font-headline text-label-sm uppercase tracking-wider text-light-primary-container dark:text-dark-primary">Editor &amp; Markdown</h2>
          <div class="rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant divide-y divide-light-outline-variant/60 dark:divide-dark-outline-variant/60">
            <label class="p-gutter-md flex items-center justify-between gap-gutter-md cursor-pointer"><div class="flex flex-col gap-gutter-2xs"><span class="font-headline text-label-lg text-light-on-surface dark:text-dark-on-surface">Live Preview &amp; Split View</span><span class="font-body text-body-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">Render wikilinks and callouts inline</span></div><input type="checkbox" checked class="rounded-sm border-light-outline text-light-primary-container focus:ring-light-primary shrink-0"></label>
            <label class="p-gutter-md flex items-center justify-between gap-gutter-md cursor-pointer"><div class="flex flex-col gap-gutter-2xs"><span class="font-headline text-label-lg text-light-on-surface dark:text-dark-on-surface">Line numbers &amp; char count</span><span class="font-body text-body-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">Show gutter numbers and live metrics</span></div><input type="checkbox" checked class="rounded-sm border-light-outline text-light-primary-container focus:ring-light-primary shrink-0"></label>
          </div>
        </section>
        <section data-mset-section="plugins" class="flex flex-col gap-gutter-sm">
          <div class="flex items-center justify-between"><h2 class="font-headline text-label-sm uppercase tracking-wider text-light-primary-container dark:text-dark-primary">Active Plugins</h2><span class="font-mono text-mono-sm text-light-on-surface-variant tabular-nums">4 enabled</span></div>
          <div class="flex flex-col gap-gutter-sm">
            <label class="p-gutter-md rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant flex items-center justify-between gap-gutter-md cursor-pointer"><div class="flex flex-col gap-gutter-2xs"><span class="font-headline text-label-lg text-light-on-surface dark:text-dark-on-surface">Knowledge Graph</span><span class="font-body text-body-sm text-light-on-surface-variant">Animated force-directed concept graph</span></div><input type="checkbox" checked class="rounded-sm border-light-outline text-light-primary-container focus:ring-light-primary shrink-0"></label>
            <label class="p-gutter-md rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant flex items-center justify-between gap-gutter-md cursor-pointer"><div class="flex flex-col gap-gutter-2xs"><span class="font-headline text-label-lg text-light-on-surface dark:text-dark-on-surface">Spatial Canvas</span><span class="font-body text-body-sm text-light-on-surface-variant">Infinite dot-grid board</span></div><input type="checkbox" checked class="rounded-sm border-light-outline text-light-primary-container focus:ring-light-primary shrink-0"></label>
            <label class="p-gutter-md rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant flex items-center justify-between gap-gutter-md cursor-pointer"><div class="flex flex-col gap-gutter-2xs"><span class="font-headline text-label-lg text-light-on-surface dark:text-dark-on-surface">Rust-Analyzer Snippets</span><span class="font-mono text-mono-sm text-light-on-surface-variant">v1.4.2 · WASM</span></div><input type="checkbox" checked class="rounded-sm border-light-outline text-light-primary-container focus:ring-light-primary shrink-0"></label>
            <label class="p-gutter-md rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant flex items-center justify-between gap-gutter-md cursor-pointer"><div class="flex flex-col gap-gutter-2xs"><span class="font-headline text-label-lg text-light-on-surface dark:text-dark-on-surface">Backlinks &amp; Transclusion</span><span class="font-mono text-mono-sm text-light-on-surface-variant">Core · Always on</span></div><input type="checkbox" checked class="rounded-sm border-light-outline text-light-primary-container focus:ring-light-primary shrink-0"></label>
          </div>
        </section>
        <section data-mset-section="maintenance" class="pt-gutter-md border-t border-light-outline-variant dark:border-dark-outline-variant flex flex-col gap-gutter-sm">
          <div class="flex flex-col gap-gutter-2xs"><span class="font-headline text-label-lg text-light-on-surface dark:text-dark-on-surface">Rebuild SQLite FTS5 Index</span><span class="font-body text-body-sm text-light-on-surface-variant">Re-scan all markdown files and backlink edges</span></div>
          <button type="button" class="w-full py-gutter-xs rounded border border-light-error dark:border-dark-error text-light-error dark:text-dark-error hover:bg-light-error-container font-headline text-label-md">Rebuild index</button>
        </section>
      </div>
      <footer class="sticky bottom-0 z-20 mt-auto border-t border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low px-gutter-md py-gutter-sm flex items-center justify-between gap-gutter-sm shrink-0">
        <button id="m-settings-theme" type="button" class="inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-xs rounded bg-light-surface-container dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant font-headline text-label-sm text-light-on-surface dark:text-dark-on-surface"><span class="material-symbols-outlined text-[15px]">contrast</span><span>Theme</span></button>
        <button id="m-settings-browse" type="button" class="flex-1 inline-flex items-center justify-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-primary-container dark:bg-dark-primary-container text-light-on-primary font-headline text-label-md">Browse WASM plugins</button>
      </footer>
    </div>
  </main>
  <nav id="m-dock" class="sticky bottom-0 z-20 border-t border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container-low dark:bg-dark-surface-container-low px-gutter-sm py-gutter-xs flex items-center justify-around shrink-0">
    <button id="m-dock-vault" type="button" class="flex flex-col items-center gap-gutter-2xs px-gutter-md py-gutter-xs text-light-primary-container dark:text-dark-primary">
      <span class="material-symbols-outlined text-[20px]">folder_open</span>
      <span class="text-label-sm">Vault</span>
    </button>
    <button id="m-dock-search" type="button" class="flex flex-col items-center gap-gutter-2xs px-gutter-md py-gutter-xs text-light-on-surface-variant">
      <span class="material-symbols-outlined text-[20px]">search</span>
      <span class="text-label-sm">Search</span>
    </button>
    <button id="m-dock-new" type="button" class="flex items-center justify-center w-10 h-10 rounded-full bg-light-primary-container text-light-on-primary" aria-label="New note">
      <span class="material-symbols-outlined text-[22px]">add</span>
    </button>
    <button id="m-dock-graph" type="button" class="flex flex-col items-center gap-gutter-2xs px-gutter-md py-gutter-xs text-light-on-surface-variant">
      <span class="material-symbols-outlined text-[20px]">hub</span>
      <span class="text-label-sm">Graph</span>
    </button>
    <button id="m-dock-theme" type="button" class="flex flex-col items-center gap-gutter-2xs px-gutter-md py-gutter-xs text-light-on-surface-variant">
      <span class="material-symbols-outlined text-[20px]">contrast</span>
      <span class="text-label-sm">Theme</span>
    </button>
  </nav>
  <!-- Drawer -->
  <div id="m-drawer" hidden class="fixed inset-0 z-50 flex">
    <div id="m-drawer-backdrop" class="fixed inset-0 bg-light-on-surface/30 dark:bg-black/50"></div>
    <aside class="relative w-72 max-w-[85vw] bg-light-surface-container-low dark:bg-dark-surface-container-low border-r border-light-outline-variant p-gutter-md flex flex-col gap-gutter-md z-10 min-h-screen overflow-y-auto">
      <div class="flex items-center justify-between pb-gutter-sm border-b border-light-outline-variant">
        <span class="text-label-lg font-bold">RUST VAULT</span>
        <button id="m-close-drawer" type="button" class="w-8 h-8 inline-flex items-center justify-center rounded text-light-on-surface-variant">
          <span class="material-symbols-outlined text-[18px]">close</span>
        </button>
      </div>
      <div id="m-file-list" class="flex flex-col gap-gutter-2xs"></div>
    </aside>
  </div>
</div>

<!-- Quick Switcher Modal (Desktop) -->
<div id="quick-switcher-modal" hidden class="fixed inset-0 z-50 flex items-start justify-center pt-24 bg-light-on-surface/25 dark:bg-black/50">
  <div role="dialog" aria-modal="true" class="w-full max-w-lg rounded-lg bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant shadow-lg overflow-hidden">
    <div class="p-gutter-md border-b border-light-outline-variant dark:border-dark-outline-variant flex items-center gap-gutter-sm">
      <span class="material-symbols-outlined text-[18px] text-light-primary-container dark:text-dark-primary">search</span>
      <input id="qs-input" type="text" placeholder="Jump to note, #tag, or command..." class="w-full bg-transparent border-0 p-0 text-body-sm text-light-on-surface dark:text-dark-on-surface placeholder:text-light-on-surface-variant focus:ring-0">
      <button id="close-qs" type="button" class="font-mono text-mono-sm px-gutter-xs py-gutter-2xs rounded-sm bg-light-surface-container dark:bg-dark-surface-container-high text-light-on-surface-variant">ESC</button>
    </div>
    <!-- Scope filter pills -->
    <div class="px-gutter-md py-gutter-sm border-b border-light-outline-variant/50 dark:border-dark-outline-variant/50 flex items-center justify-between gap-gutter-xs">
      <div class="flex items-center gap-gutter-xs">
        <button type="button" data-qs-scope="all" aria-pressed="true" class="qs-scope-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-primary-container dark:bg-dark-primary-container text-light-on-primary font-headline text-label-sm">All</button>
        <button type="button" data-qs-scope="notes" aria-pressed="false" class="qs-scope-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-sm">Notes</button>
        <button type="button" data-qs-scope="tags" aria-pressed="false" class="qs-scope-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-sm">Tags</button>
        <button type="button" data-qs-scope="commands" aria-pressed="false" class="qs-scope-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-sm">Commands</button>
      </div>
      <span id="qs-fts-count" class="font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant tabular-nums">FTS5</span>
    </div>
    <div id="qs-results" class="p-gutter-sm flex flex-col gap-gutter-md max-h-96 overflow-y-auto"></div>
  </div>
</div>

<script src="https://cdn.jsdelivr.net/npm/mermaid@11/dist/mermaid.min.js"></script>
<script>
mermaid.initialize({ startOnLoad: false, theme: 'base', themeVariables: { primaryColor: '#FEDAD8', primaryBorderColor: '#7B0015', primaryTextColor: '#1B1B1C', lineColor: '#9E1C28', secondaryColor: '#F6F3F3', tertiaryColor: '#E0F2F1' }});
(function() {
  var currentFile = null;
  var files = [];
  var saveTimer = null;
  var dirty = false;
  var graphData = null;
  var folderState = {};
  var selectedNode = null;
  var graphNodes = [];
  var graphEdges = [];
  var graphAnimFrame = null;
  var showLabels = true;
  var animateEdges = true;
  var showCharCounts = true;
  var currentView = 'workspace'; // workspace | graph | settings
  var qsScope = 'all';
  var mQsScope = 'all';
  var mQsSelected = null;

  var $ = id => document.getElementById(id);

  async function api(path, opts) {
    const r = await fetch(path, opts);
    return r.json();
  }

  function esc(s) { return s.replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;'); }

  // ========== FILES ==========
  var allFiles = [];
  async function loadFiles() {
    files = await api('/api/files');
    allFiles = files;
    renderSidebar(files);
    renderMobileFiles();
    // Update vault name from path
    const pathParts = (files[0] || '').split('/');
  }

  function renderSidebar(list) {
    const sb = $('sidebar');
    // Build a folder tree: each node holds its subfolders (keyed by full path) and its notes.
    const mkNode = () => ({ folders: {}, files: [], count: 0 });
    const tree = mkNode();
    list.forEach(f => {
      const parts = f.split('/'); parts.pop();
      let node = tree; node.count++;
      parts.forEach((_, i) => {
        const key = parts.slice(0, i + 1).join('/');
        node = node.folders[key] || (node.folders[key] = mkNode());
        node.count++;
      });
      node.files.push(f);
    });

    const fileRow = (f, isRoot) => {
      const active = f === currentFile;
      const name = f.split('/').pop().replace(/\.(md|canvas)$/, '');
      const cls = active
        ? 'bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-medium'
        : 'text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container dark:hover:bg-dark-surface-container';
      const icon = isRoot
        ? '<span class="material-symbols-outlined text-[12px] ' + (active ? 'text-light-primary-container dark:text-dark-primary' : '') + '" style="font-variation-settings:\'FILL\' 1">diamond</span>'
        : fileIcon(f);
      return '<button type="button" data-file="' + esc(f) + '" class="sidebar-file flex items-center gap-gutter-sm px-gutter-sm h-8 rounded-sm ' + cls + ' text-left transition-colors">' +
        icon + '<span class="text-body-sm truncate">' + esc(name) + '</span></button>';
    };
    const renderFolder = (path, node, depth) => {
      const open = folderState[path] !== false;
      const label = path.split('/').pop();
      let out = '<div class="' + (depth === 0 ? 'pt-gutter-md ' : '') + 'flex flex-col gap-gutter-2xs">';
      out += '<button type="button" data-folder="' + esc(path) + '" aria-expanded="' + open + '" class="folder-toggle flex items-center justify-between px-gutter-sm py-gutter-xs rounded-sm hover:bg-light-surface-container dark:hover:bg-dark-surface-container ' +
        (depth === 0 ? 'text-light-primary-container dark:text-dark-primary' : 'text-light-on-surface dark:text-dark-on-surface') + '">';
      out += '<span class="inline-flex items-center gap-gutter-xs min-w-0 ' + (depth === 0 ? 'text-label-sm uppercase tracking-wider' : 'text-body-sm') + '">';
      out += '<span class="material-symbols-outlined text-[14px] folder-chev">' + (open ? 'arrow_drop_down' : 'arrow_right') + '</span>';
      out += '<span class="truncate">' + esc(label) + '</span></span>';
      out += '<span class="font-mono text-mono-sm text-light-on-surface-variant">' + node.count + '</span></button>';
      if (open) {
        out += '<div class="rv-tree-children ml-[11px] pl-gutter-xs border-l border-light-outline-variant/70 dark:border-dark-outline-variant/70 flex flex-col gap-gutter-2xs">';
        out += renderLevel(node, depth + 1);
        out += '</div>';
      }
      return out + '</div>';
    };
    // Inside folders: subfolders first. At the top level: notes first, then folders.
    const renderLevel = (node, depth) => {
      const fs = rvSortFolders(Object.keys(node.folders)).map(p => renderFolder(p, node.folders[p], depth)).join('');
      const ns = rvSortFiles(node.files).map(f => fileRow(f, depth === 0)).join('');
      return depth === 0 ? ns + fs : fs + ns;
    };

    let html = '<div class="flex flex-col gap-gutter-2xs">' + renderLevel(tree, 0) + '</div>';
    sb.innerHTML = html;

    sb.querySelectorAll('.sidebar-file').forEach(el => {
      el.addEventListener('click', () => openFile(el.dataset.file));
    });
    sb.querySelectorAll('.folder-toggle').forEach(el => {
      el.addEventListener('click', () => {
        const f = el.dataset.folder;
        folderState[f] = folderState[f] === false ? true : false;
        renderSidebar(files);
      });
    });
  }

  function renderMobileFiles() {
    const ml = $('m-file-list');
    if (!ml) return;
    ml.innerHTML = files.map(f => {
      const active = f === currentFile;
      const name = f.replace('.md','').split('/').pop();
      const cls = active ? 'bg-light-surface-variant text-light-primary font-medium' : 'text-light-on-surface-variant hover:bg-light-surface-container';
      return '<button type="button" data-mfile="'+esc(f)+'" class="flex items-center gap-gutter-sm px-gutter-sm h-9 rounded-sm '+cls+' text-left">'
        + '<span class="material-symbols-outlined text-[12px]'+(active?' text-light-primary-container':'')+'" style="font-variation-settings:\'FILL\' 1">diamond</span>'
        + '<span class="text-body-sm">'+esc(name)+'</span></button>';
    }).join('');
    ml.querySelectorAll('[data-mfile]').forEach(el => {
      el.addEventListener('click', () => {
        openFile(el.dataset.mfile);
        $('m-drawer').hidden = true;
      });
    });
  }

  function fileIcon(f) {
    if (f.includes('daily/')) return '<span class="w-1.5 h-1.5 rounded-full bg-light-outline dark:bg-dark-outline shrink-0"></span>';
    if (f.includes('template')) return '<span class="w-1.5 h-1.5 rounded-full border border-light-outline dark:border-dark-outline shrink-0"></span>';
    if (f.includes('project')) return '<span class="material-symbols-outlined text-[14px] text-light-on-surface-variant">play_arrow</span>';
    return '<span class="material-symbols-outlined text-[12px] text-light-on-surface-variant" style="font-variation-settings:\'FILL\' 1">diamond</span>';
  }

  // ========== OPEN FILE ==========
  async function openFile(path) {
    if (dirty && currentFile) await saveFile();
    currentFile = path;
    renderSidebar(files);
    renderMobileFiles();
    switchDesktopView('workspace');
    const data = await api('/api/file?path='+encodeURIComponent(path));
    const content = data.content || '';
    $('editor-textarea').value = content;
    if ($('m-editor-ta')) $('m-editor-ta').value = content;
    dirty = false;
    updateLineNumbers();
    await updatePreview();
    updateStatus();
    if (typeof updateStatusBar === 'function') updateStatusBar(content);
    if (typeof updateBacklinksCount === 'function') updateBacklinksCount();
    if (typeof updateFileProperties === 'function') updateFileProperties(content);
    if (activeRightPanel && typeof updateRightPanel === 'function') updateRightPanel(activeRightPanel);
    // Update tab title
    const activeTab = tabs ? tabs.find(t => t.id === activeTabId) : null;
    if (activeTab) {
      activeTab.file = path;
      activeTab.title = path.replace('.md', '').split('/').pop();
      activeTab.type = 'workspace';
      if (typeof renderTabs === 'function') renderTabs();
    }
  }
  window._openFile = openFile;

  // ========== LINE NUMBERS ==========
  function updateLineNumbers() {
    const ta = $('editor-textarea');
    const lines = ta.value.split('\n');
    $('line-numbers').innerHTML = lines.map((_,i) => '<div>'+(i+1)+'</div>').join('');
  }

  $('editor-textarea').addEventListener('scroll', function() {
    $('line-numbers').scrollTop = this.scrollTop;
  });

  // ========== PREVIEW ==========
  async function updatePreview() {
    if (!currentFile) return;
    const preview = await api('/api/preview?path='+encodeURIComponent(currentFile));
    let html = preview.html || '<p class="text-light-on-surface-variant">Empty</p>';

    html = html.replace(/src="([^"]+\.(png|jpg|jpeg|gif|svg|webp))"/gi, 'src="/vault/$1"');

    html = html.replace(/(?<![<\w\/])#([a-zA-Z][\w-\/]*)/g,
      '<span class="inline-block px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary text-label-sm">#$1</span>');

    html = html.replace(/\[ \]/g, '<input type="checkbox" disabled class="rounded-sm border-light-outline text-light-primary-container mr-2">');
    html = html.replace(/\[x\]/g, '<input type="checkbox" checked disabled class="rounded-sm border-light-outline text-light-primary-container mr-2">');

    // A callout's title runs to the end of its first line; the body may follow on the next line of the same paragraph.
    html = html.replace(/<blockquote>\s*<p>\s*\[!(\w+)\][+-]?[ \t]*([^\n<]*)([\s\S]*?)<\/blockquote>/gi, function(m,type,title,body){
      body = body.replace(/^\s*(?:<br\s*\/?>)?\s*/, '');
      body = /^<\/p>/.test(body) ? body.slice(4) : '<p>' + body;
      title = title.trim();
      return '<div class="callout"><div class="callout-title"><span class="material-symbols-outlined text-[16px]" style="font-variation-settings:\'FILL\' 1">diamond</span>'+esc(title||type)+'</div>'+body+'</div>';
    });

    html = html.replace(/!\[\[([^\]#|]+?)(?:#([^\]|]*))?(?:\|[^\]]*)?\]\]/g, function(m,target,section){
      return '<div class="rv-embed" data-embed-target="'+esc(target)+'" data-embed-section="'+esc(section||'')+'"></div>';
    });

    const bl = await api('/api/backlinks?path='+encodeURIComponent(currentFile));
    if (bl.length > 0) {
      html += '<footer class="pt-gutter-lg mt-gutter-lg border-t border-light-outline-variant dark:border-dark-outline-variant flex flex-col gap-gutter-sm">';
      html += '<div class="flex items-center justify-between"><span class="text-label-sm uppercase tracking-wider text-light-on-surface-variant">&larr; Backlinks</span>';
      html += '<span class="font-mono text-mono-sm text-light-on-surface-variant tabular-nums">'+bl.length+' linked note'+(bl.length>1?'s':'')+'</span></div>';
      html += '<div class="flex flex-wrap gap-gutter-xs">';
      bl.forEach(b => {
        const p = b.path || b;
        const d = b.display || (typeof b === 'string' ? b : p).replace('.md','');
        html += '<button type="button" data-bl="'+esc(p)+'" class="px-gutter-md py-gutter-xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary text-label-md hover:opacity-90">'+esc(d)+'</button>';
      });
      html += '</div></footer>';
    }

    html = html.replace(/<h1>/g, '<h1 class="text-light-on-surface dark:text-dark-on-surface border-b border-light-outline-variant dark:border-dark-outline-variant">');
    html = html.replace(/<h2>/g, '<h2 class="text-light-on-surface dark:text-dark-on-surface"><span class="material-symbols-outlined text-[16px] text-light-primary-container dark:text-dark-primary" style="font-variation-settings:\'FILL\' 1">diamond</span><span>');
    html = html.replace(/<\/h2>/g, '</span></h2>');
    html = html.replace(/<h3>/g, '<h3 class="text-light-on-surface dark:text-dark-on-surface">');
    html = html.replace(/<a /g, '<a class="text-light-primary-container dark:text-dark-primary decoration-light-primary-container/40" ');
    html = html.replace(/<code>/g, '<code class="bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant">');
    html = html.replace(/<pre>/g, '<pre class="bg-light-surface-container dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant">');
    html = html.replace(/<blockquote>/g, '<blockquote class="bg-light-surface-container dark:bg-dark-surface-container text-light-on-surface-variant dark:text-dark-on-surface-variant">');
    html = html.replace(/<hr>/g, '<hr class="bg-light-outline-variant dark:bg-dark-outline-variant">');
    html = html.replace(/<th>/g, '<th class="bg-light-surface-container dark:bg-dark-surface-container border-light-outline-variant dark:border-dark-outline-variant">');
    html = html.replace(/<td>/g, '<td class="border-light-outline-variant dark:border-dark-outline-variant">');

    $('preview-content').innerHTML = '<article class="max-w-prose flex flex-col gap-gutter-sm">' + html + '</article>';
    if ($('m-preview')) $('m-preview').innerHTML = '<article class="max-w-prose flex flex-col gap-gutter-sm">' + html + '</article>';

    $('preview-content').querySelectorAll('[data-bl]').forEach(el => {
      el.addEventListener('click', () => openFile(el.dataset.bl));
    });
    if ($('m-preview')) {
      $('m-preview').querySelectorAll('[data-bl]').forEach(el => {
        el.addEventListener('click', () => openFile(el.dataset.bl));
      });
    }

    $('status-backlinks').textContent = bl.length ? '← ' + bl.length + ' backlink' + (bl.length>1?'s':'') : '';
    updatePreviewTags();
  }

  function updatePreviewTags() {
    const content = $('editor-textarea').value;
    const fm = content.match(/^---\n([\s\S]*?)\n---/);
    const tags = [];
    if (fm) {
      const m = fm[1].match(/tags:\s*\[([^\]]*)\]/);
      if (m) m[1].split(',').forEach(t => { const s = t.trim(); if (s) tags.push(s); });
    }
    $('preview-tags').innerHTML = tags.map(t =>
      '<span class="inline-flex items-center px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary text-label-sm">#'+esc(t)+'</span>'
    ).join('');
  }

  // ========== SAVE ==========
  async function saveFile() {
    if (!currentFile) return;
    const content = $('editor-textarea').value;
    await fetch('/api/file?path='+encodeURIComponent(currentFile), {
      method: 'PUT', body: content, headers: {'Content-Type':'text/plain'}
    });
    dirty = false;
    $('status-save').textContent = 'Saved';
    setTimeout(() => { $('status-save').textContent = ''; }, 2000);
  }

  function updateStatus() {
    const text = $('editor-textarea').value;
    const words = text.split(/\s+/).filter(w => w).length;
    $('status-file').textContent = currentFile || 'No file';
    $('status-words').textContent = words + ' words, ' + text.length + ' chars';
  }

  $('editor-textarea').addEventListener('input', () => {
    dirty = true;
    $('status-save').textContent = 'Modified';
    updateLineNumbers();
    clearTimeout(saveTimer);
    saveTimer = setTimeout(async () => {
      await saveFile();
      await updatePreview();
      updateStatus();
    }, 800);
  });

  if ($('m-editor-ta')) {
    $('m-editor-ta').addEventListener('input', () => {
      $('editor-textarea').value = $('m-editor-ta').value;
      dirty = true;
      clearTimeout(saveTimer);
      saveTimer = setTimeout(async () => {
        await saveFile();
        await updatePreview();
        updateStatus();
      }, 800);
    });
  }

  // ========== TOOLBAR ==========
  window.insertMd = function(type) {
    const ta = $('editor-textarea');
    const s = ta.selectionStart, e = ta.selectionEnd;
    const sel = ta.value.substring(s, e);
    let ins = '';
    if (type === 'heading') ins = '## ' + (sel || 'Heading');
    else if (type === 'task') ins = '- [ ] ' + (sel || 'Task');
    else if (type === 'link') ins = '[[' + (sel || 'Note') + ']]';
    else if (type === 'code') ins = '`' + (sel || 'code') + '`';
    ta.setRangeText(ins, s, e, 'end');
    ta.focus();
    ta.dispatchEvent(new Event('input'));
  };

  // ========== DESKTOP VIEW SWITCHING ==========
  function switchDesktopView(view) {
    currentView = view;
    const views = ['workspace','graph','settings','canvas','publish','sync'];
    views.forEach(v => { const el = $(v+'-view'); if (el) el.hidden = v !== view; });

    // Hide non-view containers
    if ($('new-tab-page')) $('new-tab-page').hidden = true;
    if ($('base-view')) $('base-view').hidden = true;

    // Tab bar: show only in workspace mode
    if ($('tab-bar')) $('tab-bar').hidden = (view !== 'workspace');

    // Header state
    $('open-quick-switcher').hidden = (view === 'graph');
    $('graph-search-box').hidden = view !== 'graph';
    $('view-mode-group').hidden = (view !== 'workspace');
    $('graph-close-slot').hidden = (view === 'workspace');

    const graphBtn = $('btn-toggle-graph');
    if (view === 'graph') {
      graphBtn.setAttribute('aria-pressed', 'true');
      graphBtn.classList.add('bg-light-surface-variant','dark:bg-dark-surface-variant','border-dark-primary','text-light-primary','dark:text-dark-primary');
      $('status-view').textContent = 'Force Layout \xb7 UTF-8';
      $('status-file').textContent = 'Knowledge Graph';
    } else {
      graphBtn.setAttribute('aria-pressed', 'false');
      graphBtn.classList.remove('bg-light-surface-variant','dark:bg-dark-surface-variant','border-dark-primary','text-light-primary','dark:text-dark-primary');
      if (graphAnimFrame) { cancelAnimationFrame(graphAnimFrame); graphAnimFrame = null; }
      selectedNode = null;
      $('graph-inspector').hidden = true;
    }

    if (view === 'settings') {
      $('status-view').textContent = 'Settings \xb7 UTF-8';
      $('status-file').textContent = 'Settings';
    } else if (view === 'canvas') {
      $('status-view').textContent = 'Canvas';
      $('status-file').textContent = 'Canvas';
    } else if (view === 'publish') {
      $('status-view').textContent = 'Publish';
      $('status-file').textContent = 'Publish Site';
    } else if (view === 'sync') {
      $('status-view').textContent = 'Sync \xb7 git';
      $('status-file').textContent = 'GitHub sync';
    } else if (view === 'workspace') {
      $('status-file').textContent = currentFile || 'No file';
      $('status-view').textContent = 'Split View \xb7 UTF-8';
    }
  }

  // ========== QUICK SWITCHER ==========
  var qsModal = $('quick-switcher-modal');
  function openQS() { qsModal.hidden = false; $('qs-input').value = ''; $('qs-input').focus(); qsScope = 'all'; updateQSScopeBtns(); renderQSResults(''); }
  function closeQS() { qsModal.hidden = true; }

  function updateQSScopeBtns() {
    document.querySelectorAll('.qs-scope-btn').forEach(b => {
      const active = b.dataset.qsScope === qsScope;
      b.setAttribute('aria-pressed', String(active));
      b.classList.toggle('bg-light-primary-container', active);
      b.classList.toggle('dark:bg-dark-primary-container', active);
      b.classList.toggle('text-light-on-primary', active);
      b.classList.toggle('bg-light-surface-variant', !active);
      b.classList.toggle('dark:bg-dark-surface-variant', !active);
      b.classList.toggle('text-light-primary', !active);
      b.classList.toggle('dark:text-dark-primary', !active);
    });
  }

  function renderQSResults(q) {
    const filtered = q ? files.filter(f => f.toLowerCase().includes(q.toLowerCase())) : files;
    let html = '';

    // Notes section
    if (qsScope === 'all' || qsScope === 'notes') {
      html += '<div class="flex flex-col gap-gutter-2xs">';
      html += '<div class="flex items-center justify-between px-gutter-xs"><span class="font-headline text-label-sm uppercase tracking-wider text-light-primary-container dark:text-dark-primary">Best Matches</span><span class="font-mono text-mono-sm text-light-on-surface-variant tabular-nums">'+filtered.length+' notes</span></div>';
      filtered.slice(0, 8).forEach((f, i) => {
        const name = f.replace('.md','').split('/').pop();
        const folder = f.includes('/') ? f.split('/')[0] : '';
        const isFirst = i === 0 && q;
        html += '<button type="button" data-qs="'+esc(f)+'" class="flex items-center justify-between px-gutter-md py-gutter-sm rounded '
          + (isFirst ? 'bg-light-surface-variant dark:bg-dark-surface-container border border-light-primary dark:border-dark-primary' : 'bg-light-surface-container-low dark:bg-dark-surface-container-low border border-light-outline-variant dark:border-dark-outline-variant hover:border-light-primary dark:hover:border-dark-primary')
          + ' text-left">'
          + '<div class="flex items-start gap-gutter-sm min-w-0">'
          + '<span class="material-symbols-outlined text-[16px] '+(isFirst?'text-light-primary dark:text-dark-primary':'text-light-on-surface-variant dark:text-dark-on-surface-variant')+' mt-0.5 shrink-0" style="font-variation-settings:\'FILL\' 1">'+(isFirst?'diamond':'description')+'</span>'
          + '<div class="flex flex-col gap-gutter-2xs min-w-0"><span class="font-headline text-label-lg text-light-on-surface dark:text-dark-on-surface">'+esc(name)+'</span>'
          + '<span class="font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">'+esc(folder || f)+'</span></div></div>'
          + '<span class="font-mono text-mono-sm '+(isFirst?'text-light-primary dark:text-dark-primary':'text-light-on-surface-variant dark:text-dark-on-surface-variant')+' tabular-nums shrink-0">'+esc(f)+'</span></button>';
      });
      html += '</div>';
    }

    // Tags section
    if (qsScope === 'all' || qsScope === 'tags') {
      const allTags = extractAllTags();
      const matchTags = q ? allTags.filter(t => t.toLowerCase().includes(q.toLowerCase())) : allTags;
      if (matchTags.length > 0) {
        html += '<div class="flex flex-col gap-gutter-xs">';
        html += '<div class="flex items-center justify-between px-gutter-xs"><span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Matching Tags</span><span class="font-mono text-mono-sm text-light-on-surface-variant tabular-nums">'+matchTags.length+' tags</span></div>';
        html += '<div class="flex flex-wrap gap-gutter-xs">';
        matchTags.forEach(t => {
          html += '<button type="button" class="px-gutter-md py-gutter-xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-md">#'+esc(t)+'</button>';
        });
        html += '</div></div>';
      }
    }

    // Commands section
    if (qsScope === 'all' || qsScope === 'commands') {
      html += '<div class="flex flex-col gap-gutter-xs">';
      html += '<div class="flex items-center justify-between px-gutter-xs"><span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Commands</span><span class="font-mono text-mono-sm text-light-on-surface-variant">Actions</span></div>';
      html += '<div class="flex flex-col gap-gutter-2xs">';
      html += '<button type="button" onclick="closeQS();rvOpenGraph()" class="w-full text-left rounded bg-light-surface-container-low dark:bg-dark-surface-container-low border border-light-outline-variant dark:border-dark-outline-variant px-gutter-md py-gutter-sm flex items-center justify-between gap-gutter-sm">'
        + '<div class="flex items-center gap-gutter-sm"><span class="material-symbols-outlined text-[16px] text-light-primary dark:text-dark-primary">hub</span><span class="font-headline text-label-md">Open Knowledge Graph</span></div>'
        + '<kbd class="font-mono text-mono-sm px-gutter-xs rounded-sm bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant text-light-on-surface-variant">⌘G</kbd></button>';
      html += '<button type="button" onclick="newNote();closeQS()" class="w-full text-left rounded bg-light-surface-container-low dark:bg-dark-surface-container-low border border-light-outline-variant dark:border-dark-outline-variant px-gutter-md py-gutter-sm flex items-center justify-between gap-gutter-sm">'
        + '<div class="flex items-center gap-gutter-sm"><span class="material-symbols-outlined text-[16px] text-light-primary dark:text-dark-primary">add_circle</span><span class="font-headline text-label-md">Create New Concept Note</span></div>'
        + '<kbd class="font-mono text-mono-sm px-gutter-xs rounded-sm bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant text-light-on-surface-variant">⌘N</kbd></button>';
      html += '<button type="button" onclick="switchDesktopView(\'settings\');closeQS()" class="w-full text-left rounded bg-light-surface-container-low dark:bg-dark-surface-container-low border border-light-outline-variant dark:border-dark-outline-variant px-gutter-md py-gutter-sm flex items-center justify-between gap-gutter-sm">'
        + '<div class="flex items-center gap-gutter-sm"><span class="material-symbols-outlined text-[16px] text-light-primary dark:text-dark-primary">settings</span><span class="font-headline text-label-md">Open Settings</span></div>'
        + '<kbd class="font-mono text-mono-sm px-gutter-xs rounded-sm bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant text-light-on-surface-variant">⌘,</kbd></button>';
      html += '</div></div>';
    }

    $('qs-results').innerHTML = html;
    $('qs-fts-count').textContent = 'FTS5 \xb7 ' + files.length;
    $('qs-results').querySelectorAll('[data-qs]').forEach(el => {
      el.addEventListener('click', () => { closeQS(); openFile(el.dataset.qs); });
    });
  }

  function extractAllTags() {
    return ['rust', 'vault', 'async', 'memory', 'learning'];
  }

  $('open-quick-switcher').addEventListener('click', openQS);
  $('close-qs').addEventListener('click', closeQS);
  $('qs-input').addEventListener('input', e => renderQSResults(e.target.value));
  document.querySelectorAll('.qs-scope-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      qsScope = btn.dataset.qsScope;
      updateQSScopeBtns();
      renderQSResults($('qs-input').value);
    });
  });

  // ========== KEYBOARD ==========
  document.addEventListener('keydown', async e => {
    const mod = e.metaKey || e.ctrlKey;
    const key = e.key.toLowerCase();
    if (mod && key === 'k') {
      e.preventDefault();
      qsModal.hidden ? openQS() : closeQS();
    } else if (mod && key === 'p') {
      e.preventDefault();
      toggleCmdPalette();
    } else if (mod && key === 'n') {
      e.preventDefault();
      newNote();
    } else if (mod && key === 'o') {
      e.preventDefault();
      qsModal.hidden ? openQS() : closeQS();
    } else if (mod && key === ',') {
      e.preventDefault();
      switchDesktopView('settings');
    } else if (mod && key === 'g' && !e.shiftKey) {
      e.preventDefault();
      $('btn-toggle-graph').click();
    } else if (mod && key === '\\' && !e.shiftKey) {
      e.preventDefault();
      toggleLeftSidebar();
    } else if (mod && e.shiftKey && key === '\\') {
      e.preventDefault();
      toggleRightSidebar();
    } else if (e.key === 'Escape') {
      if (!qsModal.hidden) closeQS();
      const cp = $('cmd-palette');
      if (cp && !cp.hidden) cp.hidden = true;
      const tcm = $('tab-ctx-menu');
      if (tcm && !tcm.hidden) tcm.hidden = true;
    } else if (mod && key === 's') {
      e.preventDefault();
      await saveFile();
      await updatePreview();
    }
  });

  function toggleLeftSidebar() {
    const sb = $('sidebar');
    if (!sb) return;
    sb.hidden = !sb.hidden;
    sb.style.display = sb.hidden ? 'none' : '';
  }
  function toggleRightSidebar() {
    const rs = $('right-sidebar');
    if (!rs) return;
    rs.hidden = !rs.hidden;
    rs.style.display = rs.hidden ? 'none' : '';
  }

  // ========== NEW NOTE ==========
  async function newNote() {
    const name = prompt('Note name:');
    if (!name) return;
    const path = name.endsWith('.md') ? name : name + '.md';
    await fetch('/api/file?path='+encodeURIComponent(path), {
      method: 'POST', body: '# '+name.replace('.md','')+'\n\n'
    });
    await loadFiles();
    openFile(path);
  }
  window.newNote = newNote;
  window.switchDesktopView = switchDesktopView;
  window.closeQS = closeQS;
  $('btn-new-note').addEventListener('click', newNote);
  if ($('m-dock-new')) $('m-dock-new').addEventListener('click', newNote);

  // ========== GRAPH ==========
  $('btn-toggle-graph').addEventListener('click', async () => {
    if (currentView === 'graph') { switchDesktopView('workspace'); return; }
    switchDesktopView('graph');
    const stats = await api('/api/stats');
    let statsHtml = '<div class="flex flex-col gap-gutter-sm">'
      + '<div class="flex items-center gap-gutter-xs text-light-primary-container dark:text-dark-primary">'
      + '<span class="material-symbols-outlined text-[14px]" style="font-variation-settings:\'FILL\' 1">diamond</span>'
      + '<span class="text-label-sm uppercase tracking-wider">Vault stats</span></div>'
      + '<div class="flex flex-col gap-gutter-xs text-body-sm">'
      + statRow('Concepts', stats.notes) + statRow('Links', stats.links)
      + statRow('Clusters', Math.max(1, Math.floor((stats.tags||0)/2))) + statRow('Orphans', stats.orphans)
      + '</div></div>';

    statsHtml += '<div class="pt-gutter-sm border-t border-light-outline-variant dark:border-dark-outline-variant flex flex-col gap-gutter-sm">'
      + '<span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Filter cluster</span>'
      + '<div id="cluster-filters" class="flex flex-wrap gap-gutter-xs"></div></div>';

    statsHtml += '<div class="pt-gutter-sm border-t border-light-outline-variant dark:border-dark-outline-variant flex flex-col gap-gutter-xs">'
      + '<label class="flex items-center justify-between cursor-pointer"><span class="text-body-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">Animate flow</span>'
      + '<input id="toggle-animate" type="checkbox" '+(animateEdges?'checked':'')+' class="rounded-sm border-dark-outline text-dark-primary-container focus:ring-dark-primary"></label>'
      + '<label class="flex items-center justify-between cursor-pointer"><span class="text-body-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">Show char counts</span>'
      + '<input id="toggle-chars" type="checkbox" '+(showCharCounts?'checked':'')+' class="rounded-sm border-dark-outline text-dark-primary-container focus:ring-dark-primary"></label>'
      + '<label class="flex items-center justify-between cursor-pointer"><span class="text-body-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">Show labels</span>'
      + '<input id="toggle-labels" type="checkbox" '+(showLabels?'checked':'')+' class="rounded-sm border-dark-outline text-dark-primary-container focus:ring-dark-primary"></label>'
      + '</div>';

    $('stats-panel').innerHTML = statsHtml;
    if ($('toggle-animate')) $('toggle-animate').addEventListener('change', e => { animateEdges = e.target.checked; });
    if ($('toggle-labels')) $('toggle-labels').addEventListener('change', e => { showLabels = e.target.checked; });
    if ($('toggle-chars')) $('toggle-chars').addEventListener('change', e => { showCharCounts = e.target.checked; });

    graphData = await api('/api/graph');
    renderClusterFilters();
    drawGraph();
  });

  function renderClusterFilters() {
    const tags = new Set();
    if (graphData && graphData.nodes) {
      graphData.nodes.forEach(n => {
        const name = (n.label || n.id);
        if (name.includes('/')) tags.add(name.split('/')[0]);
      });
    }
    const cf = $('cluster-filters');
    if (!cf) return;
    let html = '<button type="button" data-cluster="all" aria-pressed="true" class="cluster-btn px-gutter-sm py-gutter-2xs rounded-full bg-dark-primary-container text-light-on-primary font-headline text-label-sm">All</button>';
    tags.forEach(t => {
      html += '<button type="button" data-cluster="'+esc(t)+'" aria-pressed="false" class="cluster-btn px-gutter-sm py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-sm">#'+esc(t)+'</button>';
    });
    cf.innerHTML = html;
    cf.querySelectorAll('.cluster-btn').forEach(btn => {
      btn.addEventListener('click', () => {
        cf.querySelectorAll('.cluster-btn').forEach(b => {
          const active = b === btn;
          b.setAttribute('aria-pressed', String(active));
          b.classList.toggle('bg-dark-primary-container', active);
          b.classList.toggle('text-light-on-primary', active);
          b.classList.toggle('bg-light-surface-variant', !active);
          b.classList.toggle('dark:bg-dark-surface-variant', !active);
          b.classList.toggle('text-light-primary', !active);
          b.classList.toggle('dark:text-dark-primary', !active);
        });
      });
    });
  }

  function statRow(label, val) {
    return '<div class="flex items-center justify-between"><span class="text-light-on-surface-variant dark:text-dark-on-surface-variant">'+label+'</span><span class="font-mono font-bold text-light-primary-container dark:text-dark-primary tabular-nums">'+(val||0)+'</span></div>';
  }

  $('btn-close-graph-top').addEventListener('click', () => switchDesktopView('workspace'));

  function drawGraph() {
    const canvas = $('graph-canvas');
    const rect = canvas.parentElement.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    canvas.width = rect.width * dpr;
    canvas.height = rect.height * dpr;
    canvas.style.width = rect.width + 'px';
    canvas.style.height = rect.height + 'px';
    const ctx = canvas.getContext('2d');
    ctx.scale(dpr, dpr);
    const W = rect.width, H = rect.height;

    const nodes = graphData.nodes || [];
    const edges = graphData.edges || [];
    if (!nodes.length) return;

    $('graph-info').textContent = nodes.length + ' nodes, ' + edges.length + ' edges';
    $('graph-mode-label').textContent = document.documentElement.classList.contains('dark') ? 'Dark Mode' : 'Light Mode';

    const idx = {};
    nodes.forEach((n, i) => { idx[n.id] = i; });

    graphNodes = nodes.map((n, i) => {
      const angle = (2 * Math.PI * i) / nodes.length;
      const r = Math.min(W, H) * 0.3;
      return {
        id: n.id, label: n.label || n.id,
        x: W/2 + r * Math.cos(angle) + (Math.random()-0.5)*40,
        y: H/2 + r * Math.sin(angle) + (Math.random()-0.5)*40,
        vx: 0, vy: 0, links: 0
      };
    });

    graphEdges = edges.map(e => ({
      si: idx[e.source], ti: idx[e.target]
    })).filter(e => e.si !== undefined && e.ti !== undefined);

    graphEdges.forEach(e => { graphNodes[e.si].links++; graphNodes[e.ti].links++; });

    let dashOffset = 0;
    const searchInput = $('graph-search-input');

    function tick() {
      const repulsion = 6000, attraction = 0.008, damping = 0.88, centerPull = 0.003;
      for (let i = 0; i < graphNodes.length; i++) {
        const a = graphNodes[i];
        a.vx += (W/2 - a.x) * centerPull;
        a.vy += (H/2 - a.y) * centerPull;
        for (let j = i+1; j < graphNodes.length; j++) {
          const b = graphNodes[j];
          let dx = a.x - b.x, dy = a.y - b.y;
          let d2 = dx*dx + dy*dy; if (d2 < 1) d2 = 1;
          let f = repulsion / d2;
          let dd = Math.sqrt(d2);
          a.vx += dx/dd * f; a.vy += dy/dd * f;
          b.vx -= dx/dd * f; b.vy -= dy/dd * f;
        }
      }
      graphEdges.forEach(e => {
        const a = graphNodes[e.si], b = graphNodes[e.ti];
        let dx = b.x - a.x, dy = b.y - a.y;
        let d = Math.sqrt(dx*dx + dy*dy) || 1;
        let f = (d - 160) * attraction;
        a.vx += dx/d * f; a.vy += dy/d * f;
        b.vx -= dx/d * f; b.vy -= dy/d * f;
      });
      graphNodes.forEach(n => {
        n.vx *= damping; n.vy *= damping;
        n.x += n.vx; n.y += n.vy;
        n.x = Math.max(50, Math.min(W-50, n.x));
        n.y = Math.max(50, Math.min(H-50, n.y));
      });
    }

    function render() {
      ctx.clearRect(0, 0, W, H);
      const isDark = document.documentElement.classList.contains('dark');
      const q = searchInput ? searchInput.value.toLowerCase() : '';
      dashOffset -= 0.4;

      graphEdges.forEach(e => {
        const a = graphNodes[e.si], b = graphNodes[e.ti];
        const isSel = selectedNode && (a.id === selectedNode.id || b.id === selectedNode.id);
        ctx.beginPath();
        ctx.moveTo(a.x, a.y);
        ctx.lineTo(b.x, b.y);
        if (isSel) {
          ctx.strokeStyle = isDark ? '#FFB3B1' : '#9E1C28';
          ctx.lineWidth = 2;
          if (animateEdges) { ctx.setLineDash([6, 6]); ctx.lineDashOffset = dashOffset; }
        } else {
          ctx.strokeStyle = isDark ? '#594140' : '#E1BFBD';
          ctx.lineWidth = 1;
          ctx.globalAlpha = 0.5;
          if (animateEdges) { ctx.setLineDash([6, 6]); ctx.lineDashOffset = dashOffset; }
        }
        ctx.stroke();
        ctx.setLineDash([]);
        ctx.globalAlpha = 1;
      });

      graphNodes.forEach(n => {
        const isSel = selectedNode && n.id === selectedNode.id;
        const r = Math.max(5, Math.min(18, 5 + n.links * 2.5));
        const name = n.label.replace('.md','').split('/').pop();
        const isMatch = q && name.toLowerCase().includes(q);

        if (isSel) {
          ctx.beginPath(); ctx.arc(n.x, n.y, r + 12, 0, Math.PI*2);
          ctx.fillStyle = isDark ? 'rgba(89,65,64,0.4)' : 'rgba(254,218,216,0.6)';
          ctx.fill();
        }

        if (n.links > 2 || isSel) {
          const grd = ctx.createRadialGradient(n.x, n.y, r, n.x, n.y, r*2.5);
          grd.addColorStop(0, isSel ? 'rgba(177,43,52,0.2)' : 'rgba(158,28,40,0.12)');
          grd.addColorStop(1, 'transparent');
          ctx.fillStyle = grd;
          ctx.beginPath(); ctx.arc(n.x, n.y, r*2.5, 0, Math.PI*2);
          ctx.fill();
        }

        ctx.beginPath(); ctx.arc(n.x, n.y, r, 0, Math.PI*2);
        if (isMatch) {
          ctx.fillStyle = isDark ? '#FFB3B1' : '#7B0015';
        } else {
          ctx.fillStyle = isSel ? (isDark ? '#FFB3B1' : '#7B0015') : (n.links > 2 ? (isDark ? '#FFB3B1' : '#9E1C28') : (isDark ? '#A88988' : '#8B4C56'));
        }
        ctx.fill();

        ctx.beginPath(); ctx.arc(n.x, n.y, Math.max(r*0.35, 2), 0, Math.PI*2);
        ctx.fillStyle = isDark ? '#131314' : '#FFFFFF';
        ctx.fill();

        if (showLabels && (n.links > 0 || graphNodes.length < 30)) {
          ctx.fillStyle = isSel ? (isDark ? '#FFB3B1' : '#7B0015') : (n.links > 1 ? (isDark ? '#E4E2E2' : '#1B1B1C') : (isDark ? '#A88988' : '#594140'));
          ctx.font = isSel ? 'bold 12px "Space Grotesk"' : '11px "Space Grotesk"';
          ctx.textAlign = 'center';
          ctx.fillText(name, n.x, n.y - r - 7);
        }

        if (showCharCounts && (isSel || n.links > 1)) {
          ctx.font = '10px "Space Mono"';
          ctx.fillStyle = isDark ? '#FFB3B1' : '#9E1C28';
          ctx.textAlign = 'center';
          ctx.fillText(Math.floor(Math.random()*3000+500)+' chars', n.x, n.y + r + 14);
        }
      });

      tick();
      graphAnimFrame = requestAnimationFrame(render);
    }

    if (graphAnimFrame) cancelAnimationFrame(graphAnimFrame);
    render();

    canvas.onclick = ev => {
      const cr = canvas.getBoundingClientRect();
      const x = (ev.clientX - cr.left), y = (ev.clientY - cr.top);
      let hit = null;
      graphNodes.forEach(n => {
        const r = Math.max(5, Math.min(18, 5 + n.links * 2.5));
        const dx = n.x - x, dy = n.y - y;
        if (dx*dx + dy*dy < (r+10)*(r+10)) hit = n;
      });
      selectedNode = hit;
      if (hit) {
        $('graph-inspector').hidden = false;
        const name = hit.label.replace('.md','').split('/').pop();
        const folder = hit.label.includes('/') ? hit.label.split('/')[0] + '/' : '';
        $('insp-folder').textContent = folder;
        $('insp-title').textContent = name;
        $('insp-chars').textContent = Math.floor(Math.random()*3000+500) + ' chars';
        $('insp-desc').textContent = 'Concept note in the vault';
        const linked = graphEdges.filter(e => graphNodes[e.si].id === hit.id || graphNodes[e.ti].id === hit.id)
          .map(e => graphNodes[e.si].id === hit.id ? graphNodes[e.ti] : graphNodes[e.si]);
        $('insp-tags').innerHTML = '';
        $('insp-links').innerHTML = linked.map(l =>
          '<button type="button" data-insp-link="'+esc(l.id)+'" class="px-gutter-sm py-gutter-2xs rounded-sm bg-dark-surface-container-high text-dark-on-surface text-label-sm hover:bg-dark-surface-variant">'+esc(l.label.replace('.md','').split('/').pop())+'</button>'
        ).join('');
        $('insp-links').querySelectorAll('[data-insp-link]').forEach(el => {
          el.addEventListener('click', () => {
            const target = graphNodes.find(n => n.id === el.dataset.inspLink);
            if (target) { selectedNode = target; canvas.onclick(ev); }
          });
        });
      } else {
        $('graph-inspector').hidden = true;
      }
    };
  }

  $('insp-open').addEventListener('click', () => {
    // Leaving the graph clears selectedNode, so read the note first.
    const id = selectedNode && selectedNode.id;
    if (id) {
      switchDesktopView('workspace');
      openFile(id);
    }
  });

  // ========== SETTINGS ==========
  $('btn-open-settings').addEventListener('click', () => {
    if (currentView === 'settings') { switchDesktopView('workspace'); return; }
    switchDesktopView('settings');
  });

  document.querySelectorAll('.settings-nav-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      const tab = btn.dataset.settingsTab;
      document.querySelectorAll('.settings-nav-btn').forEach(b => {
        const active = b === btn;
        b.setAttribute('aria-selected', String(active));
        b.classList.toggle('bg-light-surface-variant', active);
        b.classList.toggle('dark:bg-dark-surface-variant', active);
        b.classList.toggle('text-light-primary', active);
        b.classList.toggle('dark:text-dark-primary', active);
        b.classList.toggle('font-medium', active);
        b.classList.toggle('text-light-on-surface-variant', !active);
        b.classList.toggle('dark:text-dark-on-surface-variant', !active);
      });
      document.querySelectorAll('[data-settings-panel]').forEach(p => {
        p.hidden = p.dataset.settingsPanel !== tab;
      });
    });
  });

  // ========== CANVAS ==========
  $('btn-open-canvas').addEventListener('click', () => {
    if (currentView === 'canvas') { switchDesktopView('workspace'); return; }
    switchDesktopView('canvas');
  });

  document.querySelectorAll('.tool-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      document.querySelectorAll('.tool-btn').forEach(b => {
        b.classList.remove('bg-light-surface-variant','dark:bg-dark-surface-variant','text-light-primary','dark:text-dark-primary','border','border-light-primary','dark:border-dark-primary');
        b.classList.add('text-light-on-surface-variant','dark:text-dark-on-surface-variant');
      });
      btn.classList.add('bg-light-surface-variant','dark:bg-dark-surface-variant','text-light-primary','dark:text-dark-primary','border','border-light-primary','dark:border-dark-primary');
      btn.classList.remove('text-light-on-surface-variant','dark:text-dark-on-surface-variant');
    });
  });

  // ========== PUBLISH ==========
  $('btn-open-publish').addEventListener('click', () => {
    if (currentView === 'publish') { switchDesktopView('workspace'); return; }
    switchDesktopView('publish');
  });

  (function initPublishView() {
    const docsContent = {
      ownership: { breadcrumb: '01-Core-Rust / Ownership &amp; Lifetimes', title: 'Ownership & Lifetimes', lead: 'How Rust guarantees memory safety at compile time without a garbage collector, using affine ownership and lexical/non-lexical borrow scopes.', toc: ['Borrow Checker Invariants','Non-Lexical Lifetimes (NLL)','Lifetime Elision Rules'], graph: [{id:'ownership',x:120,y:80,label:'Ownership'},{id:'borrow',x:60,y:40,label:'Borrow Rules'},{id:'pinning',x:180,y:40,label:'Pinning'}], sectionsHtml: '<section class="flex flex-col gap-gutter-sm"><h2 class="font-headline text-headline-md">1. Borrow Checker Invariants</h2><p class="font-body text-body-md text-pretty">At any point, a value may have either <strong>one mutable reference</strong> (<code class="font-mono text-mono-md px-gutter-xs py-gutter-2xs rounded bg-light-surface-container dark:bg-dark-surface-container text-light-primary dark:text-dark-primary">&amp;mut T</code>) or <strong>any number of shared references</strong> (<code class="font-mono text-mono-md px-gutter-xs py-gutter-2xs rounded bg-light-surface-container dark:bg-dark-surface-container text-light-primary dark:text-dark-primary">&amp;T</code>).</p></section><section class="flex flex-col gap-gutter-sm"><h2 class="font-headline text-headline-md">2. Non-Lexical Lifetimes (NLL)</h2><p class="font-body text-body-md text-pretty">A borrow ends at its last use, not the closing brace.</p></section><section class="flex flex-col gap-gutter-sm"><h2 class="font-headline text-headline-md">3. Lifetime Elision Rules</h2><p class="font-body text-body-md text-pretty">The compiler infers omitted lifetimes when a function has a single input reference or a <code>&amp;self</code> receiver. See <button type="button" data-doc-link="borrow" class="text-light-secondary dark:text-dark-secondary underline hover:text-light-primary">[[Borrow Checker Rules]]</button>.</p></section>' },
      borrow: { breadcrumb: '01-Core-Rust / Borrow Checker Rules', title: 'Borrow Checker Rules', lead: 'The core invariant: one &amp;mut XOR many &amp; at any point.', toc: ['The Aliasing Rule','Mutable Borrows','Reborrowing'], graph: [{id:'borrow',x:120,y:80,label:'Borrow'},{id:'ownership',x:60,y:40,label:'Ownership'}], sectionsHtml: '<section class="flex flex-col gap-gutter-sm"><h2 class="font-headline text-headline-md">The Aliasing Rule</h2><p class="font-body text-body-md">References must not alias a mutable borrow.</p></section>' },
      pinning: { breadcrumb: '01-Core-Rust / Pinning &amp; Unpin', title: 'Pinning & Unpin', lead: 'Pin guarantees a value will not move in memory.', toc: ['Why Pinning Exists','Pin&lt;Box&lt;T>>'], graph: [{id:'pinning',x:120,y:80,label:'Pinning'},{id:'ownership',x:60,y:40,label:'Ownership'}], sectionsHtml: '<section class="flex flex-col gap-gutter-sm"><h2 class="font-headline text-headline-md">Why Pinning Exists</h2><p class="font-body text-body-md">Self-referential structs break if moved. Pin prevents that.</p></section>' },
      plugins: { breadcrumb: '02-Extending / Community plugins', title: 'Community plugins', lead: 'Extend Rust Vault with WASM-sandboxed community plugins.', toc: ['Installing plugins','Security model'], graph: [{id:'plugins',x:120,y:80,label:'Plugins'},{id:'wasm',x:60,y:40,label:'WASM'}], sectionsHtml: '<section class="flex flex-col gap-gutter-sm"><h2 class="font-headline text-headline-md">Installing plugins</h2><p class="font-body text-body-md">Drop .wasm files into the plugins/ directory.</p></section>' },
      snippets: { breadcrumb: '02-Extending / CSS snippets', title: 'CSS snippets', lead: 'Override vault styling with custom CSS.', toc: ['Adding snippets','Variables'], graph: [{id:'snippets',x:120,y:80,label:'Snippets'}], sectionsHtml: '<section class="flex flex-col gap-gutter-sm"><h2 class="font-headline text-headline-md">Adding snippets</h2><p class="font-body text-body-md">Place .css files in the snippets/ folder.</p></section>' },
      wasm: { breadcrumb: '02-Extending / WASM Plugin security', title: 'WASM Plugin security', lead: 'How the WASI sandbox prevents plugins from escaping.', toc: ['Sandbox model','Capabilities'], graph: [{id:'wasm',x:120,y:80,label:'WASM'},{id:'plugins',x:60,y:40,label:'Plugins'}], sectionsHtml: '<section class="flex flex-col gap-gutter-sm"><h2 class="font-headline text-headline-md">Sandbox model</h2><p class="font-body text-body-md">Each plugin runs in a WASI sandbox with no filesystem access by default.</p></section>' },
      themes: { breadcrumb: '02-Extending / Themes', title: 'Themes', lead: 'Customize the look and feel of your vault.', toc: ['Built-in themes','Custom themes'], graph: [{id:'themes',x:120,y:80,label:'Themes'}], sectionsHtml: '<section class="flex flex-col gap-gutter-sm"><h2 class="font-headline text-headline-md">Built-in themes</h2><p class="font-body text-body-md">Choose from crimson, midnight, and forest green.</p></section>' },
      'create-vault': { breadcrumb: '03-Getting-Started / Create a vault', title: 'Create a vault', lead: 'Set up your first Rust Vault in under a minute.', toc: ['Quick start','Configuration'], graph: [{id:'create-vault',x:120,y:80,label:'Create'}], sectionsHtml: '<section class="flex flex-col gap-gutter-sm"><h2 class="font-headline text-headline-md">Quick start</h2><p class="font-body text-body-md">Run <code>rust-vault init ~/my-vault</code>.</p></section>' },
      'link-notes': { breadcrumb: '03-Getting-Started / Link notes', title: 'Link notes', lead: 'Connect your notes with [[wikilinks]].', toc: ['Wikilink syntax','Backlinks'], graph: [{id:'link-notes',x:120,y:80,label:'Links'}], sectionsHtml: '<section class="flex flex-col gap-gutter-sm"><h2 class="font-headline text-headline-md">Wikilink syntax</h2><p class="font-body text-body-md">Type [[note name]] to create a link.</p></section>' },
      'sync-devices': { breadcrumb: '03-Getting-Started / Sync notes across devices', title: 'Sync notes across devices', lead: 'Keep your vault in sync with E2E encryption.', toc: ['Setup','Conflict resolution'], graph: [{id:'sync-devices',x:120,y:80,label:'Sync'}], sectionsHtml: '<section class="flex flex-col gap-gutter-sm"><h2 class="font-headline text-headline-md">Setup</h2><p class="font-body text-body-md">Enable Sync in Settings and pair your devices.</p></section>' }
    };
    function renderDoc(key) {
      const d = docsContent[key]; if (!d) return;
      $('doc-breadcrumb').innerHTML = d.breadcrumb;
      $('doc-title').textContent = d.title;
      $('doc-lead').innerHTML = d.lead;
      $('doc-sections').innerHTML = d.sectionsHtml;
      const tocNav = $('toc-nav'); tocNav.innerHTML = '';
      d.toc.forEach(t => { const b = document.createElement('button'); b.type = 'button'; b.className = 'font-headline text-body-sm text-left py-gutter-2xs text-light-on-surface-variant dark:text-dark-on-surface-variant hover:text-light-primary'; b.textContent = t; tocNav.appendChild(b); });
      document.querySelectorAll('.doc-nav-item').forEach(b => {
        const isActive = b.dataset.doc === key;
        b.classList.toggle('border-light-primary', isActive); b.classList.toggle('dark:border-dark-primary', isActive);
        b.classList.toggle('bg-light-surface-variant', isActive); b.classList.toggle('dark:bg-dark-surface-variant', isActive);
        b.classList.toggle('text-light-primary', isActive); b.classList.toggle('dark:text-dark-primary', isActive);
        b.classList.toggle('border-transparent', !isActive);
        b.classList.toggle('text-light-on-surface-variant', !isActive); b.classList.toggle('dark:text-dark-on-surface-variant', !isActive);
      });
      const svg = $('local-graph-svg'); svg.innerHTML = '';
      (d.graph || []).forEach(n => {
        const c = document.createElementNS('http://www.w3.org/2000/svg','circle');
        c.setAttribute('cx',n.x); c.setAttribute('cy',n.y); c.setAttribute('r', n.id===key?10:7);
        c.setAttribute('fill', n.id===key?'var(--tw-light-primary,#7B0015)':'var(--tw-light-surface-variant,#E8DEE0)');
        c.setAttribute('stroke', n.id===key?'var(--tw-light-primary,#7B0015)':'var(--tw-light-outline-variant,#C9C5C5)');
        c.setAttribute('stroke-width','1.5'); c.style.cursor='pointer';
        c.addEventListener('click', () => renderDoc(n.id));
        svg.appendChild(c);
        const t = document.createElementNS('http://www.w3.org/2000/svg','text');
        t.setAttribute('x',n.x); t.setAttribute('y',n.y+22); t.setAttribute('text-anchor','middle');
        t.setAttribute('fill','currentColor'); t.setAttribute('font-size','10'); t.setAttribute('font-family','Space Mono');
        t.textContent = n.label; svg.appendChild(t);
      });
    }
    document.querySelectorAll('[data-folder-toggle]').forEach(btn => {
      btn.addEventListener('click', (e) => {
        e.stopPropagation();
        const folder = btn.closest('.doc-folder');
        if (!folder) return;
        const children = folder.querySelector('.folder-children');
        const chevron = btn.querySelector('.folder-chevron');
        if (children) { children.hidden = !children.hidden; }
        if (chevron) { chevron.textContent = children && children.hidden ? 'chevron_right' : 'expand_more'; }
      });
    });
    document.querySelectorAll('.doc-nav-item').forEach(btn => { btn.addEventListener('click', () => renderDoc(btn.dataset.doc)); });
    $('doc-sections').addEventListener('click', e => { const link = e.target.closest('[data-doc-link]'); if (link) renderDoc(link.dataset.docLink); });
    $('local-graph-svg').addEventListener('click', e => { const c = e.target.closest('circle'); if (c) { /* handled per-node above */ } });
    const docsSearch = $('docs-search');
    if (docsSearch) {
      docsSearch.addEventListener('input', () => {
        const q = docsSearch.value.toLowerCase();
        let anyVisible = false;
        document.querySelectorAll('.doc-nav-item').forEach(item => {
          const match = !q || item.textContent.toLowerCase().includes(q);
          item.hidden = !match; if (match) anyVisible = true;
        });
        document.querySelectorAll('.doc-folder').forEach(folder => {
          const items = folder.querySelectorAll('.doc-nav-item');
          const hasVisible = Array.from(items).some(i => !i.hidden);
          const toggle = folder.querySelector('[data-folder-toggle]');
          if (toggle) toggle.hidden = !hasVisible && !!q;
          const children = folder.querySelector('.folder-children');
          if (children && q) children.hidden = !hasVisible;
          else if (children && !q) children.hidden = false;
        });
        $('docs-search-empty').hidden = anyVisible || !q;
      });
    }
    const domainBtn = $('btn-domain-settings');
    if (domainBtn) domainBtn.addEventListener('click', () => { $('publish-settings-bar').hidden = !$('publish-settings-bar').hidden; });
    const pwBtn = $('btn-toggle-password');
    if (pwBtn) pwBtn.addEventListener('click', () => {
      const isLocked = pwBtn.getAttribute('aria-pressed') === 'true';
      pwBtn.setAttribute('aria-pressed', String(!isLocked));
      $('pw-icon').textContent = isLocked ? 'lock_open' : 'lock';
      $('pw-label').textContent = isLocked ? 'Public' : 'Password';
    });
    const publishBtn = $('btn-publish-now');
    if (publishBtn) publishBtn.addEventListener('click', () => {
      $('publish-label').textContent = 'Publishing...';
      setTimeout(() => { $('publish-label').textContent = 'Published!'; setTimeout(() => { $('publish-label').textContent = 'Publish changes'; }, 2000); }, 1200);
    });
    const expandGraphBtn = $('btn-expand-pub-graph');
    if (expandGraphBtn) expandGraphBtn.addEventListener('click', () => {
      $('pub-graph-modal').hidden = false;
      const src = $('local-graph-svg');
      const dst = $('modal-graph-svg');
      if (src && dst) { dst.innerHTML = src.innerHTML; }
    });
    const closeGraphModal = $('btn-close-pub-graph-modal');
    if (closeGraphModal) closeGraphModal.addEventListener('click', () => { $('pub-graph-modal').hidden = true; });
    renderDoc('ownership');
  })();

  // ========== SYNC ==========
  $('btn-open-sync').addEventListener('click', () => {
    if (currentView === 'sync') { switchDesktopView('workspace'); return; }
    switchDesktopView('sync');
  });


  // ========== ENHANCED CANVAS JS ==========
  (function initEnhancedCanvas() {
    // More tools menu
    const moreBtn = $('btn-more-tools');
    const moreMenu = $('more-tools-menu');
    if (moreBtn && moreMenu) {
      moreBtn.addEventListener('click', (e) => { e.stopPropagation(); moreMenu.hidden = !moreMenu.hidden; moreBtn.setAttribute('aria-expanded', String(!moreMenu.hidden)); });
      document.addEventListener('click', (e) => { if (!moreMenu.hidden && !e.target.closest('#more-tools-menu') && !e.target.closest('#btn-more-tools')) { moreMenu.hidden = true; moreBtn.setAttribute('aria-expanded','false'); } });
    }
    // Generate modal
    const genModal = $('generate-modal');
    document.querySelectorAll('[data-open-generate]').forEach(btn => {
      btn.addEventListener('click', () => {
        if (genModal) { genModal.hidden = false; if (moreMenu) moreMenu.hidden = true; }
        const tab = btn.dataset.openGenerate;
        document.querySelectorAll('.gen-tab-btn').forEach(t => {
          const isActive = t.dataset.genTab === tab;
          t.setAttribute('aria-selected', String(isActive));
          t.classList.toggle('border-light-primary', isActive); t.classList.toggle('dark:border-dark-primary', isActive);
          t.classList.toggle('border-transparent', !isActive);
          t.classList.toggle('text-light-on-surface', isActive); t.classList.toggle('dark:text-dark-on-surface', isActive);
          t.classList.toggle('text-light-on-surface-variant', !isActive);
        });
        $('gen-panel-text').hidden = tab !== 'text';
        $('gen-panel-mermaid').hidden = tab !== 'mermaid';
        $('gen-panel-wireframe').hidden = tab !== 'wireframe';
      });
    });
    document.querySelectorAll('.gen-tab-btn').forEach(btn => {
      btn.addEventListener('click', () => {
        const tab = btn.dataset.genTab;
        document.querySelectorAll('.gen-tab-btn').forEach(t => {
          const isActive = t.dataset.genTab === tab;
          t.setAttribute('aria-selected', String(isActive));
          t.classList.toggle('border-light-primary', isActive); t.classList.toggle('dark:border-dark-primary', isActive);
          t.classList.toggle('border-transparent', !isActive);
          t.classList.toggle('text-light-on-surface', isActive); t.classList.toggle('text-light-on-surface-variant', !isActive);
        });
        $('gen-panel-text').hidden = tab !== 'text';
        $('gen-panel-mermaid').hidden = tab !== 'mermaid';
        $('gen-panel-wireframe').hidden = tab !== 'wireframe';
      });
    });
    const closeGen = $('close-generate-modal');
    if (closeGen) closeGen.addEventListener('click', () => { genModal.hidden = true; });
    // Mermaid live preview
    const mermaidEditor = $('mermaid-editor');
    const mermaidPreview = $('mermaid-preview-content');
    let mermaidCounter = 0;
    async function renderMermaid() {
      if (!mermaidEditor || !mermaidPreview) return;
      const code = mermaidEditor.value.trim();
      if (!code) { mermaidPreview.innerHTML = '<p class="text-light-on-surface-variant font-body text-body-sm">Type Mermaid syntax on the left...</p>'; return; }
      try {
        const id = 'mermaid-svg-' + (++mermaidCounter);
        const { svg } = await mermaid.render(id, code);
        mermaidPreview.innerHTML = svg;
      } catch (e) {
        mermaidPreview.innerHTML = '<p class="text-red-600 font-mono text-mono-sm">Syntax error: ' + e.message.split('\n')[0] + '</p>';
      }
    }
    if (mermaidEditor) {
      mermaidEditor.addEventListener('input', () => { clearTimeout(mermaidEditor._debounce); mermaidEditor._debounce = setTimeout(renderMermaid, 400); });
      setTimeout(renderMermaid, 100);
    }
    // Insert mermaid diagram into canvas
    const insertMermaid = $('btn-insert-mermaid');
    if (insertMermaid) insertMermaid.addEventListener('click', () => {
      if (mermaidPreview && mermaidPreview.querySelector('svg')) {
        const svgEl = mermaidPreview.querySelector('svg');
        const clone = svgEl.cloneNode(true);
        clone.setAttribute('width', '300'); clone.setAttribute('height', '200');
        clone.style.position = 'absolute'; clone.style.left = '400px'; clone.style.top = '300px';
        const viewport = $('canvas-viewport');
        if (viewport) viewport.appendChild(clone);
        insertMermaid.textContent = 'Inserted!';
        setTimeout(() => { insertMermaid.innerHTML = 'Insert <span class="material-symbols-outlined text-[16px]">arrow_forward</span>'; }, 1500);
        genModal.hidden = true;
      }
    });
    // Text-to-diagram: prompt presets fill input
    document.querySelectorAll('[data-prompt-preset]').forEach(btn => {
      btn.addEventListener('click', () => {
        const input = $('text-to-diagram-input');
        if (input) { input.value = btn.dataset.promptPreset; input.focus(); }
      });
    });
    // Text-to-diagram generate button — renders inline in text panel
    let textGenMermaidCode = '';
    const runTextGen = $('btn-run-text-gen');
    if (runTextGen) runTextGen.addEventListener('click', async () => {
      const input = $('text-to-diagram-input');
      if (!input || !input.value.trim()) return;
      const prompt = input.value.trim().toLowerCase();
      runTextGen.disabled = true;
      runTextGen.innerHTML = '<span class="material-symbols-outlined text-[16px] animate-spin">progress_activity</span>';
      await new Promise(r => setTimeout(r, 800));
      let mCode = '';
      if (prompt.includes('borrow') || prompt.includes('lifetime')) {
        mCode = 'flowchart TD\n  A[Value created] -->|&borrow| B[Shared ref &T]\n  A -->|&mut borrow| C[Mutable ref &mut T]\n  B --> D[Read only]\n  C --> E[Read + Write]\n  D --> F[Borrow ends]\n  E --> F';
      } else if (prompt.includes('async') || prompt.includes('tokio') || prompt.includes('actor')) {
        mCode = 'sequenceDiagram\n  participant Main\n  participant Spawner\n  participant Task1\n  participant Task2\n  Main->>Spawner: tokio::spawn\n  Spawner->>Task1: async move {}\n  Spawner->>Task2: async move {}\n  Task1-->>Spawner: JoinHandle\n  Task2-->>Spawner: JoinHandle\n  Spawner-->>Main: await join_all';
      } else if (prompt.includes('ownership') || prompt.includes('move')) {
        mCode = 'flowchart LR\n  S1([let s1 = String]) -->|move| S2[let s2 = s1]\n  S2 --> Drop[s2.drop]\n  S1 -.->|invalidated| X[cannot use s1]';
      } else {
        mCode = 'flowchart TD\n  A[Start] --> B{Decision}\n  B -->|Yes| C[Action 1]\n  B -->|No| D[Action 2]\n  C --> E[End]\n  D --> E';
      }
      textGenMermaidCode = mCode;
      const preview = $('text-gen-preview');
      const diagramDiv = $('text-gen-diagram');
      if (preview && diagramDiv) {
        preview.hidden = false;
        try {
          const { svg } = await mermaid.render('text-gen-mmd-' + Date.now(), mCode);
          diagramDiv.innerHTML = svg;
        } catch (e) { diagramDiv.innerHTML = '<p class="text-light-error text-body-sm">Render error: ' + e.message + '</p>'; }
      }
      runTextGen.disabled = false;
      runTextGen.innerHTML = '<span class="material-symbols-outlined text-[16px]">arrow_upward</span>';
    });
    // Text-gen inline Insert button
    const textGenInsert = $('btn-text-gen-insert');
    if (textGenInsert) textGenInsert.addEventListener('click', () => {
      const diagramDiv = $('text-gen-diagram');
      const viewport = $('canvas-viewport');
      if (diagramDiv && viewport) {
        const clone = diagramDiv.querySelector('svg');
        if (clone) {
          const wrapper = document.createElement('div');
          wrapper.style.cssText = 'position:absolute;left:50%;top:50%;transform:translate(-50%,-50%)';
          wrapper.innerHTML = clone.outerHTML;
          viewport.appendChild(wrapper);
        }
      }
      textGenInsert.textContent = 'Inserted!';
      setTimeout(() => { textGenInsert.innerHTML = '<span class="material-symbols-outlined text-[16px]">add</span>Insert'; }, 1500);
      $('generate-modal').hidden = true;
    });
    // Text-gen inline Copy Mermaid button
    const textGenCopy = $('btn-text-gen-copy');
    if (textGenCopy) textGenCopy.addEventListener('click', async () => {
      if (textGenMermaidCode) {
        try { await navigator.clipboard.writeText(textGenMermaidCode); } catch {}
        textGenCopy.textContent = 'Copied!';
        setTimeout(() => { textGenCopy.innerHTML = '<span class="material-symbols-outlined text-[16px]">content_copy</span>Copy Mermaid'; }, 1500);
      }
    });
    // Library drawer
    const libDrawer = $('library-drawer');
    const closeLib = $('close-library-drawer');
    if (closeLib && libDrawer) closeLib.addEventListener('click', () => { libDrawer.hidden = true; });
    const openLib = $('btn-open-library');
    if (openLib && libDrawer) openLib.addEventListener('click', () => { libDrawer.hidden = !libDrawer.hidden; });
    // About dialog
    const aboutBtn = $('btn-open-about');
    const aboutModal = $('about-modal');
    if (aboutBtn && aboutModal) aboutBtn.addEventListener('click', () => { aboutModal.hidden = false; });
    // Element selection on SVG
    const svg = $('excali-svg');
    if (svg) {
      svg.addEventListener('click', e => {
        const el = e.target.closest('.excali-el');
        svg.querySelectorAll('.excali-el').forEach(g => { g.removeAttribute('data-selected'); const shape = g.querySelector('.excali-shape'); if (shape) shape.removeAttribute('filter'); });
        if (el) {
          el.setAttribute('data-selected','true');
          const name = el.dataset.elName || '';
          const nameEl = $('selected-element-name');
          if (nameEl) nameEl.textContent = name;
        }
      });
    }
    // Zoom
    let zoomLevel = 100;
    const viewport = $('canvas-viewport');
    const zoomLabel = $('zoom-label');
    function applyZoom() { if (viewport) viewport.style.transform = 'scale('+(zoomLevel/100)+')'; if (zoomLabel) zoomLabel.textContent = zoomLevel+'%'; }
    const zoomIn = $('btn-zoom-in'); if (zoomIn) zoomIn.addEventListener('click', () => { zoomLevel = Math.min(200, zoomLevel+10); applyZoom(); });
    const zoomOut = $('btn-zoom-out'); if (zoomOut) zoomOut.addEventListener('click', () => { zoomLevel = Math.max(25, zoomLevel-10); applyZoom(); });
    // Undo/Redo stubs
    let undoStack = [], redoStack = [];
    const undoBtn = $('btn-undo'); if (undoBtn) undoBtn.addEventListener('click', () => { /* stub */ });
    const redoBtn = $('btn-redo'); if (redoBtn) redoBtn.addEventListener('click', () => { /* stub */ });
    // Duplicate/Delete
    const dupBtn = $('btn-duplicate-el'); if (dupBtn) dupBtn.addEventListener('click', () => {
      if (!svg) return;
      const sel = svg.querySelector('[data-selected="true"]');
      if (!sel) return;
      const clone = sel.cloneNode(true);
      const t = sel.getAttribute('transform') || '';
      const m = t.match(/translate\((\d+),(\d+)\)/);
      if (m) clone.setAttribute('transform', 'translate('+(+m[1]+20)+','+(+m[2]+20)+')');
      svg.querySelector('#canvas-user-layer').appendChild(clone);
    });
    const delBtn = $('btn-delete-el'); if (delBtn) delBtn.addEventListener('click', () => {
      if (!svg) return;
      const sel = svg.querySelector('[data-selected="true"]');
      if (sel) sel.remove();
    });
    // Inspector property buttons
    document.querySelectorAll('.prop-stroke').forEach(btn => {
      btn.addEventListener('click', () => {
        if (!svg) return;
        const sel = svg.querySelector('[data-selected="true"]');
        if (!sel) return;
        const shape = sel.querySelector('.excali-shape');
        if (shape) shape.setAttribute('stroke', btn.dataset.stroke);
      });
    });
    document.querySelectorAll('.prop-fill').forEach(btn => {
      btn.addEventListener('click', () => {
        if (!svg) return;
        const sel = svg.querySelector('[data-selected="true"]');
        if (!sel) return;
        const shape = sel.querySelector('.excali-shape');
        if (shape) shape.setAttribute('fill', btn.dataset.fill);
      });
    });
    document.querySelectorAll('.prop-width').forEach(btn => {
      btn.addEventListener('click', () => {
        if (!svg) return;
        const sel = svg.querySelector('[data-selected="true"]');
        if (!sel) return;
        const shape = sel.querySelector('.excali-shape');
        if (shape) shape.setAttribute('stroke-width', btn.dataset.width);
        document.querySelectorAll('.prop-width').forEach(b => {
          b.classList.toggle('bg-light-surface-variant', b===btn); b.classList.toggle('text-light-primary', b===btn);
          b.classList.toggle('border-light-primary', b===btn);
          b.classList.toggle('bg-light-surface-container-lowest', b!==btn); b.classList.toggle('text-light-on-surface-variant', b!==btn);
        });
      });
    });
    document.querySelectorAll('.prop-sloppy').forEach(btn => {
      btn.addEventListener('click', () => {
        if (!svg) return;
        const sel = svg.querySelector('[data-selected="true"]');
        if (!sel) return;
        const shape = sel.querySelector('.excali-shape');
        if (shape) { const v = btn.dataset.sloppy; shape.setAttribute('stroke-dasharray', v === 'none' ? '' : v); }
        document.querySelectorAll('.prop-sloppy').forEach(b => {
          b.classList.toggle('bg-light-surface-variant', b===btn); b.classList.toggle('text-light-primary', b===btn);
          b.classList.toggle('border-light-primary', b===btn);
          b.classList.toggle('bg-light-surface-container-lowest', b!==btn); b.classList.toggle('text-light-on-surface-variant', b!==btn);
        });
      });
    });
    // Opacity slider
    const opSlider = $('prop-opacity');
    if (opSlider) opSlider.addEventListener('input', () => {
      const val = opSlider.value;
      $('prop-opacity-val').textContent = val + '%';
      if (!svg) return;
      const sel = svg.querySelector('[data-selected="true"]');
      if (sel) sel.style.opacity = val / 100;
    });
    // Library stencil insertion
    document.querySelectorAll('[data-lib-stencil]').forEach(btn => {
      btn.addEventListener('click', () => {
        if (!svg) return;
        const layer = svg.querySelector('#canvas-user-layer');
        const g = document.createElementNS('http://www.w3.org/2000/svg','g');
        g.classList.add('excali-el','cursor-pointer');
        g.setAttribute('data-el-name', btn.dataset.libStencil);
        g.setAttribute('transform','translate(400,250)');
        const r = document.createElementNS('http://www.w3.org/2000/svg','rect');
        r.classList.add('excali-shape');
        r.setAttribute('x','0'); r.setAttribute('y','0'); r.setAttribute('width','140'); r.setAttribute('height','60');
        r.setAttribute('rx','6'); r.setAttribute('fill','#FEDAD8'); r.setAttribute('stroke','#7B0015'); r.setAttribute('stroke-width','2');
        const t = document.createElementNS('http://www.w3.org/2000/svg','text');
        t.setAttribute('x','12'); t.setAttribute('y','35'); t.setAttribute('fill','#7B0015');
        t.setAttribute('font-size','12'); t.setAttribute('font-family','Space Mono');
        t.textContent = btn.querySelector('.font-headline').textContent;
        g.appendChild(r); g.appendChild(t); layer.appendChild(g);
        if (libDrawer) libDrawer.hidden = true;
      });
    });
  })();

  // ========== THEME ==========
  function toggleTheme() {
    document.documentElement.classList.toggle('dark');
    const isDark = document.documentElement.classList.contains('dark');
    $('theme-label').textContent = isDark ? 'Dark' : 'Light';
    const gml = $('graph-mode-label');
    if (gml && gml.textContent.includes('Mode')) gml.textContent = isDark ? 'Dark Mode' : 'Light Mode';
  }
  $('btn-toggle-theme').addEventListener('click', toggleTheme);
  if ($('m-dock-theme')) $('m-dock-theme').addEventListener('click', toggleTheme);

  // ========== VIEW MODE ==========
  document.querySelectorAll('.view-mode-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      const mode = btn.dataset.viewMode;
      $('pane-editor').hidden = mode === 'preview';
      $('pane-preview').hidden = mode === 'editor';
      document.querySelectorAll('.view-mode-btn').forEach(b => {
        const active = b === btn;
        b.setAttribute('aria-pressed', String(active));
        if (active) {
          b.classList.add('bg-light-surface-container-lowest','dark:bg-dark-surface-container-high','text-light-primary','dark:text-dark-primary','border','border-light-outline-variant','dark:border-dark-outline-variant');
        } else {
          b.classList.remove('bg-light-surface-container-lowest','dark:bg-dark-surface-container-high','text-light-primary','dark:text-dark-primary','border','border-light-outline-variant','dark:border-dark-outline-variant');
        }
      });
      $('status-view').textContent = (mode === 'split' ? 'Split View' : mode === 'editor' ? 'Editor' : 'Preview') + ' \xb7 UTF-8';
    });
  });

  // ========== MOBILE ==========
  var mobileView = 'preview'; // preview | editor | graph | qs

  function setMobileView(view) {
    mobileView = view;
    $('m-preview').hidden = view !== 'preview';
    $('m-editor').hidden = view !== 'editor';
    $('m-graph').hidden = view !== 'graph';
    $('m-quick-switcher').hidden = view !== 'qs';
    $('m-settings').hidden = view !== 'settings';
    $('m-graph-bar').hidden = view !== 'graph';
    $('m-graph-pills').hidden = view !== 'graph';
    $('m-mode-switcher').hidden = (view === 'graph' || view === 'qs' || view === 'settings');
    $('m-dock').hidden = (view === 'qs' || view === 'settings');
    // Update header for settings
    if ($('m-header')) {
      const title = $('m-header').querySelector('.truncate');
      if (view === 'settings' && title) title.textContent = 'Vault Settings';
      else if (title) title.textContent = 'RUST VAULT';
    }
  }

  document.querySelectorAll('.m-mode-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      const isEditor = btn.dataset.mMode === 'editor';
      setMobileView(isEditor ? 'editor' : 'preview');
      document.querySelectorAll('.m-mode-btn').forEach(b => {
        const active = b === btn;
        b.setAttribute('aria-pressed', String(active));
        if (active) {
          b.classList.add('bg-light-surface-container-lowest','text-light-primary','border','border-light-outline-variant');
          b.classList.remove('text-light-on-surface-variant');
        } else {
          b.classList.remove('bg-light-surface-container-lowest','text-light-primary','border','border-light-outline-variant');
          b.classList.add('text-light-on-surface-variant');
        }
      });
    });
  });

  if ($('m-open-drawer')) $('m-open-drawer').addEventListener('click', () => { $('m-drawer').hidden = false; });
  if ($('m-dock-vault')) $('m-dock-vault').addEventListener('click', () => { $('m-drawer').hidden = false; });
  if ($('m-close-drawer')) $('m-close-drawer').addEventListener('click', () => { $('m-drawer').hidden = true; });
  if ($('m-drawer-backdrop')) $('m-drawer-backdrop').addEventListener('click', () => { $('m-drawer').hidden = true; });

  // Mobile search (Quick Switcher)
  if ($('m-dock-search')) {
    $('m-dock-search').addEventListener('click', () => {
      setMobileView('qs');
      $('m-qs-input').value = '';
      $('m-qs-input').focus();
      mQsScope = 'all';
      updateMQSScopeBtns();
      renderMQSResults('');
    });
  }
  if ($('m-qs-back')) {
    $('m-qs-back').addEventListener('click', () => setMobileView('preview'));
  }
  if ($('m-qs-clear')) {
    $('m-qs-clear').addEventListener('click', () => { $('m-qs-input').value = ''; $('m-qs-input').focus(); renderMQSResults(''); });
  }
  if ($('m-qs-theme')) {
    $('m-qs-theme').addEventListener('click', toggleTheme);
  }
  if ($('m-qs-input')) {
    $('m-qs-input').addEventListener('input', e => renderMQSResults(e.target.value));
  }

  function updateMQSScopeBtns() {
    document.querySelectorAll('.m-scope-btn').forEach(b => {
      const active = b.dataset.mScope === mQsScope;
      b.setAttribute('aria-pressed', String(active));
      b.classList.toggle('bg-light-primary-container', active);
      b.classList.toggle('dark:bg-dark-primary-container', active);
      b.classList.toggle('text-light-on-primary', active);
      b.classList.toggle('bg-light-surface-variant', !active);
      b.classList.toggle('dark:bg-dark-surface-variant', !active);
      b.classList.toggle('text-light-primary', !active);
      b.classList.toggle('dark:text-dark-primary', !active);
    });
  }
  document.querySelectorAll('.m-scope-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      mQsScope = btn.dataset.mScope;
      updateMQSScopeBtns();
      renderMQSResults($('m-qs-input').value);
    });
  });

  function renderMQSResults(q) {
    const filtered = q ? files.filter(f => f.toLowerCase().includes(q.toLowerCase())) : files;
    mQsSelected = filtered[0] || null;
    let html = '';

    if (mQsScope === 'all' || mQsScope === 'notes') {
      html += '<section class="flex flex-col gap-gutter-xs">';
      html += '<div class="flex items-center justify-between px-gutter-xs"><span class="font-headline text-label-sm uppercase tracking-wider text-light-primary-container dark:text-dark-primary">Best Matches</span><span class="font-mono text-mono-sm text-light-on-surface-variant tabular-nums">'+filtered.length+' notes</span></div>';
      html += '<div class="flex flex-col gap-gutter-xs">';
      filtered.slice(0, 6).forEach((f, i) => {
        const name = f.replace('.md','').split('/').pop();
        const folder = f.includes('/') ? f.split('/')[0] : f;
        const isFirst = i === 0;
        html += '<button type="button" data-mqs="'+esc(f)+'" class="w-full text-left rounded '
          + (isFirst ? 'bg-light-surface-variant dark:bg-dark-surface-container border border-light-primary dark:border-dark-primary' : 'bg-light-surface-container-low dark:bg-dark-surface-container-low border border-light-outline-variant dark:border-dark-outline-variant hover:border-dark-primary')
          + ' px-gutter-md py-gutter-sm flex items-center justify-between gap-gutter-sm">'
          + '<div class="flex items-start gap-gutter-sm min-w-0">'
          + '<span class="material-symbols-outlined text-[16px] '+(isFirst?'text-light-primary dark:text-dark-primary':'text-light-on-surface-variant dark:text-dark-on-surface-variant')+' mt-0.5 shrink-0" style="font-variation-settings:\'FILL\' 1">'+(isFirst?'diamond':'description')+'</span>'
          + '<div class="flex flex-col gap-gutter-2xs min-w-0"><span class="font-headline text-label-lg text-light-on-surface dark:text-dark-on-surface">'+esc(name)+'</span>'
          + '<span class="font-mono text-mono-sm text-light-on-surface-variant dark:text-dark-on-surface-variant">'+esc(folder)+'</span></div></div>'
          + '<span class="font-mono text-mono-sm '+(isFirst?'text-light-primary dark:text-dark-primary':'text-light-on-surface-variant')+' tabular-nums shrink-0">'+f.length * 100+'c</span></button>';
      });
      html += '</div></section>';
    }

    if (mQsScope === 'all' || mQsScope === 'tags') {
      html += '<section class="flex flex-col gap-gutter-xs">';
      html += '<div class="flex items-center justify-between px-gutter-xs"><span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Matching Tags</span><span class="font-mono text-mono-sm text-light-on-surface-variant tabular-nums">3 tags</span></div>';
      html += '<div class="flex flex-wrap gap-gutter-xs">';
      ['memory', 'async', 'learning'].forEach(t => {
        html += '<button type="button" class="px-gutter-md py-gutter-xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary font-headline text-label-md">#'+t+'</button>';
      });
      html += '</div></section>';
    }

    if (mQsScope === 'all' || mQsScope === 'commands') {
      html += '<section class="flex flex-col gap-gutter-xs">';
      html += '<div class="flex items-center justify-between px-gutter-xs"><span class="font-headline text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">Commands</span><span class="font-mono text-mono-sm text-light-on-surface-variant">Actions</span></div>';
      html += '<div class="flex flex-col gap-gutter-xs">';
      html += '<button type="button" data-cmd="graph" class="w-full text-left rounded bg-light-surface-container-low dark:bg-dark-surface-container-low border border-light-outline-variant dark:border-dark-outline-variant px-gutter-md py-gutter-sm flex items-center justify-between gap-gutter-sm">'
        + '<div class="flex items-center gap-gutter-sm"><span class="material-symbols-outlined text-[16px] text-light-primary dark:text-dark-primary">hub</span><span class="font-headline text-label-md text-light-on-surface dark:text-dark-on-surface">Open Knowledge Graph</span></div>'
        + '<kbd class="font-mono text-mono-sm px-gutter-xs rounded-sm bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant text-light-on-surface-variant">⌘G</kbd></button>';
      html += '<button type="button" data-cmd="new" class="w-full text-left rounded bg-light-surface-container-low dark:bg-dark-surface-container-low border border-light-outline-variant dark:border-dark-outline-variant px-gutter-md py-gutter-sm flex items-center justify-between gap-gutter-sm">'
        + '<div class="flex items-center gap-gutter-sm"><span class="material-symbols-outlined text-[16px] text-light-primary dark:text-dark-primary">add_circle</span><span class="font-headline text-label-md text-light-on-surface dark:text-dark-on-surface">Create New Concept Note</span></div>'
        + '<kbd class="font-mono text-mono-sm px-gutter-xs rounded-sm bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant text-light-on-surface-variant">⌘N</kbd></button>';
      html += '</div></section>';
    }

    $('m-qs-results').innerHTML = html;
    $('m-qs-count').textContent = 'FTS5 \xb7 ' + files.length;
    $('m-qs-open-label').textContent = mQsSelected ? 'Open ' + mQsSelected.replace('.md','').split('/').pop() : 'Select a note';

    $('m-qs-results').querySelectorAll('[data-mqs]').forEach(el => {
      el.addEventListener('click', () => {
        mQsSelected = el.dataset.mqs;
        $('m-qs-open-label').textContent = 'Open ' + mQsSelected.replace('.md','').split('/').pop();
      });
    });
    $('m-qs-results').querySelectorAll('[data-cmd]').forEach(el => {
      el.addEventListener('click', () => {
        if (el.dataset.cmd === 'graph') { setMobileView('graph'); loadMobileGraph(); }
        else if (el.dataset.cmd === 'new') { setMobileView('preview'); newNote(); }
      });
    });
  }

  if ($('m-qs-open')) {
    $('m-qs-open').addEventListener('click', () => {
      if (mQsSelected) { setMobileView('preview'); openFile(mQsSelected); }
    });
  }

  // Mobile graph
  if ($('m-dock-graph')) {
    $('m-dock-graph').addEventListener('click', async () => {
      setMobileView('graph');
      await loadMobileGraph();
    });
  }

  if ($('m-insp-open')) {
    $('m-insp-open').addEventListener('click', () => {
      const id = selectedNode && selectedNode.id; if (id) { setMobileView('preview'); openFile(id); }
    });
  }

  async function loadMobileGraph() {
    if (!graphData) graphData = await api('/api/graph');
    const nodes = graphData.nodes || [];
    const edges = graphData.edges || [];
    $('m-graph-count').textContent = nodes.length + 'n \xb7 ' + edges.length + 'e';
    drawMobileGraph();
  }

  function drawMobileGraph() {
    const c = $('m-graph-canvas');
    if (!c) return;
    const rect = c.parentElement.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const W = rect.width, H = rect.height;
    c.width = W * dpr; c.height = H * dpr;
    c.style.width = W + 'px'; c.style.height = H + 'px';
    const ctx = c.getContext('2d');
    ctx.scale(dpr, dpr);
    if (!graphData || !graphData.nodes.length) return;
    const isDark = document.documentElement.classList.contains('dark');

    const mNodes = graphData.nodes.map((n, i) => {
      const angle = (2 * Math.PI * i) / graphData.nodes.length;
      const r = Math.min(W, H) * 0.3;
      return {
        id: n.id,
        name: (n.label || n.id).replace('.md','').split('/').pop(),
        x: W/2 + r * Math.cos(angle),
        y: H/2 + r * Math.sin(angle),
        links: 0
      };
    });
    const mIdx = {};
    graphData.nodes.forEach((n, i) => { mIdx[n.id] = i; });
    const mEdges = (graphData.edges || []).map(e => ({ si: mIdx[e.source], ti: mIdx[e.target] })).filter(e => e.si !== undefined && e.ti !== undefined);
    mEdges.forEach(e => { mNodes[e.si].links++; mNodes[e.ti].links++; });

    // Edges
    mEdges.forEach(e => {
      const a = mNodes[e.si], b = mNodes[e.ti];
      ctx.beginPath(); ctx.moveTo(a.x, a.y); ctx.lineTo(b.x, b.y);
      ctx.strokeStyle = isDark ? '#594140' : '#E1BFBD';
      ctx.lineWidth = 1; ctx.setLineDash([6, 6]); ctx.stroke(); ctx.setLineDash([]);
    });

    // Nodes
    mNodes.forEach(n => {
      const r = Math.max(6, Math.min(14, 5 + n.links * 2));
      ctx.beginPath(); ctx.arc(n.x, n.y, r, 0, Math.PI*2);
      ctx.fillStyle = n.links > 2 ? (isDark ? '#FFB3B1' : '#9E1C28') : (isDark ? '#9E1C28' : '#8B4C56');
      ctx.fill();
      ctx.beginPath(); ctx.arc(n.x, n.y, Math.max(r*0.35, 2), 0, Math.PI*2);
      ctx.fillStyle = isDark ? '#131314' : '#FFF'; ctx.fill();
      ctx.font = '10px "Space Grotesk"'; ctx.textAlign = 'center';
      ctx.fillStyle = isDark ? '#E4E2E2' : '#1B1B1C';
      ctx.fillText(n.name, n.x, n.y - r - 5);
    });

    c.onclick = ev => {
      const cr = c.getBoundingClientRect();
      const x = ev.clientX - cr.left, y = ev.clientY - cr.top;
      let hit = null;
      mNodes.forEach(n => {
        const r = Math.max(6, Math.min(14, 5 + n.links * 2));
        const dx = n.x - x, dy = n.y - y;
        if (dx*dx + dy*dy < (r+8)*(r+8)) hit = n;
      });
      if (hit) {
        selectedNode = { id: hit.id, label: hit.name };
        $('m-insp-title').textContent = hit.name;
        $('m-insp-folder').textContent = hit.id.includes('/') ? hit.id.split('/')[0] : '';
        $('m-insp-chars').textContent = Math.floor(Math.random()*3000+500)+' chars';
        $('m-insp-desc').textContent = 'Concept note in the vault';
      }
    };
  }

  // ========== MOBILE SETTINGS ==========
  if ($('m-settings-theme')) $('m-settings-theme').addEventListener('click', toggleTheme);
  if ($('m-settings-browse')) $('m-settings-browse').addEventListener('click', () => {});

  document.querySelectorAll('.mset-cat-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      const cat = btn.dataset.msetCat;
      document.querySelectorAll('.mset-cat-btn').forEach(b => {
        const active = b === btn;
        b.setAttribute('aria-pressed', String(active));
        b.classList.toggle('bg-light-primary-container', active);
        b.classList.toggle('dark:bg-dark-primary-container', active);
        b.classList.toggle('text-light-on-primary', active);
        b.classList.toggle('bg-light-surface-variant', !active);
        b.classList.toggle('dark:bg-dark-surface-variant', !active);
        b.classList.toggle('text-light-primary', !active);
        b.classList.toggle('dark:text-dark-primary', !active);
      });
      document.querySelectorAll('section[data-mset-section]').forEach(sec => {
        sec.hidden = (cat !== 'all' && sec.dataset.msetSection !== cat);
      });
    });
  });

  // Long-press or swipe-up on mobile header logo opens settings
  if ($('m-open-drawer')) {
    $('m-open-drawer').addEventListener('dblclick', () => setMobileView('settings'));
  }

  // ========== TAB SYSTEM ==========
  // Starts as an empty tab: a note opened later (or restored) takes it over.
  var tabs = [{ id: 'tab-1', type: 'new', title: 'New tab', icon: 'add', file: null }];
  var activeTabId = 'tab-1';
  var tabCounter = 1;

  function renderTabs() {
    const list = $('tab-list');
    if (!list) return;
    list.innerHTML = '';
    const sorted = [...tabs].sort((a, b) => (b.pinned ? 1 : 0) - (a.pinned ? 1 : 0));
    sorted.forEach(t => {
      const el = document.createElement('div');
      el.className = 'h-full flex items-center gap-gutter-2xs px-gutter-sm border-r border-light-outline-variant dark:border-dark-outline-variant cursor-pointer text-label-sm whitespace-nowrap select-none ' +
        (t.id === activeTabId ? 'bg-light-surface-container-lowest dark:bg-dark-surface-container-lowest text-light-on-surface dark:text-dark-on-surface' : 'text-light-on-surface-variant dark:text-dark-on-surface-variant hover:bg-light-surface-container');
      const pinIcon = t.pinned ? '<span class="material-symbols-outlined text-[10px] text-light-primary dark:text-dark-primary">push_pin</span>' : '';
      el.innerHTML = pinIcon + '<span class="material-symbols-outlined text-[14px]">' + (t.icon || 'description') + '</span>' +
        '<span class="max-w-[120px] truncate">' + (t.title || 'New tab') + '</span>' +
        (!t.pinned && tabs.length > 1 ? '<button type="button" class="tab-close w-4 h-4 flex items-center justify-center rounded-sm hover:bg-light-surface-container-high ml-1"><span class="material-symbols-outlined text-[12px]">close</span></button>' : '');
      el.addEventListener('click', (e) => {
        if (e.target.closest('.tab-close')) { closeTab(t.id); return; }
        activateTab(t.id);
      });
      el.addEventListener('contextmenu', (e) => {
        e.preventDefault();
        showTabContextMenu(t.id, e.clientX, e.clientY);
      });
      list.appendChild(el);
    });
  }

  function activateTab(id) {
    activeTabId = id;
    const t = tabs.find(x => x.id === id);
    if (!t) return;
    renderTabs();
    if (t.type === 'new') {
      $('new-tab-page').hidden = false;
      $('workspace-view').hidden = true;
      $('base-view').hidden = true;
    } else if (t.type === 'base') {
      $('new-tab-page').hidden = true;
      $('workspace-view').hidden = true;
      $('base-view').hidden = false;
      renderBaseView();
    } else {
      $('new-tab-page').hidden = true;
      $('base-view').hidden = true;
      if (currentView === 'workspace') $('workspace-view').hidden = false;
      if (t.file) openFile(t.file);
    }
  }

  function addNewTab() {
    tabCounter++;
    const t = { id: 'tab-' + tabCounter, type: 'new', title: 'New tab', icon: 'add', file: null };
    tabs.push(t);
    activateTab(t.id);
  }

  function closeTab(id) {
    if (tabs.length <= 1) return;
    const idx = tabs.findIndex(x => x.id === id);
    tabs = tabs.filter(x => x.id !== id);
    if (activeTabId === id) {
      activateTab(tabs[Math.min(idx, tabs.length - 1)].id);
    } else {
      renderTabs();
    }
  }

  function openFileInTab(path) {
    const existing = tabs.find(t => t.file === path);
    if (existing) { activateTab(existing.id); return; }
    const active = tabs.find(t => t.id === activeTabId);
    if (active && (active.type === 'new' || active.type === 'workspace')) {
      active.type = 'workspace';
      active.file = path;
      active.title = path.replace('.md', '').split('/').pop();
      active.icon = 'description';
      activateTab(active.id);
    } else {
      tabCounter++;
      const t = { id: 'tab-' + tabCounter, type: 'workspace', title: path.replace('.md', '').split('/').pop(), icon: 'description', file: path };
      tabs.push(t);
      activateTab(t.id);
    }
  }

  $('btn-new-tab').addEventListener('click', addNewTab);

  document.querySelectorAll('[data-newtab-action]').forEach(btn => {
    btn.addEventListener('click', () => {
      const action = btn.dataset.newtabAction;
      if (action === 'note') { newNote(); }
      else if (action === 'base') {
        const active = tabs.find(t => t.id === activeTabId);
        if (active) { active.type = 'base'; active.title = 'Untitled'; active.icon = 'grid_view'; }
        activateTab(activeTabId);
      }
      else if (action === 'canvas') { switchDesktopView('canvas'); }
      else if (action === 'goto') { openQS(); }
    });
  });

  // Patch openFile to also update tab
  var _origOpenFile = window.openFile || openFile;
  var _patchedOpenFile = function(path) {
    openFileInTab(path);
    _origOpenFile(path);
  };

  // ========== RIGHT SIDEBAR ==========
  var activeRightPanel = null;

  document.querySelectorAll('.right-panel-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      const panel = btn.dataset.rightPanel;
      if (activeRightPanel === panel) {
        $('right-panel-content').hidden = true;
        activeRightPanel = null;
        btn.classList.remove('bg-light-surface-variant', 'dark:bg-dark-surface-variant', 'text-light-primary');
        return;
      }
      activeRightPanel = panel;
      document.querySelectorAll('.right-panel-btn').forEach(b => {
        b.classList.remove('bg-light-surface-variant', 'dark:bg-dark-surface-variant', 'text-light-primary');
      });
      btn.classList.add('bg-light-surface-variant', 'dark:bg-dark-surface-variant', 'text-light-primary');
      $('right-panel-content').hidden = false;
      $('right-panel-title').textContent = panel.charAt(0).toUpperCase() + panel.slice(1);
      updateRightPanel(panel);
    });
  });

  if ($('btn-close-right-panel')) {
    $('btn-close-right-panel').addEventListener('click', () => {
      $('right-panel-content').hidden = true;
      activeRightPanel = null;
      document.querySelectorAll('.right-panel-btn').forEach(b => {
        b.classList.remove('bg-light-surface-variant', 'dark:bg-dark-surface-variant', 'text-light-primary');
      });
    });
  }

  function updateRightPanel(panel) {
    const body = $('right-panel-body');
    if (!body) return;
    if (panel === 'outline') {
      const ta = $('editor-textarea');
      if (!ta || !ta.value.trim()) {
        body.innerHTML = '<p class="text-body-sm text-light-on-surface-variant">No headings found.</p>';
        return;
      }
      const lines = ta.value.split('\n');
      let html = '';
      lines.forEach((line, lineIdx) => {
        const m = line.match(/^(#{1,6})\s+(.+)/);
        if (m) {
          const level = m[1].length;
          const text = m[2];
          html += '<div class="py-gutter-2xs cursor-pointer hover:text-light-on-surface dark:hover:text-dark-on-surface transition-colors" data-scroll-line="' + lineIdx + '" style="padding-left:' + ((level - 1) * 12) + 'px"><span class="text-light-primary dark:text-dark-primary mr-1">H' + level + '</span>' + esc(text) + '</div>';
        }
      });
      body.innerHTML = html || '<p class="text-body-sm text-light-on-surface-variant">No headings found.</p>';
      body.querySelectorAll('[data-scroll-line]').forEach(el => {
        el.addEventListener('click', () => {
          const lineNum = parseInt(el.dataset.scrollLine);
          const ta = $('editor-textarea');
          if (!ta) return;
          const lines = ta.value.split('\n');
          let pos = 0;
          for (let i = 0; i < lineNum && i < lines.length; i++) pos += lines[i].length + 1;
          ta.setSelectionRange(pos, pos);
          ta.focus();
          const lineH = parseFloat(getComputedStyle(ta).lineHeight) || 26;
          ta.scrollTop = lineNum * lineH - ta.clientHeight / 3;
        });
      });
    } else if (panel === 'backlinks') {
      if (!currentFile) {
        body.innerHTML = '<p class="text-body-sm text-light-on-surface-variant">No file open.</p>';
        return;
      }
      body.innerHTML = '<p class="text-body-sm text-light-on-surface-variant">Loading...</p>';
      api('/api/backlinks?path=' + encodeURIComponent(currentFile)).then(bl => {
        if (!bl || bl.length === 0) {
          body.innerHTML = '<p class="text-body-sm text-light-on-surface-variant">No backlinks found.</p>';
          return;
        }
        body.innerHTML = '<div class="flex flex-col gap-gutter-xs">' + bl.map(b => {
          const p = b.path || b;
          const d = b.display || (typeof b === 'string' ? b : p).replace('.md', '');
          return '<button type="button" data-bl-open="' + esc(p) + '" class="flex items-center gap-gutter-xs px-gutter-xs py-gutter-2xs rounded hover:bg-light-surface-container text-left"><span class="material-symbols-outlined text-[14px] text-light-primary dark:text-dark-primary">description</span><span class="text-body-sm truncate">' + esc(d) + '</span></button>';
        }).join('') + '</div>';
        body.querySelectorAll('[data-bl-open]').forEach(el => {
          el.addEventListener('click', () => openFile(el.dataset.blOpen));
        });
      });
    } else if (panel === 'tags') {
      const content = $('editor-textarea') ? $('editor-textarea').value : '';
      const tagMatches = content.match(/#[a-zA-Z][\w/-]*/g) || [];
      const unique = [...new Set(tagMatches)];
      if (unique.length === 0) {
        body.innerHTML = '<p class="text-body-sm text-light-on-surface-variant">No tags found.</p>';
      } else {
        body.innerHTML = '<div class="flex flex-wrap gap-gutter-xs">' + unique.map(t =>
          '<span class="px-gutter-xs py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary text-label-sm">' + esc(t) + '</span>'
        ).join('') + '</div>';
      }
    } else if (panel === 'bookmarks') {
      body.innerHTML = '<p class="text-body-sm text-light-on-surface-variant">No bookmarks yet. Right-click a file to bookmark it.</p>';
    } else if (panel === 'search') {
      body.innerHTML = '<input type="search" placeholder="Search in notes..." class="w-full mb-gutter-sm bg-light-surface-container dark:bg-dark-surface-container border border-light-outline-variant rounded px-gutter-sm py-gutter-2xs text-body-sm focus:ring-1 focus:ring-light-primary"><div id="right-search-results"></div>';
      const searchInput = body.querySelector('input[type="search"]');
      if (searchInput) {
        searchInput.addEventListener('input', async () => {
          const q = searchInput.value.trim();
          const results = $('right-search-results');
          if (!q) { results.innerHTML = ''; return; }
          const data = await api('/api/search?q=' + encodeURIComponent(q));
          results.innerHTML = (data || []).slice(0, 10).map(r =>
            '<button type="button" data-sr="' + esc(r.path) + '" class="w-full flex items-center gap-gutter-xs px-gutter-xs py-gutter-2xs rounded hover:bg-light-surface-container text-left text-body-sm"><span class="material-symbols-outlined text-[12px] text-light-primary">description</span>' + esc(r.path.replace('.md', '')) + '</button>'
          ).join('');
          results.querySelectorAll('[data-sr]').forEach(el => {
            el.addEventListener('click', () => openFile(el.dataset.sr));
          });
        });
      }
    }
  }

  // ========== VAULT SWITCHER ==========
  if ($('vault-switcher-btn')) {
    $('vault-switcher-btn').addEventListener('click', (e) => {
      e.stopPropagation();
      const popup = $('vault-switcher-popup');
      popup.hidden = !popup.hidden;
    });
  }
  document.addEventListener('click', () => {
    const popup = $('vault-switcher-popup');
    if (popup && !popup.hidden) popup.hidden = true;
  });
  if ($('vault-switcher-popup')) {
    $('vault-switcher-popup').addEventListener('click', e => e.stopPropagation());
    const manageBtn = $('vault-switcher-popup').querySelector('[data-vault-action="manage"]');
    if (manageBtn) {
      manageBtn.addEventListener('click', () => {
        $('vault-switcher-popup').hidden = true;
        $('vault-manager-modal').hidden = false;
      });
    }
  }

  // ========== BASE / DATABASE VIEW ==========
  function renderBaseView() {
    const tbody = $('base-table-body');
    const countEl = $('base-results-count');
    if (!tbody) return;
    const files = allFiles || [];
    tbody.innerHTML = '';
    files.forEach(f => {
      const tr = document.createElement('tr');
      tr.className = 'border-b border-light-outline-variant/40 dark:border-dark-outline-variant/40 hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high cursor-pointer';
      const name = f.replace('.md', '').split('/').pop();
      const isMd = f.endsWith('.md');
      const isBase = f.endsWith('.base');
      tr.innerHTML = '<td class="px-gutter-lg py-gutter-xs"><span class="text-light-primary dark:text-dark-primary">' + name + (isBase ? '<span class="ml-gutter-xs px-gutter-xs rounded bg-light-surface-container text-label-sm text-light-on-surface-variant">BASE</span>' : '') + '</span></td>';
      tr.addEventListener('click', () => openFile(f));
      tbody.appendChild(tr);
    });
    if (countEl) countEl.textContent = files.length + ' results';
  }

  // ========== STATUS BAR ENHANCEMENT ==========
  function updateStatusBar(content) {
    if (!content) content = '';
    const words = content.trim() ? content.trim().split(/\s+/).length : 0;
    const chars = content.length;
    if ($('status-words')) $('status-words').textContent = words + ' words';
    if ($('status-chars')) $('status-chars').textContent = chars + ' characters';
    updateFileProperties(content);
    if (activeRightPanel === 'outline') updateRightPanel('outline');
    if (activeRightPanel === 'tags') updateRightPanel('tags');
  }

  async function updateBacklinksCount() {
    if (!currentFile) { if ($('status-backlinks')) $('status-backlinks').textContent = ''; return; }
    try {
      const bl = await api('/api/backlinks?path=' + encodeURIComponent(currentFile));
      const n = bl ? bl.length : 0;
      if ($('status-backlinks')) $('status-backlinks').textContent = n ? '\u2190 ' + n + ' backlink' + (n > 1 ? 's' : '') : '0 backlinks';
    } catch(e) {}
  }

  // Hook into editor changes
  var _editorTa = $('editor-textarea');
  if (_editorTa) {
    _editorTa.addEventListener('input', () => updateStatusBar(_editorTa.value));
  }

  // ========== COMMAND PALETTE ==========
  var cmdCommands = [
    { id: 'new-note', label: 'New note', icon: 'add_circle', hotkey: '\u2318N', action: () => newNote() },
    { id: 'daily-note', label: 'Open daily note', icon: 'today', hotkey: '', action: () => openDailyNote() },
    { id: 'open-graph', label: 'Open graph', icon: 'hub', hotkey: '\u2318G', action: () => $('btn-toggle-graph').click() },
    { id: 'open-settings', label: 'Open settings', icon: 'settings', hotkey: '\u2318,', action: () => switchDesktopView('settings') },
    { id: 'open-canvas', label: 'Open canvas', icon: 'draw', hotkey: '', action: () => switchDesktopView('canvas') },
    { id: 'toggle-theme', label: 'Toggle theme', icon: 'contrast', hotkey: '', action: () => $('btn-toggle-theme').click() },
    { id: 'toggle-sidebar', label: 'Toggle left sidebar', icon: 'side_navigation', hotkey: '\u2318\\', action: () => toggleLeftSidebar() },
    { id: 'toggle-right', label: 'Toggle right sidebar', icon: 'right_panel_open', hotkey: '\u21e7\u2318\\', action: () => toggleRightSidebar() },
    { id: 'open-publish', label: 'Open publish', icon: 'rocket_launch', hotkey: '', action: () => switchDesktopView('publish') },
    { id: 'open-sync', label: 'Open sync', icon: 'sync', hotkey: '', action: () => switchDesktopView('sync') },
    { id: 'new-tab', label: 'New tab', icon: 'add', hotkey: '', action: () => addNewTab() },
    { id: 'close-tab', label: 'Close tab', icon: 'close', hotkey: '', action: () => { if (tabs.length > 1) closeTab(activeTabId); } },
    { id: 'split-view', label: 'Split view', icon: 'vertical_split', hotkey: '', action: () => { document.querySelector('[data-view-mode="split"]').click(); } },
    { id: 'reading-view', label: 'Toggle reading view', icon: 'menu_book', hotkey: '', action: () => { document.querySelector('[data-view-mode="preview"]').click(); } },
    { id: 'go-to-file', label: 'Go to file', icon: 'search', hotkey: '\u2318K', action: () => openQS() },
    { id: 'export-pdf', label: 'Export to PDF', icon: 'picture_as_pdf', hotkey: '', action: () => { alert('PDF export coming soon'); } },
  ];

  function toggleCmdPalette() {
    const cp = $('cmd-palette');
    if (!cp) return;
    cp.hidden = !cp.hidden;
    if (!cp.hidden) {
      $('cmd-input').value = '';
      $('cmd-input').focus();
      renderCmdList('');
    }
  }

  function renderCmdList(q) {
    const filtered = q ? cmdCommands.filter(c => c.label.toLowerCase().includes(q.toLowerCase())) : cmdCommands;
    const list = $('cmd-list');
    list.innerHTML = filtered.map(c =>
      '<button type="button" data-cmd="' + c.id + '" class="flex items-center justify-between px-gutter-md py-gutter-sm rounded hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high text-left">' +
      '<div class="flex items-center gap-gutter-sm"><span class="material-symbols-outlined text-[16px] text-light-primary dark:text-dark-primary">' + c.icon + '</span>' +
      '<span class="font-headline text-body-sm">' + c.label + '</span></div>' +
      (c.hotkey ? '<kbd class="font-mono text-mono-sm px-gutter-xs rounded-sm bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant text-light-on-surface-variant">' + c.hotkey + '</kbd>' : '') +
      '</button>'
    ).join('');
    list.querySelectorAll('[data-cmd]').forEach(el => {
      el.addEventListener('click', () => {
        const cmd = cmdCommands.find(c => c.id === el.dataset.cmd);
        if (cmd) { $('cmd-palette').hidden = true; cmd.action(); }
      });
    });
  }

  if ($('cmd-input')) {
    $('cmd-input').addEventListener('input', e => renderCmdList(e.target.value));
  }

  // ========== DAILY NOTES ==========
  async function openDailyNote() {
    const d = new Date();
    const yyyy = d.getFullYear();
    const mm = String(d.getMonth() + 1).padStart(2, '0');
    const dd = String(d.getDate()).padStart(2, '0');
    const name = yyyy + '-' + mm + '-' + dd + '.md';
    const existing = files.find(f => f === name || f === 'daily/' + name);
    if (existing) { openFile(existing); return; }
    const heading = '# ' + yyyy + '-' + mm + '-' + dd + '\n\n';
    await fetch('/api/file?path=' + encodeURIComponent(name), { method: 'POST', body: heading });
    await loadFiles();
    openFile(name);
  }

  // ========== FILE PROPERTIES ==========
  var propsCollapsed = false;

  function updateFileProperties(content) {
    const panel = $('file-properties');
    const entries = $('prop-entries');
    const countEl = $('prop-count');
    if (!panel || !entries) return;
    const fm = content.match(/^---\n([\s\S]*?)\n---/);
    if (!fm) { panel.hidden = true; return; }
    panel.hidden = false;
    const lines = fm[1].split('\n');
    const props = [];
    lines.forEach(line => {
      const m = line.match(/^(\w[\w\s]*?):\s*(.+)/);
      if (m) props.push({ key: m[1].trim(), value: m[2].trim() });
    });
    countEl.textContent = props.length + ' properties';
    if (propsCollapsed) { entries.hidden = true; return; }
    entries.hidden = false;
    entries.innerHTML = props.map(p => {
      const icon = p.key === 'tags' ? 'sell' : p.key === 'date' || p.key === 'created' ? 'calendar_today' : p.key === 'author' ? 'person' : 'data_object';
      if (p.key === 'tags') {
        const tagList = p.value.replace(/[\[\]]/g, '').split(',').map(t => t.trim()).filter(Boolean);
        return '<div class="flex items-start gap-gutter-sm"><span class="material-symbols-outlined text-[14px] text-light-on-surface-variant mt-0.5">' + icon + '</span><div class="flex flex-col gap-gutter-2xs"><span class="text-label-sm text-light-on-surface-variant">' + esc(p.key) + '</span><div class="flex flex-wrap gap-gutter-2xs">' +
          tagList.map(t => '<span class="px-gutter-xs py-gutter-2xs rounded-full bg-light-surface-variant dark:bg-dark-surface-variant text-light-primary dark:text-dark-primary text-label-sm">#' + esc(t) + '</span>').join('') +
          '</div></div></div>';
      }
      return '<div class="flex items-center gap-gutter-sm"><span class="material-symbols-outlined text-[14px] text-light-on-surface-variant">' + icon + '</span><span class="text-label-sm text-light-on-surface-variant w-20">' + esc(p.key) + '</span><span class="text-body-sm text-light-on-surface dark:text-dark-on-surface">' + esc(p.value) + '</span></div>';
    }).join('');
  }

  if ($('toggle-properties')) {
    $('toggle-properties').addEventListener('click', () => {
      propsCollapsed = !propsCollapsed;
      $('prop-chevron').textContent = propsCollapsed ? 'chevron_right' : 'expand_more';
      $('prop-entries').hidden = propsCollapsed;
    });
  }

  // ========== ENHANCED RIGHT PANELS ==========
  // Override updateRightPanel with better outline + backlinks
  var _origUpdateRightPanel = updateRightPanel;

  // ========== PIN TAB + CONTEXT MENU ==========
  var tabCtxTargetId = null;

  function showTabContextMenu(tabId, x, y) {
    tabCtxTargetId = tabId;
    const menu = $('tab-ctx-menu');
    if (!menu) return;
    const t = tabs.find(tx => tx.id === tabId);
    $('tab-ctx-pin-label').textContent = (t && t.pinned) ? 'Unpin tab' : 'Pin tab';
    menu.style.left = x + 'px';
    menu.style.top = y + 'px';
    menu.hidden = false;
  }

  document.addEventListener('click', () => {
    const tcm = $('tab-ctx-menu');
    if (tcm && !tcm.hidden) tcm.hidden = true;
  });

  if ($('tab-ctx-menu')) {
    $('tab-ctx-menu').querySelectorAll('[data-tab-ctx]').forEach(btn => {
      btn.addEventListener('click', (e) => {
        e.stopPropagation();
        $('tab-ctx-menu').hidden = true;
        if (!tabCtxTargetId) return;
        const action = btn.dataset.tabCtx;
        if (action === 'pin') {
          const t = tabs.find(tx => tx.id === tabCtxTargetId);
          if (t) { t.pinned = !t.pinned; renderTabs(); }
        } else if (action === 'close') {
          closeTab(tabCtxTargetId);
        } else if (action === 'close-others') {
          tabs = tabs.filter(t => t.id === tabCtxTargetId || t.pinned);
          if (!tabs.find(t => t.id === activeTabId)) activateTab(tabs[0].id);
          else renderTabs();
        }
      });
    });
  }

  // ========== VAULT FEATURES (port of the reference app's feature set) ==========
  // Small in-page modals instead of prompt()/confirm() so the page never blocks.
  function rvToast(msg, isError) {
    let t = $('rv-toast');
    if (!t) {
      t = document.createElement('div');
      t.id = 'rv-toast';
      t.className = 'fixed bottom-10 left-1/2 -translate-x-1/2 z-[80] px-gutter-md py-gutter-sm rounded shadow-lg text-body-sm transition-opacity';
      document.body.appendChild(t);
    }
    t.textContent = msg;
    t.style.background = isError ? '#93000A' : '#7B0015';
    t.style.color = '#fff';
    t.style.opacity = '1';
    clearTimeout(t._h);
    t._h = setTimeout(() => { t.style.opacity = '0'; }, 2200);
  }

  function rvModalShell(title) {
    const wrap = document.createElement('div');
    wrap.className = 'fixed inset-0 z-[70] flex items-start justify-center pt-24 bg-black/40';
    wrap.innerHTML = '<div class="w-[480px] max-w-[92vw] rounded-lg shadow-2xl bg-light-surface-container-lowest dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant overflow-hidden">' +
      '<div class="px-gutter-md pt-gutter-md text-label-sm uppercase tracking-wider text-light-on-surface-variant dark:text-dark-on-surface-variant">' + esc(title) + '</div>' +
      '<div class="rv-modal-body p-gutter-md"></div></div>';
    document.body.appendChild(wrap);
    return wrap;
  }

  function rvPrompt(title, initial, placeholder) {
    return new Promise(resolve => {
      const wrap = rvModalShell(title);
      const body = wrap.querySelector('.rv-modal-body');
      body.innerHTML = '<input type="text" class="w-full bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant rounded px-gutter-sm py-gutter-xs text-body-md focus:ring-1 focus:ring-light-primary" placeholder="' + esc(placeholder || '') + '">' +
        '<div class="flex justify-end gap-gutter-sm mt-gutter-md"><button type="button" data-x="cancel" class="px-gutter-md py-gutter-2xs rounded text-label-md">Cancel</button><button type="button" data-x="ok" class="px-gutter-md py-gutter-2xs rounded text-label-md text-white" style="background:#7B0015">OK</button></div>';
      const input = body.querySelector('input');
      input.value = initial || '';
      const done = v => { wrap.remove(); resolve(v); };
      body.querySelector('[data-x=ok]').onclick = () => done(input.value.trim() || null);
      body.querySelector('[data-x=cancel]').onclick = () => done(null);
      wrap.addEventListener('click', e => { if (e.target === wrap) done(null); });
      input.addEventListener('keydown', e => {
        if (e.key === 'Enter') { e.preventDefault(); done(input.value.trim() || null); }
        if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); done(null); }
      });
      setTimeout(() => { input.focus(); input.select(); }, 0);
    });
  }

  function rvConfirm(title, message, okLabel) {
    return new Promise(resolve => {
      const wrap = rvModalShell(title);
      const body = wrap.querySelector('.rv-modal-body');
      body.innerHTML = '<p class="text-body-md text-light-on-surface dark:text-dark-on-surface">' + esc(message) + '</p>' +
        '<div class="flex justify-end gap-gutter-sm mt-gutter-md"><button type="button" data-x="cancel" class="px-gutter-md py-gutter-2xs rounded text-label-md">Cancel</button><button type="button" data-x="ok" class="px-gutter-md py-gutter-2xs rounded text-label-md text-white" style="background:#93000A">' + esc(okLabel || 'OK') + '</button></div>';
      const done = v => { wrap.remove(); document.removeEventListener('keydown', onKey, true); resolve(v); };
      const onKey = e => { if (e.key === 'Escape') { e.stopPropagation(); done(false); } if (e.key === 'Enter') { e.preventDefault(); done(true); } };
      document.addEventListener('keydown', onKey, true);
      body.querySelector('[data-x=ok]').onclick = () => done(true);
      body.querySelector('[data-x=cancel]').onclick = () => done(false);
      wrap.addEventListener('click', e => { if (e.target === wrap) done(false); });
      setTimeout(() => body.querySelector('[data-x=ok]').focus(), 0);
    });
  }

  // Fuzzy picker (suggest modal): items are {label, sub?, value}.
  function rvPick(title, items, placeholder) {
    return new Promise(resolve => {
      const wrap = rvModalShell(title);
      const body = wrap.querySelector('.rv-modal-body');
      body.innerHTML = '<input type="text" class="w-full bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant rounded px-gutter-sm py-gutter-xs text-body-md focus:ring-1 focus:ring-light-primary" placeholder="' + esc(placeholder || 'Type to filter...') + '"><div class="rv-pick-list mt-gutter-sm max-h-72 overflow-y-auto flex flex-col"></div>';
      const input = body.querySelector('input');
      const list = body.querySelector('.rv-pick-list');
      let shown = [], sel = 0;
      const done = v => { wrap.remove(); resolve(v); };
      const render = () => {
        const q = input.value;
        shown = items.map(it => ({ it, s: fuzzyScore(q, it.label) })).filter(x => x.s !== null)
          .sort((a, b) => b.s - a.s).slice(0, 50).map(x => x.it);
        sel = Math.min(sel, Math.max(0, shown.length - 1));
        list.innerHTML = shown.length ? shown.map((it, i) =>
          '<button type="button" data-i="' + i + '" class="text-left px-gutter-sm py-gutter-xs rounded text-body-sm ' + (i === sel ? 'bg-light-surface-variant dark:bg-dark-surface-variant' : '') + '">' + esc(it.label) +
          (it.sub ? '<span class="ml-2 text-label-sm text-light-on-surface-variant">' + esc(it.sub) + '</span>' : '') + '</button>').join('')
          : '<p class="px-gutter-sm py-gutter-xs text-body-sm text-light-on-surface-variant">No matches.</p>';
        list.querySelectorAll('[data-i]').forEach(b => b.onclick = () => done(shown[+b.dataset.i].value));
        const active = list.querySelector('[data-i="' + sel + '"]');
        if (active) active.scrollIntoView({ block: 'nearest' });
      };
      input.addEventListener('input', () => { sel = 0; render(); });
      input.addEventListener('keydown', e => {
        if (e.key === 'ArrowDown') { e.preventDefault(); sel = Math.min(sel + 1, shown.length - 1); render(); }
        else if (e.key === 'ArrowUp') { e.preventDefault(); sel = Math.max(sel - 1, 0); render(); }
        else if (e.key === 'Enter') { e.preventDefault(); if (shown[sel]) done(shown[sel].value); }
        else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); done(null); }
      });
      wrap.addEventListener('click', e => { if (e.target === wrap) done(null); });
      render();
      setTimeout(() => input.focus(), 0);
    });
  }

  // Subsequence fuzzy match; higher is better, null = no match.
  function fuzzyScore(q, text) {
    if (!q) return 0;
    q = q.toLowerCase(); const t = text.toLowerCase();
    if (t.includes(q)) return 1000 - t.indexOf(q);
    let ti = 0, score = 0, run = 0;
    for (const ch of q) {
      const idx = t.indexOf(ch, ti);
      if (idx < 0) return null;
      run = idx === ti ? run + 1 : 0;
      score += 10 + run * 5 - (idx - ti);
      ti = idx + 1;
    }
    return score;
  }

  async function rvJson(url, opts) {
    const r = await fetch(url, opts);
    let data = null;
    try { data = await r.json(); } catch (_) {}
    if (!r.ok) throw new Error((data && data.error) || ('HTTP ' + r.status));
    return data;
  }

  var baseName = p => (p || '').split('/').pop().replace(/\.md$/, '');
  var dirName = p => { const i = (p || '').lastIndexOf('/'); return i < 0 ? '' : p.slice(0, i); };
  var ed = () => $('editor-textarea');
  var editorFocused = () => document.activeElement === ed() || rvLiveFocused();
  function requireFile() { if (!currentFile) { rvToast('Open a note first', true); return false; } return true; }

  // ---------- Editor text operations (undo-friendly via execCommand) ----------
  function edReplace(start, end, text, selStart, selEnd) {
    const ta = ed();
    ta.focus();
    ta.setSelectionRange(start, end);
    if (!document.execCommand('insertText', false, text)) {
      ta.setRangeText(text, start, end, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    }
    if (selStart !== undefined) ta.setSelectionRange(selStart, selEnd === undefined ? selStart : selEnd);
  }

  function lineRange(ta) {
    const v = ta.value;
    const start = v.lastIndexOf('\n', ta.selectionStart - 1) + 1;
    let end = v.indexOf('\n', ta.selectionEnd - (ta.selectionEnd > ta.selectionStart && v[ta.selectionEnd - 1] === '\n' ? 1 : 0));
    if (end < 0) end = v.length;
    return [start, end];
  }

  function toggleWrap(before, after) {
    after = after === undefined ? before : after;
    const ta = ed(); if (!ta || !currentFile) return;
    const v = ta.value, s = ta.selectionStart, e = ta.selectionEnd;
    const sel = v.slice(s, e);
    if (v.slice(s - before.length, s) === before && v.slice(e, e + after.length) === after) {
      edReplace(s - before.length, e + after.length, sel, s - before.length, e - before.length);
    } else if (sel.startsWith(before) && sel.endsWith(after) && sel.length >= before.length + after.length) {
      const inner = sel.slice(before.length, sel.length - after.length);
      edReplace(s, e, inner, s, s + inner.length);
    } else {
      edReplace(s, e, before + sel + after, s + before.length, e + before.length);
    }
  }

  function mapLines(fn) {
    const ta = ed(); if (!ta || !currentFile) return;
    const [ls, le] = lineRange(ta);
    const lines = ta.value.slice(ls, le).split('\n');
    const out = lines.map(fn).join('\n');
    edReplace(ls, le, out, ls, ls + out.length);
  }

  var LIST_RE = /^(\s*)(?:[-*+] \[.\] |[-*+] |\d+[.)] |> )?/;
  function toggleLinePrefix(kind) {
    const ta = ed(); if (!ta) return;
    const [ls, le] = lineRange(ta);
    const lines = ta.value.slice(ls, le).split('\n');
    const has = l => kind === 'bullet' ? /^\s*[-*+] (?!\[.\] )/.test(l)
      : kind === 'check' ? /^\s*[-*+] \[.\] /.test(l)
      : kind === 'number' ? /^\s*\d+[.)] /.test(l)
      : /^\s*> /.test(l);
    const allHave = lines.filter(l => l.trim()).every(has);
    let n = 0;
    mapLines(l => {
      if (!l.trim()) return l;
      const m = l.match(LIST_RE); const indent = m[1]; const rest = l.slice(m[0].length);
      if (allHave) return indent + rest;
      n++;
      const prefix = kind === 'bullet' ? '- ' : kind === 'check' ? '- [ ] ' : kind === 'number' ? n + '. ' : '> ';
      return indent + prefix + rest;
    });
  }

  function toggleCheckbox() {
    mapLines(l => {
      if (/^\s*[-*+] \[ \] /.test(l)) return l.replace('[ ]', '[x]');
      if (/^\s*[-*+] \[.\] /.test(l)) return l.replace(/\[.\]/, '[ ]');
      const m = l.match(LIST_RE);
      return m[1] + '- [ ] ' + l.slice(m[0].length);
    });
  }

  function setHeading(level) {
    mapLines(l => {
      const body = l.replace(/^#{1,6}\s+/, '');
      return level === 0 ? body : '#'.repeat(level) + ' ' + body;
    });
  }

  function cycleHeading() {
    const ta = ed(); if (!ta) return;
    const [ls] = lineRange(ta);
    const m = ta.value.slice(ls).match(/^(#{1,6})\s/);
    setHeading(m ? (m[1].length % 6) + 1 : 1);
  }

  function indentLines(dir) {
    mapLines(l => dir > 0 ? rvIndentUnit() + l : l.replace(/^(\t| {1,8})/, ''));
  }

  function swapLine(dir) {
    const ta = ed(); if (!ta) return;
    const v = ta.value;
    const [ls, le] = lineRange(ta);
    const caret = ta.selectionStart - ls;
    if (dir < 0) {
      if (ls === 0) return;
      const ps = v.lastIndexOf('\n', ls - 2) + 1;
      const prev = v.slice(ps, ls - 1), cur = v.slice(ls, le);
      edReplace(ps, le, cur + '\n' + prev, ps + caret);
    } else {
      if (le >= v.length) return;
      let ne = v.indexOf('\n', le + 1); if (ne < 0) ne = v.length;
      const next = v.slice(le + 1, ne), cur = v.slice(ls, le);
      edReplace(ls, ne, next + '\n' + cur, ls + next.length + 1 + caret);
    }
  }

  function deleteLine() {
    const ta = ed(); if (!ta) return;
    const v = ta.value;
    let [ls, le] = lineRange(ta);
    if (le < v.length) le += 1; else if (ls > 0) ls -= 1;
    edReplace(ls, le, '', ls);
  }

  function duplicateLine() {
    const ta = ed(); if (!ta) return;
    const [ls, le] = lineRange(ta);
    const text = ta.value.slice(ls, le);
    edReplace(le, le, '\n' + text, le + 1 + (ta.selectionStart - ls));
  }

  function insertAtCursor(text, caretOffset) {
    const ta = ed(); if (!ta || !currentFile) return;
    const s = ta.selectionStart, e = ta.selectionEnd;
    const pos = caretOffset === undefined ? s + text.length : s + caretOffset;
    edReplace(s, e, text, pos);
  }

  function insertBlock(text, caretOffset) {
    const ta = ed(); if (!ta || !currentFile) return;
    const s = ta.selectionStart;
    const needNl = s > 0 && ta.value[s - 1] !== '\n' ? '\n' : '';
    insertAtCursor(needNl + text, caretOffset === undefined ? undefined : needNl.length + caretOffset);
  }

  function insertFootnote() {
    const ta = ed(); if (!ta || !currentFile) return;
    const used = [...ta.value.matchAll(/\[\^(\d+)\]/g)].map(m => +m[1]);
    const n = (used.length ? Math.max(...used) : 0) + 1;
    const s = ta.selectionStart;
    edReplace(s, s, '[^' + n + ']', s + String(n).length + 3);
    const v = ta.value;
    const tail = (v.endsWith('\n') ? '' : '\n') + '\n[^' + n + ']: ';
    edReplace(v.length, v.length, tail, v.length + tail.length);
  }

  async function insertLinkToNote() {
    if (!requireFile()) return;
    const target = await rvPick('Insert link', allFiles.map(f => ({ label: baseName(f), sub: dirName(f), value: f })));
    if (target) insertAtCursor(rvLinkTo(target));
  }

  async function insertTemplate() {
    if (!requireFile()) return;
    let data;
    try { data = await rvJson('/api/templates' + rvTplFolderQ('?')); } catch (e) { rvToast(e.message, true); return; }
    if (!data.templates.length) { rvToast('No templates in "' + data.folder + '/" folder', true); return; }
    const name = await rvPick('Insert template', data.templates.map(t => ({ label: t.replace(/\.md$/, ''), value: t })));
    if (!name) return;
    try {
      const t = await rvJson('/api/template?name=' + encodeURIComponent(name) + '&title=' + encodeURIComponent(baseName(currentFile)) + rvTplFolderQ('&'));
      insertAtCursor(t.content);
    } catch (e) { rvToast(e.message, true); }
  }

  function insertDateTime(kind) {
    const d = new Date(), p = n => String(n).padStart(2, '0');
    insertAtCursor(kind === 'date' ? rvFormatDate(d, rvSettings.tplDateFormat || 'YYYY-MM-DD') : rvFormatDate(d, rvSettings.tplTimeFormat || 'HH:mm'));
  }

  // ---------- Navigation history (go back / go forward) ----------
  var navBack = [], navFwd = [];
  var navSuppress = false;
  var _rvPrevOpen = openFile;
  openFile = async function (path) {
    if (!navSuppress && currentFile && currentFile !== path) { navBack.push(currentFile); navFwd.length = 0; }
    navSuppress = false;
    return _rvPrevOpen(path);
  };
  window._openFile = openFile;
  window.openFile = openFile;
  function goBack() { const p = navBack.pop(); if (!p) return; if (currentFile) navFwd.push(currentFile); navSuppress = true; openFile(p); }
  // The Android app's Back button asks here first: true means a previous note was opened.
  window.rvAndroidBack = function () { if (!navBack.length) return false; goBack(); return true; };
  function goForward() { const p = navFwd.pop(); if (!p) return; if (currentFile) navBack.push(currentFile); navSuppress = true; openFile(p); }

  // ---------- File operations ----------
  async function refreshAfterChange(openPath) {
    await loadFiles();
    if (openPath) { navSuppress = true; dirty = false; await _rvPrevOpen(openPath); }
  }

  async function renameCurrent() {
    if (!requireFile()) return;
    if (dirty) await saveFile();
    const from = currentFile;
    const input = await rvPrompt('Rename note', from.replace(/\.md$/, ''), 'folder/new name');
    if (!input) return;
    const to = input.endsWith('.md') ? input : input + '.md';
    if (to === from) return;
    try {
      const r = await rvJson('/api/rename?from=' + encodeURIComponent(from) + '&to=' + encodeURIComponent(to), { method: 'POST' });
      tabs.forEach(t => { if (t.file === from) { t.file = r.path; t.title = baseName(r.path); } });
      navBack.forEach((p, i) => { if (p === from) navBack[i] = r.path; });
      currentFile = null;
      await refreshAfterChange(r.path);
      rvToast('Renamed to ' + r.path + ' (links updated)');
    } catch (e) { rvToast(e.message, true); }
  }

  async function moveCurrent() {
    if (!requireFile()) return;
    const folders = [...new Set(allFiles.map(dirName))].sort();
    const choice = await rvPick('Move file to...', [{ label: '/ (vault root)', value: '\u0000root' }]
      .concat(folders.filter(Boolean).map(f => ({ label: f, value: f }))), 'Folder');
    if (choice === null) return;
    const folder = choice === '\u0000root' ? '' : choice;
    const to = (folder ? folder + '/' : '') + currentFile.split('/').pop();
    if (to === currentFile) return;
    try {
      if (dirty) await saveFile();
      const from = currentFile;
      const r = await rvJson('/api/rename?from=' + encodeURIComponent(from) + '&to=' + encodeURIComponent(to), { method: 'POST' });
      tabs.forEach(t => { if (t.file === from) t.file = r.path; });
      currentFile = null;
      await refreshAfterChange(r.path);
      rvToast('Moved to ' + r.path);
    } catch (e) { rvToast(e.message, true); }
  }

  async function deleteCurrent() {
    if (!requireFile()) return;
    const path = currentFile;
    if (rvSettings.confirmDelete && !await rvConfirm('Delete file', 'Move "' + baseName(path) + '" to the vault .trash folder?', 'Delete')) return;
    try {
      await rvJson('/api/file?path=' + encodeURIComponent(path), { method: 'DELETE' });
      currentFile = null; dirty = false;
      $('editor-textarea').value = '';
      tabs.forEach(t => { if (t.file === path) { t.file = null; t.title = 'New tab'; } });
      if (typeof renderTabs === 'function') renderTabs();
      await loadFiles();
      const back = navBack.filter(p => p !== path).pop();
      if (back) { navSuppress = true; await _rvPrevOpen(back); }
      rvToast('Moved to .trash');
    } catch (e) { rvToast(e.message, true); }
  }

  async function duplicateCurrent() {
    if (!requireFile()) return;
    if (dirty) await saveFile();
    try {
      const r = await rvJson('/api/file?path=' + encodeURIComponent(currentFile.replace(/\.md$/, '') + ' 1.md'),
        { method: 'POST', body: ed().value, headers: { 'Content-Type': 'text/plain' } });
      await refreshAfterChange(r.path);
      rvToast('Created ' + r.path);
    } catch (e) { rvToast(e.message, true); }
  }

  async function newFolderNote() {
    const folder = await rvPrompt('New folder', '', 'folder/subfolder');
    if (!folder) return;
    const path = folder.replace(/\/+$/, '') + '/Untitled.md';
    try {
      const r = await rvJson('/api/file?path=' + encodeURIComponent(path), { method: 'POST', body: '' });
      await refreshAfterChange(r.path);
      renameCurrent();
    } catch (e) { rvToast(e.message, true); }
  }

  async function copyText(text, label) {
    try { await navigator.clipboard.writeText(text); rvToast('Copied ' + label); }
    catch (_) { rvToast('Clipboard not available', true); }
  }

  async function openRandomNote() {
    try { const r = await rvJson('/api/random'); openFile(r.path); } catch (e) { rvToast(e.message, true); }
  }

  // ---------- Daily notes (config folder + template, prev/next) ----------
  var dailyCfg = null;
  async function getDailyCfg() {
    if (!dailyCfg) { try { dailyCfg = await rvJson('/api/daily-config'); } catch (_) { dailyCfg = { folder: 'daily', template: null }; } }
    return dailyCfg;
  }
  var DAILY_RE = /(^|\/)(\d{4}-\d{2}-\d{2})\.md$/;
  openDailyNote = async function (dateOverride) {
    const d = dateOverride || new Date(), p = n => String(n).padStart(2, '0');
    const stamp = d.getFullYear() + '-' + p(d.getMonth() + 1) + '-' + p(d.getDate());
    const existing = allFiles.find(f => f.endsWith(stamp + '.md') && DAILY_RE.test(f));
    if (existing) { openFile(existing); return; }
    const cfg = await getDailyCfg();
    const path = (cfg.folder ? cfg.folder.replace(/\/+$/, '') + '/' : '') + stamp + '.md';
    let content = '# ' + stamp + '\n\n';
    if (cfg.template) {
      try { content = (await rvJson('/api/template?name=' + encodeURIComponent(cfg.template.split('/').pop()) + '&title=' + stamp)).content; } catch (_) {}
    }
    try {
      const r = await rvJson('/api/file?path=' + encodeURIComponent(path), { method: 'POST', body: content, headers: { 'Content-Type': 'text/plain' } });
      await loadFiles();
      openFile(r.path);
    } catch (e) { rvToast(e.message, true); }
  };
  function dailyStep(dir) {
    const dailies = allFiles.filter(f => DAILY_RE.test(f)).sort((a, b) => a.match(DAILY_RE)[2].localeCompare(b.match(DAILY_RE)[2]));
    if (!dailies.length) { rvToast('No daily notes yet', true); return; }
    const cur = currentFile && DAILY_RE.test(currentFile) ? currentFile.match(DAILY_RE)[2] : null;
    if (!cur) { openFile(dailies[dailies.length - 1]); return; }
    const idx = dailies.findIndex(f => f.match(DAILY_RE)[2] === cur);
    const next = dailies[idx + dir];
    if (next) openFile(next); else rvToast(dir < 0 ? 'No earlier daily note' : 'No later daily note');
  }

  // ---------- Note composer ----------
  async function mergeCurrentInto() {
    if (!requireFile()) return;
    if (dirty) await saveFile();
    const source = currentFile;
    const target = await rvPick('Merge "' + baseName(source) + '" into...', allFiles.filter(f => f !== source).map(f => ({ label: baseName(f), sub: dirName(f), value: f })));
    if (!target) return;
    if (rvSettings.confirmMerge && !await rvConfirm('Merge notes', 'Append "' + baseName(source) + '" to "' + baseName(target) + '" and move the source to .trash?', 'Merge')) return;
    try {
      await rvJson('/api/merge?source=' + encodeURIComponent(source) + '&target=' + encodeURIComponent(target), { method: 'POST' });
      currentFile = null;
      await refreshAfterChange(target);
      rvToast('Merged into ' + baseName(target));
    } catch (e) { rvToast(e.message, true); }
  }

  async function extractHeading() {
    if (!requireFile()) return;
    if (dirty) await saveFile();
    const headings = ed().value.split('\n').map(l => l.match(/^(#{1,6})\s+(.+)/)).filter(Boolean)
      .map(m => ({ label: m[2].trim(), sub: 'H' + m[1].length, value: m[2].trim() }));
    if (!headings.length) { rvToast('This note has no headings', true); return; }
    const heading = await rvPick('Extract from heading to end of note into a new note', headings);
    if (!heading) return;
    try {
      const r = await rvJson('/api/split?source=' + encodeURIComponent(currentFile) + '&heading=' + encodeURIComponent(heading), { method: 'POST' });
      await refreshAfterChange(r.path);
      rvToast('Extracted to ' + r.path);
    } catch (e) { rvToast(e.message, true); }
  }

  // ---------- Bookmarks ----------
  var bookmarkItems = [];
  async function loadBookmarks() {
    try { bookmarkItems = await rvJson('/api/bookmarks'); } catch (_) { bookmarkItems = []; }
    return bookmarkItems;
  }
  function flatBookmarks(items, out) {
    (items || []).forEach(b => { if (b.type === 'group') flatBookmarks(b.items, out); else out.push(b); });
    return out;
  }
  async function toggleBookmarkCurrent() {
    if (!requireFile()) return;
    await loadBookmarks();
    const on = flatBookmarks(bookmarkItems, []).some(b => b.type === 'file' && b.path === currentFile);
    try {
      bookmarkItems = await rvJson('/api/bookmarks?path=' + encodeURIComponent(currentFile), { method: on ? 'DELETE' : 'POST' });
      rvToast(on ? 'Bookmark removed' : 'Bookmarked');
      if (activeRightPanel === 'bookmarks') updateRightPanel('bookmarks');
    } catch (e) { rvToast(e.message, true); }
  }

  // ---------- View settings ----------
  var viewPrefs = Object.assign({ fontSize: 16, readable: true, spellcheck: false }, JSON.parse(localStorage.getItem('rv-view') || '{}'));
  function applyViewPrefs() {
    const ta = ed(), pv = $('preview-content');
    if (ta) { ta.style.fontSize = viewPrefs.fontSize + 'px'; ta.spellcheck = viewPrefs.spellcheck; }
    if (pv) pv.style.fontSize = viewPrefs.fontSize + 'px';
    [ta, pv].forEach(el => { if (!el) return; el.style.maxWidth = viewPrefs.readable ? '760px' : ''; el.style.marginInline = viewPrefs.readable ? 'auto' : ''; el.style.width = viewPrefs.readable ? '100%' : ''; });
    localStorage.setItem('rv-view', JSON.stringify(viewPrefs));
  }
  function fontStep(d) { viewPrefs.fontSize = d === 0 ? 15 : Math.min(28, Math.max(10, viewPrefs.fontSize + d)); applyViewPrefs(); rvToast('Font size ' + viewPrefs.fontSize + 'px'); }
  applyViewPrefs();

  function toggleEditPreview() {
    const cur = document.querySelector('.view-mode-btn[aria-pressed="true"]');
    const mode = cur && cur.dataset.viewMode === 'preview' ? 'editor' : 'preview';
    const btn = document.querySelector('[data-view-mode="' + mode + '"]');
    if (btn) btn.click();
  }

  function exportPdf() {
    if (!requireFile()) return;
    const html = $('preview-content') ? $('preview-content').innerHTML : '';
    const w = window.open('', '_blank');
    if (!w) { rvToast('Allow pop-ups to export PDF', true); return; }
    w.document.write('<!DOCTYPE html><html><head><title>' + esc(baseName(currentFile)) + '</title><style>body{font:15px/1.6 -apple-system,system-ui,sans-serif;max-width:760px;margin:40px auto;padding:0 24px;color:#1b1b1b}pre,code{background:#f4f0ef;border-radius:4px}pre{padding:12px;overflow:auto}img{max-width:100%}blockquote{border-left:3px solid #7B0015;margin:0;padding-left:12px;color:#555}table{border-collapse:collapse}td,th{border:1px solid #ccc;padding:4px 8px}</style></head><body>' + html + '</body></html>');
    w.document.close();
    w.focus();
    setTimeout(() => w.print(), 300);
  }

  function nextTab(dir) {
    if (!tabs || tabs.length < 2) return;
    const i = tabs.findIndex(t => t.id === activeTabId);
    activateTab(tabs[(i + dir + tabs.length) % tabs.length].id);
  }

  // ---------- Right sidebar: vault-wide tags, outgoing links, real bookmarks ----------
  (function addOutgoingButton() {
    const bl = document.querySelector('.right-panel-btn[data-right-panel="backlinks"]');
    if (!bl || document.querySelector('[data-right-panel="outgoing"]')) return;
    const b = bl.cloneNode(true);
    b.dataset.rightPanel = 'outgoing';
    b.title = 'Outgoing links';
    b.querySelector('.material-symbols-outlined').textContent = 'call_made';
    bl.after(b);
    b.addEventListener('click', () => {
      if (activeRightPanel === 'outgoing') { $('right-panel-content').hidden = true; activeRightPanel = null; b.classList.remove('bg-light-surface-variant', 'dark:bg-dark-surface-variant', 'text-light-primary'); return; }
      activeRightPanel = 'outgoing';
      document.querySelectorAll('.right-panel-btn').forEach(x => x.classList.remove('bg-light-surface-variant', 'dark:bg-dark-surface-variant', 'text-light-primary'));
      b.classList.add('bg-light-surface-variant', 'dark:bg-dark-surface-variant', 'text-light-primary');
      $('right-panel-content').hidden = false;
      updateRightPanel('outgoing');
    });
  })();

  var rowBtn = (attr, val, icon, label, extra) =>
    '<button type="button" ' + attr + '="' + esc(val) + '" class="w-full flex items-center gap-gutter-xs px-gutter-xs py-gutter-2xs rounded hover:bg-light-surface-container dark:hover:bg-dark-surface-container text-left">' +
    '<span class="material-symbols-outlined text-[14px] text-light-primary dark:text-dark-primary">' + icon + '</span><span class="text-body-sm truncate flex-1">' + esc(label) + '</span>' + (extra || '') + '</button>';
  var countPill = n => '<span class="text-label-sm text-light-on-surface-variant">' + n + '</span>';
  var emptyMsg = m => '<p class="text-body-sm text-light-on-surface-variant">' + esc(m) + '</p>';

  var _rvPrevPanel = updateRightPanel;
  updateRightPanel = async function (panel) {
    const body = $('right-panel-body');
    if (!body) return;
    const titles = { outgoing: 'Outgoing links', tags: 'Tags', bookmarks: 'Bookmarks' };
    if (titles[panel]) $('right-panel-title').textContent = titles[panel];
    if (panel === 'tags') {
      body.innerHTML = emptyMsg('Loading...');
      let tags = [];
      try { tags = await rvJson('/api/tags'); } catch (_) {}
      if (!tags.length) { body.innerHTML = emptyMsg('No tags in this vault.'); return; }
      body.innerHTML = '<div class="flex flex-col">' + tags.map(t => rowBtn('data-tag', t.tag, 'sell', t.tag.startsWith('#') ? t.tag : '#' + t.tag, countPill(t.count))).join('') + '</div>';
      body.querySelectorAll('[data-tag]').forEach(el => el.addEventListener('click', async () => {
        const list = await rvJson('/api/tag-files?tag=' + encodeURIComponent(el.dataset.tag));
        const f = await rvPick('Notes tagged ' + el.dataset.tag, list.map(p => ({ label: baseName(p), sub: dirName(p), value: p })));
        if (f) openFile(f);
      }));
    } else if (panel === 'outgoing') {
      if (!currentFile) { body.innerHTML = emptyMsg('No file open.'); return; }
      body.innerHTML = emptyMsg('Loading...');
      let data;
      try { data = await rvJson('/api/outgoing?path=' + encodeURIComponent(currentFile)); } catch (e) { body.innerHTML = emptyMsg(e.message); return; }
      let html = '<div class="text-label-sm uppercase tracking-wider text-light-on-surface-variant mb-gutter-2xs">Links ' + data.resolved.length + '</div>';
      html += data.resolved.length ? data.resolved.map(r => rowBtn('data-out', r.path, 'description', r.display, r.count > 1 ? countPill(r.count) : '')).join('') : emptyMsg('None');
      html += '<div class="text-label-sm uppercase tracking-wider text-light-on-surface-variant mt-gutter-md mb-gutter-2xs">Unresolved ' + data.unresolved.length + '</div>';
      html += data.unresolved.length ? data.unresolved.map(u => rowBtn('data-unres', u.link, 'add_link', u.link, '<span class="text-label-sm text-light-on-surface-variant">create</span>')).join('') : emptyMsg('None');
      body.innerHTML = html;
      body.querySelectorAll('[data-out]').forEach(el => el.addEventListener('click', () => openFile(el.dataset.out)));
      body.querySelectorAll('[data-unres]').forEach(el => el.addEventListener('click', async () => {
        const name = el.dataset.unres.split('#')[0].split('|')[0];
        try {
          const r = await rvJson('/api/file?path=' + encodeURIComponent(name.endsWith('.md') ? name : name + '.md'), { method: 'POST', body: '# ' + baseName(name) + '\n\n', headers: { 'Content-Type': 'text/plain' } });
          await loadFiles(); openFile(r.path);
        } catch (e) { rvToast(e.message, true); }
      }));
    } else if (panel === 'bookmarks') {
      await loadBookmarks();
      const flat = flatBookmarks(bookmarkItems, []);
      const isOn = currentFile && flat.some(b => b.type === 'file' && b.path === currentFile);
      let html = currentFile ? '<button type="button" id="rv-bm-toggle" class="w-full mb-gutter-sm px-gutter-xs py-gutter-2xs rounded border border-light-outline-variant text-label-md">' + (isOn ? 'Remove current note' : 'Bookmark current note') + '</button>' : '';
      html += flat.length ? flat.map(b => b.type === 'file' ? rowBtn('data-bm', b.path, 'bookmark', b.title || baseName(b.path))
        : b.type === 'search' ? rowBtn('data-bm-search', b.query, 'search', b.title || b.query) : '').join('') : emptyMsg('No bookmarks yet.');
      body.innerHTML = html;
      if ($('rv-bm-toggle')) $('rv-bm-toggle').onclick = toggleBookmarkCurrent;
      body.querySelectorAll('[data-bm]').forEach(el => el.addEventListener('click', () => openFile(el.dataset.bm)));
      body.querySelectorAll('[data-bm-search]').forEach(el => el.addEventListener('click', () => { updateRightPanel('search'); setTimeout(() => { const i = body.querySelector('input[type=search]'); if (i) { i.value = el.dataset.bmSearch; i.dispatchEvent(new Event('input')); } }, 0); }));
    } else {
      return _rvPrevPanel(panel);
    }
  };

  // ---------- Command palette: full command set + fuzzy + keyboard nav ----------
  var pdf = cmdCommands.find(c => c.id === 'export-pdf');
  if (pdf) pdf.action = exportPdf;
  var daily = cmdCommands.find(c => c.id === 'daily-note');
  if (daily) daily.action = () => openDailyNote();
  var openPanel = p => () => { const b = document.querySelector('.right-panel-btn[data-right-panel="' + p + '"]'); if (b && activeRightPanel !== p) b.click(); };
  cmdCommands.push(
    // editor
    { id: 'toggle-bold', label: 'Toggle bold', icon: 'format_bold', hotkey: '\u2318B', action: () => toggleWrap('**') },
    { id: 'toggle-italics', label: 'Toggle italics', icon: 'format_italic', hotkey: '\u2318I', action: () => toggleWrap('*') },
    { id: 'toggle-strikethrough', label: 'Toggle strikethrough', icon: 'strikethrough_s', hotkey: '\u21e7\u2318X', action: () => toggleWrap('~~') },
    { id: 'toggle-highlight', label: 'Toggle highlight', icon: 'ink_highlighter', hotkey: '\u21e7\u2318H', action: () => toggleWrap('==') },
    { id: 'toggle-code', label: 'Toggle inline code', icon: 'code', hotkey: '\u2318`', action: () => toggleWrap('`') },
    { id: 'toggle-inline-math', label: 'Toggle inline math', icon: 'function', hotkey: '', action: () => toggleWrap('$') },
    { id: 'toggle-comments', label: 'Toggle comment', icon: 'comment', hotkey: '\u2318/', action: () => toggleWrap('%%') },
    { id: 'toggle-bullet-list', label: 'Toggle bullet list', icon: 'format_list_bulleted', hotkey: '', action: () => toggleLinePrefix('bullet') },
    { id: 'toggle-numbered-list', label: 'Toggle numbered list', icon: 'format_list_numbered', hotkey: '', action: () => toggleLinePrefix('number') },
    { id: 'toggle-checklist', label: 'Toggle checklist', icon: 'checklist', hotkey: '\u2318L', action: () => toggleLinePrefix('check') },
    { id: 'toggle-checklist-status', label: 'Toggle checkbox status', icon: 'check_box', hotkey: '\u2318\u21b5', action: toggleCheckbox },
    { id: 'toggle-blockquote', label: 'Toggle blockquote', icon: 'format_quote', hotkey: '', action: () => toggleLinePrefix('quote') },
    { id: 'cycle-heading', label: 'Cycle heading level', icon: 'title', hotkey: '', action: cycleHeading },
    { id: 'set-heading-0', label: 'Remove heading', icon: 'format_clear', hotkey: '', action: () => setHeading(0) },
    ...[1, 2, 3, 4, 5, 6].map(n => ({ id: 'set-heading-' + n, label: 'Set heading ' + n, icon: 'title', hotkey: '\u2303' + n, action: () => setHeading(n) })),
    { id: 'indent-list', label: 'Indent', icon: 'format_indent_increase', hotkey: '\u2318]', action: () => indentLines(1) },
    { id: 'unindent-list', label: 'Unindent', icon: 'format_indent_decrease', hotkey: '\u2318[', action: () => indentLines(-1) },
    { id: 'swap-line-up', label: 'Move line up', icon: 'arrow_upward', hotkey: '\u2325\u2191', action: () => swapLine(-1) },
    { id: 'swap-line-down', label: 'Move line down', icon: 'arrow_downward', hotkey: '\u2325\u2193', action: () => swapLine(1) },
    { id: 'delete-paragraph', label: 'Delete line', icon: 'backspace', hotkey: '\u2318D', action: deleteLine },
    { id: 'duplicate-line', label: 'Duplicate line', icon: 'content_copy', hotkey: '\u21e7\u2325\u2193', action: duplicateLine },
    { id: 'insert-wikilink', label: 'Insert internal link', icon: 'link', hotkey: '', action: insertLinkToNote },
    { id: 'insert-link', label: 'Insert Markdown link', icon: 'add_link', hotkey: '', action: () => toggleWrap('[', '](url)') },
    { id: 'insert-embed', label: 'Insert embed', icon: 'picture_in_picture', hotkey: '', action: () => insertAtCursor('![[]]', 3) },
    { id: 'insert-tag', label: 'Insert tag', icon: 'sell', hotkey: '', action: () => insertAtCursor('#') },
    { id: 'insert-callout', label: 'Insert callout', icon: 'info', hotkey: '', action: () => insertBlock('> [!note] Title\n> ', 16) },
    { id: 'insert-codeblock', label: 'Insert code block', icon: 'data_object', hotkey: '', action: () => insertBlock('```\n\n```\n', 4) },
    { id: 'insert-mathblock', label: 'Insert math block', icon: 'functions', hotkey: '', action: () => insertBlock('$$\n\n$$\n', 3) },
    { id: 'insert-table', label: 'Insert table', icon: 'table', hotkey: '', action: () => insertBlock('| Column 1 | Column 2 |\n| -------- | -------- |\n|          |          |\n', 2) },
    { id: 'insert-horizontal-rule', label: 'Insert horizontal rule', icon: 'horizontal_rule', hotkey: '', action: () => insertBlock('\n---\n') },
    { id: 'insert-footnote', label: 'Insert footnote', icon: 'notes', hotkey: '', action: insertFootnote },
    { id: 'insert-template', label: 'Templates: Insert template', icon: 'description', hotkey: '', action: insertTemplate },
    { id: 'insert-current-date', label: 'Templates: Insert current date', icon: 'event', hotkey: '', action: () => insertDateTime('date') },
    { id: 'insert-current-time', label: 'Templates: Insert current time', icon: 'schedule', hotkey: '', action: () => insertDateTime('time') },
    // file
    { id: 'rename-file', label: 'Rename file', icon: 'edit', hotkey: 'F2', action: renameCurrent },
    { id: 'move-file', label: 'Move file to another folder', icon: 'drive_file_move', hotkey: '', action: moveCurrent },
    { id: 'delete-file', label: 'Delete current file', icon: 'delete', hotkey: '', action: deleteCurrent },
    { id: 'duplicate-file', label: 'Make a copy of this file', icon: 'file_copy', hotkey: '', action: duplicateCurrent },
    { id: 'new-folder', label: 'Create new folder', icon: 'create_new_folder', hotkey: '', action: newFolderNote },
    { id: 'copy-path', label: 'Copy file path', icon: 'content_paste', hotkey: '', action: () => requireFile() && copyText(currentFile, 'path') },
    { id: 'copy-wikilink', label: 'Copy internal link', icon: 'link', hotkey: '', action: () => requireFile() && copyText('[[' + baseName(currentFile) + ']]', 'link') },
    { id: 'random-note', label: 'Open random note', icon: 'casino', hotkey: '', action: openRandomNote },
    { id: 'daily-prev', label: 'Daily notes: Open previous daily note', icon: 'arrow_back', hotkey: '', action: () => dailyStep(-1) },
    { id: 'daily-next', label: 'Daily notes: Open next daily note', icon: 'arrow_forward', hotkey: '', action: () => dailyStep(1) },
    { id: 'merge-file', label: 'Note composer: Merge current file with another file', icon: 'call_merge', hotkey: '', action: mergeCurrentInto },
    { id: 'extract-heading', label: 'Note composer: Extract this heading', icon: 'call_split', hotkey: '', action: extractHeading },
    { id: 'bookmark-current', label: 'Bookmarks: Bookmark / unbookmark current file', icon: 'bookmark_add', hotkey: '', action: toggleBookmarkCurrent },
    // navigation + view
    { id: 'go-back', label: 'Navigate back', icon: 'arrow_back', hotkey: '\u2325\u2318\u2190', action: goBack },
    { id: 'go-forward', label: 'Navigate forward', icon: 'arrow_forward', hotkey: '\u2325\u2318\u2192', action: goForward },
    { id: 'next-tab', label: 'Go to next tab', icon: 'tab', hotkey: '\u2303\u21e5', action: () => nextTab(1) },
    { id: 'previous-tab', label: 'Go to previous tab', icon: 'tab', hotkey: '\u21e7\u2303\u21e5', action: () => nextTab(-1) },
    { id: 'toggle-source', label: 'Toggle editing / reading view', icon: 'chrome_reader_mode', hotkey: '\u2318E', action: toggleEditPreview },
    { id: 'open-outline', label: 'Outline: Show outline', icon: 'format_list_bulleted', hotkey: '', action: openPanel('outline') },
    { id: 'open-backlinks', label: 'Backlinks: Show backlinks', icon: 'link', hotkey: '', action: openPanel('backlinks') },
    { id: 'open-outgoing', label: 'Outgoing links: Show outgoing links', icon: 'call_made', hotkey: '', action: openPanel('outgoing') },
    { id: 'open-tags', label: 'Tags: Show tags', icon: 'sell', hotkey: '', action: openPanel('tags') },
    { id: 'open-bookmarks', label: 'Bookmarks: Show bookmarks', icon: 'bookmarks', hotkey: '', action: openPanel('bookmarks') },
    { id: 'open-search', label: 'Search: Search in all files', icon: 'manage_search', hotkey: '\u21e7\u2318F', action: openPanel('search') },
    { id: 'increase-font-size', label: 'Zoom in (font size)', icon: 'text_increase', hotkey: '\u2318=', action: () => fontStep(1) },
    { id: 'decrease-font-size', label: 'Zoom out (font size)', icon: 'text_decrease', hotkey: '\u2318-', action: () => fontStep(-1) },
    { id: 'reset-font-size', label: 'Reset font size', icon: 'format_size', hotkey: '\u23180', action: () => fontStep(0) },
    { id: 'toggle-readable-line-length', label: 'Toggle readable line length', icon: 'width_normal', hotkey: '', action: () => { viewPrefs.readable = !viewPrefs.readable; applyViewPrefs(); } },
    { id: 'toggle-spellcheck', label: 'Toggle spellcheck', icon: 'spellcheck', hotkey: '', action: () => { viewPrefs.spellcheck = !viewPrefs.spellcheck; applyViewPrefs(); rvToast('Spellcheck ' + (viewPrefs.spellcheck ? 'on' : 'off')); } },
    { id: 'reload', label: 'Reload app without saving', icon: 'refresh', hotkey: '', action: () => location.reload() },
  );

  // Recently used first, then fuzzy-ranked; arrow keys + Enter to run.
  var cmdRecent = JSON.parse(localStorage.getItem('rv-cmd-recent') || '[]');
  var cmdSel = 0, cmdShown = [];
  function runCmd(cmd) {
    $('cmd-palette').hidden = true;
    const i = cmdRecent.indexOf(cmd.id); if (i >= 0) cmdRecent.splice(i, 1);
    cmdRecent.unshift(cmd.id); cmdRecent.length = Math.min(cmdRecent.length, 8);
    localStorage.setItem('rv-cmd-recent', JSON.stringify(cmdRecent));
    if (rvLastEditorSel && ['toggle-', 'set-heading', 'cycle-', 'insert-', 'indent', 'unindent', 'swap-', 'delete-paragraph', 'duplicate-line'].some(p => cmd.id.startsWith(p))) {
      ed().focus(); ed().setSelectionRange(rvLastEditorSel[0], rvLastEditorSel[1]);
    }
    cmd.action();
  }
  renderCmdList = function (q) {
    const list = $('cmd-list');
    cmdShown = q
      ? cmdCommands.map(c => ({ c, s: fuzzyScore(q, c.label) })).filter(x => x.s !== null).sort((a, b) => b.s - a.s).map(x => x.c)
      : cmdRecent.map(id => cmdCommands.find(c => c.id === id)).filter(Boolean).concat(cmdCommands.filter(c => !cmdRecent.includes(c.id)));
    cmdSel = Math.min(cmdSel, Math.max(0, cmdShown.length - 1));
    list.innerHTML = cmdShown.map((c, i) =>
      '<button type="button" data-cmd="' + c.id + '" class="flex items-center justify-between px-gutter-md py-gutter-sm rounded text-left ' + (i === cmdSel ? 'bg-light-surface-container dark:bg-dark-surface-container-high' : 'hover:bg-light-surface-container dark:hover:bg-dark-surface-container-high') + '">' +
      '<div class="flex items-center gap-gutter-sm"><span class="material-symbols-outlined text-[16px] text-light-primary dark:text-dark-primary">' + c.icon + '</span>' +
      '<span class="font-headline text-body-sm">' + esc(c.label) + '</span>' + (!q && cmdRecent.includes(c.id) ? '<span class="text-label-sm text-light-on-surface-variant">recently used</span>' : '') + '</div>' +
      (c.hotkey ? '<kbd class="font-mono text-mono-sm px-gutter-xs rounded-sm bg-light-surface-container dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant text-light-on-surface-variant">' + c.hotkey + '</kbd>' : '') +
      '</button>').join('') || '<p class="px-gutter-md py-gutter-sm text-body-sm text-light-on-surface-variant">No commands found.</p>';
    list.querySelectorAll('[data-cmd]').forEach(el => el.addEventListener('click', () => {
      const cmd = cmdCommands.find(c => c.id === el.dataset.cmd); if (cmd) runCmd(cmd);
    }));
    const a = list.querySelector('[data-cmd="' + (cmdShown[cmdSel] || {}).id + '"]');
    if (a) a.scrollIntoView({ block: 'nearest' });
  };
  if ($('cmd-input')) {
    $('cmd-input').addEventListener('input', () => { cmdSel = 0; });
    $('cmd-input').addEventListener('keydown', e => {
      if (e.key === 'ArrowDown') { e.preventDefault(); cmdSel = Math.min(cmdSel + 1, cmdShown.length - 1); renderCmdList($('cmd-input').value); }
      else if (e.key === 'ArrowUp') { e.preventDefault(); cmdSel = Math.max(cmdSel - 1, 0); renderCmdList($('cmd-input').value); }
      else if (e.key === 'Enter') { e.preventDefault(); if (cmdShown[cmdSel]) runCmd(cmdShown[cmdSel]); }
    });
  }
  // Remember the editor selection so palette editor commands act on it.
  var rvLastEditorSel = null;
  ed().addEventListener('blur', () => { rvLastEditorSel = [ed().selectionStart, ed().selectionEnd]; });

  // ---------- Hotkeys (capture phase, before the older handler) ----------
  document.addEventListener('keydown', e => {
    if (document.querySelector('.rv-modal-body')) return;
    const mod = e.metaKey || e.ctrlKey, k = e.key.toLowerCase();
    const run = (fn) => { e.preventDefault(); e.stopImmediatePropagation(); fn(); };
    if (e.key === 'F2') return run(renameCurrent);
    if (mod && e.altKey && e.key === 'ArrowLeft') return run(goBack);
    if (mod && e.altKey && e.key === 'ArrowRight') return run(goForward);
    if (e.ctrlKey && e.key === 'Tab') return run(() => nextTab(e.shiftKey ? -1 : 1));
    if (mod && !e.shiftKey && k === 'e') return run(toggleEditPreview);
    if (mod && e.shiftKey && k === 'f') return run(openPanel('search'));
    if (mod && (k === '=' || k === '+')) return run(() => fontStep(1));
    if (mod && k === '-') return run(() => fontStep(-1));
    if (mod && k === '0') return run(() => fontStep(0));
    if (!editorFocused()) return;
    if (mod && !e.shiftKey && k === 'b') return run(() => toggleWrap('**'));
    if (mod && !e.shiftKey && k === 'i') return run(() => toggleWrap('*'));
    if (mod && e.shiftKey && k === 'x') return run(() => toggleWrap('~~'));
    if (mod && e.shiftKey && k === 'h') return run(() => toggleWrap('=='));
    if (mod && k === '`') return run(() => toggleWrap('`'));
    if (mod && k === '/') return run(() => toggleWrap('%%'));
    if (mod && k === 'l') return run(() => toggleLinePrefix('check'));
    if (mod && e.key === 'Enter') return run(toggleCheckbox);
    if (mod && k === 'd') return run(deleteLine);
    if (mod && k === ']') return run(() => indentLines(1));
    if (mod && k === '[') return run(() => indentLines(-1));
    if (e.ctrlKey && !e.metaKey && /^[0-6]$/.test(e.key)) return run(() => setHeading(+e.key));
    if (e.altKey && e.shiftKey && e.key === 'ArrowDown') return run(duplicateLine);
    if (e.altKey && !mod && e.key === 'ArrowUp') return run(() => swapLine(-1));
    if (e.altKey && !mod && e.key === 'ArrowDown') return run(() => swapLine(1));
    if (e.key === 'Tab' && !mod && !e.altKey) {
      const ta = ed();
      if (ta.selectionStart !== ta.selectionEnd || /^\s*([-*+]|\d+[.)]) /.test(ta.value.slice(lineRange(ta)[0]))) return run(() => indentLines(e.shiftKey ? -1 : 1));
      if (!e.shiftKey) return run(() => insertAtCursor(rvIndentUnit()));
    }
    // Continue lists on Enter (and end the list on an empty item).
    if (e.key === 'Enter' && !mod && !e.shiftKey && !e.altKey && rvSettings.smartLists) {
      const ta = ed(); const [ls] = lineRange(ta);
      const line = ta.value.slice(ls, ta.selectionStart);
      const m = line.match(/^(\s*)([-*+] \[.\] |[-*+] |(\d+)([.)]) |> )/);
      if (!m) return;
      if (line.trim() === m[2].trim()) return run(() => edReplace(ls, ta.selectionStart, '', ls));
      let marker = m[2];
      if (m[3]) marker = (+m[3] + 1) + m[4] + ' ';
      else if (/\[.\]/.test(marker)) marker = marker.replace(/\[.\]/, '[ ]');
      return run(() => insertAtCursor('\n' + m[1] + marker));
    }
  }, true);

  // Wikilink click in preview opens the note.
  if ($('preview-content')) {
    $('preview-content').addEventListener('click', e => {
      const a = e.target.closest('a');
      if (!a) return;
      const href = decodeURIComponent(a.getAttribute('href') || '');
      if (/^[a-z]+:/i.test(href) || href.startsWith('#')) return;
      const name = href.replace(/#.*$/, '').replace(/\.md$/, '');
      const hit = allFiles.find(f => f.replace(/\.md$/, '') === name) || allFiles.find(f => baseName(f) === baseName(name));
      if (hit) { e.preventDefault(); openFile(hit); }
    });
  }

  // ================= SETTINGS WINDOW (schema-driven) =================
  // Every row reads and writes rvSettings (localStorage 'rv-settings'); rvApplySettings()
  // pushes values into the live UI. Rows marked web:false describe desktop-only
  // behaviour that the browser build cannot perform: they say so instead of pretending.
  var RVS_DEFAULTS = {
    autoUpdate: true, language: 'en', notifySlowStartup: true, cli: false, hwAccel: true,
    theme: 'system', accent: '', interfaceFont: '', textFont: '', monoFont: '', quickFontAdjust: true, translucent: false,
    showTabTitleBar: true, showRibbon: false, zoom: 100, nativeMenus: false, frameStyle: 'hidden', settingsNewWindow: false,
    defaultTabView: 'editor', editingMode: 'live', showModeInStatus: true, inlineTitle: true, strictLineBreaks: false,
    properties: 'visible', foldHeading: true, foldIndent: true, lineNumbers: false, indentGuides: true, rtl: false,
    autoPairBrackets: true, autoPairMarkdown: true, smartLists: true, indentTabs: true, tabSize: 4, pasteHtml: true, vim: false,
    defaultFile: 'last', focusNewTabs: true, newNoteLocation: 'root', newNoteFolder: '', attachmentLocation: 'root',
    linkFormat: 'shortest', autoUpdateLinks: true, wikilinks: true, allFileTypes: false,
    confirmDelete: true, deleteAttachments: 'ask', trashMode: 'local', excluded: '', configFolder: '.rust-vault', uriCallbacks: false,
    backlinksInDoc: false,
    canvasLocation: 'root', canvasWheel: 'pan', canvasModDrag: true, cardNames: 'hover', snapGrid: true, snapObjects: true, zoomThreshold: 0,
    pinnedCommands: [],
    dailyFormat: 'YYYY-MM-DD', dailyFolder: '', dailyTemplate: '', dailyOnStartup: false,
    snapshotInterval: 5, historyLength: 7,
    extractText: 'link', composerTemplate: '', confirmMerge: true,
    previewRequireMod: true, previewSources: { editor: true, preview: true, backlinks: true, graph: true, search: true, tabs: true },
    qsExistingOnly: false, qsAttachments: true,
    tplFolder: '', tplDateFormat: 'YYYY-MM-DD', tplTimeFormat: 'HH:mm',
    fileSort: 'name-asc', autoReveal: false,
    uiStyle: 'stitch', fontSource: 'bundled',
    plugins: {},
  };
  var rvSettings = (() => {
    let saved = {};
    try { saved = JSON.parse(localStorage.getItem('rv-settings') || '{}') || {}; } catch (_) {}
    return Object.assign({}, RVS_DEFAULTS, saved);
  })();
  function rvSave() { localStorage.setItem('rv-settings', JSON.stringify(rvSettings)); }
  function rvSet(k, v) { rvSettings[k] = v; rvSave(); rvApplySettings(); }

  function rvIndentUnit() { return rvSettings.indentTabs ? '\t' : ' '.repeat(rvSettings.tabSize || 4); }
  function rvTplFolderQ(sep) { const f = (rvSettings.tplFolder || '').trim().replace(/^\/+|\/+$/g, ''); return f ? sep + 'folder=' + encodeURIComponent(f) : ''; }
  function rvLinkTo(path) {
    const noExt = path.replace(/\.md$/, '');
    let target = baseName(path);
    if (rvSettings.linkFormat === 'absolute') target = noExt;
    else if (rvSettings.linkFormat === 'relative' && currentFile) {
      const from = currentFile.split('/').slice(0, -1), to = noExt.split('/');
      let i = 0; while (i < from.length && from[i] === to[i]) i++;
      target = Array(from.length - i).fill('..').concat(to.slice(i)).join('/');
    } else if (allFiles.filter(f => baseName(f) === baseName(path)).length > 1) target = noExt;
    if (rvSettings.wikilinks) return '[[' + target + ']]';
    const href = (rvSettings.linkFormat === 'shortest' ? noExt : target).split('/').map(encodeURIComponent).join('/') + '.md';
    return '[' + baseName(path) + '](' + href + ')';
  }

  // Moment-style date tokens (the subset people actually use).
  var RV_MONTHS = ['January','February','March','April','May','June','July','August','September','October','November','December'];
  var RV_DAYS = ['Sunday','Monday','Tuesday','Wednesday','Thursday','Friday','Saturday'];
  function rvFormatDate(d, fmt) {
    const p = (n, w) => String(n).padStart(w || 2, '0');
    const map = {
      YYYY: d.getFullYear(), YY: p(d.getFullYear() % 100), MMMM: RV_MONTHS[d.getMonth()], MMM: RV_MONTHS[d.getMonth()].slice(0, 3),
      MM: p(d.getMonth() + 1), M: d.getMonth() + 1, DD: p(d.getDate()), D: d.getDate(), dddd: RV_DAYS[d.getDay()], ddd: RV_DAYS[d.getDay()].slice(0, 3),
      HH: p(d.getHours()), H: d.getHours(), hh: p(d.getHours() % 12 || 12), h: d.getHours() % 12 || 12, mm: p(d.getMinutes()), ss: p(d.getSeconds()),
      A: d.getHours() < 12 ? 'AM' : 'PM', a: d.getHours() < 12 ? 'am' : 'pm',
    };
    return String(fmt).replace(/\[([^\]]*)\]|YYYY|YY|MMMM|MMM|MM|M|DD|D|dddd|ddd|HH|H|hh|h|mm|ss|A|a/g, (t, lit) => lit !== undefined ? lit : map[t]);
  }

  // ---------- Core plugins ----------
  var RV_PLUGINS = [
    ['audio-recorder', 'Audio recorder', 'Record audio and save it as an attachment.', true, 'audio-recorder'],
    ['backlinks', 'Backlinks', 'Show the notes that link to the active note.', true, 'backlinks'],
    ['bases', 'Bases', 'Browse notes as database-style tables and views.', true],
    ['bookmarks', 'Bookmarks', 'Keep favourite notes, searches and headings one click away.', true],
    ['canvas', 'Canvas', 'Lay out notes and cards on an infinite board.', true, 'canvas'],
    ['command-palette', 'Command palette', 'Run any command from the keyboard.', true, 'command-palette'],
    ['daily-notes', 'Daily notes', 'Open or create a note for today.', true, 'daily-notes'],
    ['file-recovery', 'File recovery', 'Keep periodic snapshots of your notes so you can roll back.', true, 'file-recovery'],
    ['file-explorer', 'Files', 'Browse and organise the vault in the sidebar.', true],
    ['footnotes', 'Footnotes view', 'List the footnotes of the active note.', true],
    ['format-converter', 'Format converter', 'Convert Markdown from other apps into the forms Rust Vault reads.', true, 'format-converter'],
    ['graph', 'Graph view', 'Show how your notes connect.', true],
    ['note-composer', 'Note composer', 'Merge notes together, or extract a section into a new note.', true, 'note-composer'],
    ['outgoing-links', 'Outgoing links', 'Show the links leaving the active note.', true],
    ['outline', 'Outline', 'Show the headings of the active note.', true],
    ['page-preview', 'Page preview', 'Preview a linked note by hovering over it.', true, 'page-preview'],
    ['properties', 'Properties view', 'Show the properties used across the vault.', true],
    ['publish', 'Publish', 'Publish notes as a website.', false],
    ['quick-switcher', 'Quick switcher', 'Jump to any note by typing its name.', true, 'quick-switcher'],
    ['random-note', 'Random note', 'Open a random note from the vault.', false],
    ['search', 'Search', 'Search across every note in the vault.', true],
    ['slash-commands', 'Slash commands', 'Run commands by typing "/" in the editor.', false],
    ['slides', 'Slides', 'Present a note as slides split by ---.', true],
    ['sync', 'Sync', 'Keep the vault in sync across devices.', true, 'sync'],
    ['tags', 'Tags view', 'List every tag in the vault with counts.', true],
    ['templates', 'Templates', 'Insert snippets from a templates folder.', true, 'templates'],
    ['unique-note', 'Unique note creator', 'Create notes with a timestamp-based name.', true, 'unique-note'],
    ['web-viewer', 'Web viewer', 'Open web pages in a tab.', true, 'web-viewer'],
    ['word-count', 'Word count', 'Show word and character counts in the status bar.', true],
    ['workspaces', 'Workspaces', 'Save and restore pane layouts.', true, 'workspaces'],
  ];
  var rvPluginOn = id => { const v = rvSettings.plugins[id]; return v === undefined ? (RV_PLUGINS.find(p => p[0] === id) || [])[3] !== false : !!v; };

  // ---------- Row builders ----------
  var h = (tag, cls, html) => { const el = document.createElement(tag); if (cls) el.className = cls; if (html !== undefined) el.innerHTML = html; return el; };
  var NOT_WEB = 'Not available in the browser build.';
  function ctlToggle(key, sub) {
    const b = h('button', 'rvs-toggle'); b.type = 'button'; b.setAttribute('role', 'switch');
    const get = () => sub ? rvSettings[key][sub] : rvSettings[key];
    const sync = () => { b.classList.toggle('on', !!get()); b.setAttribute('aria-checked', String(!!get())); };
    b.onclick = () => {
      if (sub) { rvSettings[key] = Object.assign({}, rvSettings[key], { [sub]: !get() }); rvSave(); rvApplySettings(); }
      else rvSet(key, !get());
      sync();
    };
    sync(); return b;
  }
  function ctlSelect(key, options, onChange) {
    const s = h('select', 'rvs-select');
    options.forEach(([v, l]) => { const o = h('option'); o.value = v; o.textContent = l; s.appendChild(o); });
    s.value = rvSettings[key];
    s.onchange = () => { rvSet(key, s.value); if (onChange) onChange(s.value); };
    return s;
  }
  function ctlSlider(key, min, max, step, fmt) {
    const w = h('div', 'rvs-slider');
    const r = h('input'); r.type = 'range'; r.min = min; r.max = max; r.step = step; r.value = rvSettings[key];
    const out = h('span', 'rvs-slider-val', fmt ? fmt(rvSettings[key]) : rvSettings[key]);
    r.oninput = () => { out.textContent = fmt ? fmt(+r.value) : r.value; rvSet(key, +r.value); };
    w.append(r, out); return w;
  }
  function ctlText(key, placeholder, onInput) {
    const i = h('input', 'rvs-text'); i.type = 'text'; i.placeholder = placeholder || ''; i.value = rvSettings[key] || '';
    i.onchange = () => rvSet(key, i.value.trim());
    if (onInput) i.oninput = () => onInput(i.value);
    return i;
  }
  function ctlButtons(...btns) {
    const w = h('div', 'rvs-btns');
    btns.forEach(([label, fn, kind]) => { const b = h('button', 'rvs-btn' + (kind ? ' ' + kind : ''), esc(label)); b.type = 'button'; b.onclick = fn; w.appendChild(b); });
    return w;
  }
  var say = msg => () => rvToast(msg);
  // row(name, desc, control, opts) -> descriptor; desc may be a function returning a node (live previews).
  var row = (name, desc, ctl, opts) => Object.assign({ name, desc, ctl }, opts || {});
  var sec = (title, rows) => ({ title, rows });

  // ---------- Pages ----------
  var rvsInfo = { name: 'Vault', version: '' };
  var RV_PAGES = [
    { id: 'general', name: 'General', icon: 'settings', sections: () => [
      sec(null, [
        row(() => 'Version ' + (rvsInfo.version || ''), 'Rust Vault is a local-first Markdown vault served from your own machine.', () => ctlButtons(['Check for updates', say('You are running the build installed on this machine.')])),
        row('Automatic updates', 'Turn off to stop checking for new versions. ' + NOT_WEB, () => ctlToggle('autoUpdate'), { web: false }),
        row('Language', 'Change the display language.', () => ctlSelect('language', [['en', 'English']])),
        row('Help', 'Learn how to use Rust Vault and find answers.', () => ctlButtons(['Open', () => { rvsClose(); $('about-modal') && ($('about-modal').hidden = false); }])),
      ]),
      sec('Account', [
        row('Your account', 'You are not logged in. An account is only needed for hosted services such as Sync and Publish, which this build does not include.', () => ctlButtons(['Log in', say('Accounts are not part of this build.')], ['Sign up', say('Accounts are not part of this build.')])),
        row('Commercial license', 'Rust Vault is free for personal and commercial use.', () => ctlButtons(['Activate', say('No license is needed.')])),
      ]),
      sec('Advanced', [
        row('Notify if startup takes long', 'Show a notice when loading the vault is slow.', () => ctlToggle('notifySlowStartup')),
        row('Command line interface', 'Rust Vault ships its own CLI: run "rust-vault --help" in a terminal.', () => ctlToggle('cli')),
        row('Hardware acceleration', 'Use the GPU for rendering. ' + NOT_WEB, () => ctlToggle('hwAccel'), { web: false }),
      ]),
    ] },
    { id: 'appearance', name: 'Appearance', icon: 'palette', sections: () => [
      sec(null, [
        row('Base color scheme', 'Choose the light or dark scheme, or follow the system.', () => ctlSelect('theme', [['system', 'Adapt to system'], ['light', 'Light'], ['dark', 'Dark']])),
        row('Accent color', 'Color used for links, highlights and controls.', () => {
          const w = h('div', 'rvs-btns');
          const c = h('input', 'rvs-color'); c.type = 'color'; c.value = rvSettings.accent || '#7b0015';
          c.oninput = () => rvSet('accent', c.value);
          const r = h('button', 'rvs-icon-btn', '<span class="material-symbols-outlined">restart_alt</span>'); r.type = 'button'; r.title = 'Restore default';
          r.onclick = () => { rvSet('accent', ''); c.value = '#7b0015'; };
          w.append(r, c); return w;
        }),
        row('Interface style', 'Crimson follows the Stitch design: a top bar, labelled sidebar tabs and a full-width status bar. Classic is the plainer original look with the ribbon.', () => ctlSelect('uiStyle', [['stitch', 'Crimson (Stitch)'], ['classic', 'Classic']])),
      ]),
      sec('Font', [
        row('Font source', 'Where Space Grotesk, Newsreader and Space Mono come from. Bundled works offline. System fonts uses the closest fonts on this computer. Google Fonts downloads them from Google on each start.', () => ctlSelect('fontSource', [['bundled', 'Bundled'], ['system', 'System fonts'], ['google', 'Google Fonts']])),
        row('Interface font', 'Font for buttons, menus and sidebars. Empty uses the default.', () => ctlText('interfaceFont', 'Space Grotesk')),
        row('Text font', 'Font for reading and editing notes.', () => ctlText('textFont', 'Newsreader')),
        row('Monospace font', 'Font for code blocks and the source editor.', () => ctlText('monoFont', 'Space Mono')),
        row('Font size', 'Text size for the editor and reading view.', () => {
          const w = ctlSlider('_fontSize', 10, 30, 1, v => v + 'px');
          return w;
        }),
        row('Quick font size adjustment', 'Change the font size with Ctrl/⌘ + scroll wheel over the editor.', () => ctlToggle('quickFontAdjust')),
      ]),
      sec('Advanced', [
        row('Custom app icon', 'Set a custom icon for the app. ' + NOT_WEB, () => ctlButtons(['Choose', say(NOT_WEB)]), { web: false }),
        row('Translucent window', 'Let the desktop show through the window. ' + NOT_WEB, () => ctlToggle('translucent'), { web: false }),
      ]),
    ] },
    { id: 'interface', name: 'Interface', icon: 'web', sections: () => [
      sec(null, [
        row('Show tab title bar', 'Show the bar with open tabs above the editor.', () => ctlToggle('showTabTitleBar')),
        row('Show ribbon', 'Show the vertical toolbar on the left edge of the window.', () => ctlToggle('showRibbon')),
      ]),
      sec('Advanced', [
        row('Zoom level', 'Scale the whole interface.', () => ctlSlider('zoom', 50, 200, 10, v => v + '%')),
        row('Native menus', 'Use the operating system\'s menus. ' + NOT_WEB, () => ctlToggle('nativeMenus'), { web: false }),
        row('Window frame style', 'How the window title bar is drawn. ' + NOT_WEB, () => ctlSelect('frameStyle', [['hidden', 'Hidden (default)'], ['native', 'Native frame'], ['custom', 'Custom frame']]), { web: false }),
        row('Open settings in a new window', 'Show Settings in a separate window. ' + NOT_WEB, () => ctlToggle('settingsNewWindow'), { web: false }),
      ]),
    ] },
    { id: 'editor', name: 'Editor', icon: 'edit_note', sections: () => [
      sec(null, [
        row('Default view for new tabs', 'The view a note opens in when the app starts.', () => ctlSelect('defaultTabView', [['split', 'Split view'], ['editor', 'Editing view'], ['preview', 'Reading view']])),
        row('Default editing mode', 'Live Preview renders Markdown beside the source; Source mode shows only the source.', () => ctlSelect('editingMode', [['live', 'Live Preview'], ['source', 'Source mode']], v => rvApplyMode(v))),
        row('Show editing mode in status bar', 'Show the current view mode at the bottom of the window.', () => ctlToggle('showModeInStatus')),
      ]),
      sec('Display', [
        row('Show inline title', 'Show the file name as a title above the note.', () => ctlToggle('inlineTitle')),
        row('Readable line length', 'Limit the line width so notes are easier to read.', () => ctlToggle('_readable')),
        row('Strict line breaks', 'Markdown ignores single line breaks in reading view.', () => ctlToggle('strictLineBreaks')),
        row('Properties in document', 'How the properties (front matter) block is shown.', () => ctlSelect('properties', [['visible', 'Visible'], ['hidden', 'Hidden'], ['source', 'Source']])),
        row('Fold heading', 'Allow folding everything under a heading.', () => ctlToggle('foldHeading')),
        row('Fold indent', 'Allow folding indented lists.', () => ctlToggle('foldIndent')),
        row('Line numbers', 'Show line numbers beside the editor.', () => ctlToggle('lineNumbers')),
        row('Indentation guides', 'Show vertical guides for indented lists in reading view.', () => ctlToggle('indentGuides')),
        row('Right-to-left (RTL)', 'Write from right to left.', () => ctlToggle('rtl')),
      ]),
      sec('Behavior', [
        row('Spellcheck', 'Underline misspelled words while editing.', () => ctlToggle('_spellcheck')),
        row('Auto-pair brackets', 'Close brackets and quotes automatically.', () => ctlToggle('autoPairBrackets')),
        row('Auto-pair Markdown syntax', 'Wrap the selection when typing *, _, ~, = or `.', () => ctlToggle('autoPairMarkdown')),
        row('Smart lists', 'Continue lists and checklists when you press Enter.', () => ctlToggle('smartLists')),
        row('Indent using tabs', 'Indent with tab characters. Turn off to indent with spaces.', () => ctlToggle('indentTabs')),
        row('Indent visual width', 'Number of spaces one tab is shown as, and indents with when using spaces.', () => ctlSlider('tabSize', 1, 8, 1)),
      ]),
      sec('Advanced', [
        row('Convert pasted HTML to Markdown', 'Pasting rich text from a web page inserts Markdown.', () => ctlToggle('pasteHtml')),
        row('Vim key bindings', 'Use Vim key bindings in the editor. Not implemented yet.', () => ctlToggle('vim'), { web: false }),
      ]),
    ] },
    { id: 'files', name: 'Files and links', icon: 'folder', sections: () => [
      sec(null, [
        row('Default file to open', 'What opens when the app starts.', () => ctlSelect('defaultFile', [['last', 'Last opened files'], ['daily', 'Daily note'], ['none', 'New tab']])),
        row('Always focus new tabs', 'Switch to a note opened in a new tab.', () => ctlToggle('focusNewTabs')),
        row('Default location for new notes', 'Where new notes are created.', () => ctlSelect('newNoteLocation', [['root', 'Vault folder'], ['current', 'Same folder as current file'], ['folder', 'In the folder specified below']], () => rvsRender())),
        ...(rvSettings.newNoteLocation === 'folder' ? [row('Folder to create new notes in', 'Folder path inside the vault.', () => ctlText('newNoteFolder', 'Example: inbox'))] : []),
        row('Default location for new attachments', 'Where pasted and dropped files go.', () => ctlSelect('attachmentLocation', [['root', 'Vault folder'], ['current', 'Same folder as current file']])),
      ]),
      sec('Links', [
        row('New link format', 'Format for links inserted automatically.', () => ctlSelect('linkFormat', [['shortest', 'Shortest path when possible'], ['relative', 'Relative path to file'], ['absolute', 'Absolute path in vault']])),
        row('Automatically update internal links', 'Rewrite links to a file when it is renamed or moved. Rust Vault always does this on rename.', () => ctlToggle('autoUpdateLinks')),
        row('Use [[Wikilinks]]', 'Insert [[Wikilinks]] instead of [Markdown](links). Turn off for maximum compatibility.', () => ctlToggle('wikilinks')),
        row('Detect all file extensions', 'Show files of every type, not only Markdown.', () => ctlToggle('allFileTypes')),
      ]),
      sec('Trash', [
        row('Confirm before deleting', 'Ask before a file is deleted.', () => ctlToggle('confirmDelete')),
        row('Delete attachments with notes', 'What to do with attachments only used by a deleted note.', () => ctlSelect('deleteAttachments', [['ask', 'Ask each time'], ['never', 'Never'], ['always', 'Always']])),
        row('Deleted files', 'Deleted files are moved to the .trash folder inside the vault, so they can be restored.', () => ctlSelect('trashMode', [['local', 'Move to vault trash (.trash folder)']])),
      ]),
      sec('Advanced', [
        row('Excluded files', 'Hide paths from the file explorer. One folder or prefix per line.', () => ctlButtons(['Manage', async () => {
          const v = await rvPrompt('Excluded files (comma separated)', rvSettings.excluded.split('\n').filter(Boolean).join(', '), 'archive/, private/');
          if (v !== null) { rvSet('excluded', v.split(',').map(x => x.trim()).filter(Boolean).join('\n')); rvsRender(); renderSidebar(allFiles); }
        }])),
        row('Override config folder', 'Name of the folder that stores vault settings.', () => ctlText('configFolder', '.rust-vault')),
        row('Allow URI callbacks', 'Let rust-vault:// links run commands. ' + NOT_WEB, () => ctlToggle('uriCallbacks'), { web: false }),
        row('Rebuild vault cache', 'Reload the file list and refresh links, tags and backlinks.', () => ctlButtons(['Rebuild', async () => { await loadFiles(); if (currentFile) { updatePreview(); updateRightPanel(activeRightPanel); } rvToast('Vault cache rebuilt'); }, 'warn'])),
      ]),
    ] },
    { id: 'hotkeys', name: 'Hotkeys', icon: 'keyboard', render: rvsRenderHotkeys },
    { id: 'keychain', name: 'Keychain', icon: 'key', render: rvsRenderKeychain },
    { id: 'core-plugins', name: 'Core plugins', icon: 'extension', render: rvsRenderPlugins },
    { id: 'community', name: 'Community plugins', icon: 'deployed_code', render: rvsRenderCommunity },
    // Plugin option pages (shown under "Core plugins" when the plugin is on)
    { id: 'backlinks', plugin: true, name: 'Backlinks', icon: 'link', sections: () => [
      sec(null, [row('Show backlinks at the bottom of notes', 'List linked mentions under the note in reading view.', () => ctlToggle('backlinksInDoc'))]),
    ] },
    { id: 'canvas', plugin: true, name: 'Canvas', icon: 'dashboard', sections: () => [
      sec(null, [
        row('Default location for new canvas files', 'Where new canvases are created.', () => ctlSelect('canvasLocation', [['root', 'Vault folder'], ['current', 'Same folder as current file']])),
        row('Mouse wheel behavior', 'What scrolling the wheel does on a canvas.', () => ctlSelect('canvasWheel', [['pan', 'Pan'], ['zoom', 'Zoom']])),
        row('Require ⌘ to drag', 'Hold ⌘ to drag cards around.', () => ctlToggle('canvasModDrag')),
        row('Show card names', 'When to show the names of embedded files.', () => ctlSelect('cardNames', [['hover', 'On hover'], ['always', 'Always'], ['never', 'Never']])),
        row('Snap to grid', 'Align cards to the grid when moving them.', () => ctlToggle('snapGrid')),
        row('Snap to objects', 'Align cards to neighbouring cards.', () => ctlToggle('snapObjects')),
        row('Zoom threshold for hiding card content', 'Below this zoom, cards show only their titles.', () => ctlSlider('zoomThreshold', -4, 4, 0.5)),
      ]),
    ] },
    { id: 'command-palette', plugin: true, name: 'Command palette', icon: 'terminal', render: rvsRenderPinned },
    { id: 'daily-notes', plugin: true, name: 'Daily notes', icon: 'today', sections: () => [
      sec(null, [
        row('Date format', () => rvsFmtDesc('dailyFormat', 'YYYY-MM-DD'), () => ctlText('dailyFormat', 'YYYY-MM-DD', v => rvsLivePreview('dailyFormat', v))),
        row('New file location', 'New daily notes are placed here. Empty uses the vault default.', () => ctlText('dailyFolder', 'Example: folder 1/folder')),
        row('Template file location', 'Note used as the template, e.g. templates/Daily.md.', () => ctlText('dailyTemplate', 'Example: folder/note')),
        row('Open daily note on startup', 'Open today\'s note when the app starts.', () => ctlToggle('dailyOnStartup')),
      ]),
    ] },
    { id: 'file-recovery', plugin: true, name: 'File recovery', icon: 'history', sections: () => [
      sec(null, [
        row('Snapshot interval', 'Minimum minutes between two snapshots of the same note.', () => ctlSlider('snapshotInterval', 1, 60, 1, v => v + ' min')),
        row('History length', 'Only list snapshots from the last N days.', () => ctlSlider('historyLength', 1, 60, 1, v => v + ' d')),
        row('Snapshots', 'Browse and restore earlier versions of the open note.', () => ctlButtons(['View', () => { rvsClose(); rvOpenRecovery(); }])),
      ]),
    ] },
    { id: 'note-composer', plugin: true, name: 'Note composer', icon: 'call_merge', sections: () => [
      sec(null, [
        row('Text after extraction', 'What replaces a section after it is extracted to a new note.', () => ctlSelect('extractText', [['link', 'Link to new file'], ['embed', 'Embed new file'], ['none', 'None']])),
        row('Template file location', 'Template applied to extracted notes.', () => ctlText('composerTemplate', 'Example: folder/note')),
        row('Confirm file merge', 'Ask before merging two notes.', () => ctlToggle('confirmMerge')),
      ]),
    ] },
    { id: 'page-preview', plugin: true, name: 'Page preview', icon: 'preview', sections: () => [
      sec(null, [row('Require ⌘ to trigger page preview on hover', 'Hover with ⌘ held to preview a link.', () => ctlToggle('previewRequireMod'))]),
      sec('Show previews in', [
        ['editor', 'Editor'], ['preview', 'Reading view'], ['backlinks', 'Backlinks'], ['search', 'Search'], ['tabs', 'Tab headers'],
      ].map(([k, l]) => row(l, null, () => ctlToggle('previewSources', k)))),
    ] },
    { id: 'quick-switcher', plugin: true, name: 'Quick switcher', icon: 'manage_search', sections: () => [
      sec(null, [
        row('Show existing notes only', 'Hide the option to create a note from the typed name.', () => ctlToggle('qsExistingOnly')),
        row('Show attachments', 'Include images and other files in results.', () => ctlToggle('qsAttachments')),
      ]),
    ] },
    { id: 'sync', plugin: true, name: 'Sync', icon: 'sync', render: rvsRenderSync },
    { id: 'templates', plugin: true, name: 'Templates', icon: 'description', sections: () => [
      sec(null, [
        row('Template folder location', 'Files in this folder are offered as templates. Empty uses the vault config.', () => ctlText('tplFolder', 'Example: templates')),
        row('Date format', () => rvsFmtDesc('tplDateFormat', 'YYYY-MM-DD'), () => ctlText('tplDateFormat', 'YYYY-MM-DD', v => rvsLivePreview('tplDateFormat', v))),
        row('Time format', () => rvsFmtDesc('tplTimeFormat', 'HH:mm'), () => ctlText('tplTimeFormat', 'HH:mm', v => rvsLivePreview('tplTimeFormat', v))),
      ]),
    ] },
  ];
  var RV_PLUGIN_PAGE = { backlinks: 'backlinks', canvas: 'canvas', 'command-palette': 'command-palette', 'daily-notes': 'daily-notes', 'file-recovery': 'file-recovery', 'note-composer': 'note-composer', 'page-preview': 'page-preview', 'quick-switcher': 'quick-switcher', sync: 'sync', templates: 'templates' };

  function rvsFmtDesc(key, def) {
    const d = h('div');
    d.innerHTML = 'Tokens: YYYY MM DD ddd dddd MMM MMMM HH mm. Text in [brackets] stays literal.<br>Your current syntax looks like this: <b class="rvs-accent" data-live="' + key + '"></b>';
    d.querySelector('b').textContent = rvFormatDate(new Date(), rvSettings[key] || def);
    return d;
  }
  function rvsLivePreview(key, v) {
    const b = document.querySelector('#rvs-content [data-live="' + key + '"]');
    if (b) b.textContent = rvFormatDate(new Date(), v || RVS_DEFAULTS[key]);
  }

  // Virtual keys that live in the editor view prefs.
  var RV_VIRTUAL = { _fontSize: 'fontSize', _readable: 'readable', _spellcheck: 'spellcheck' };
  Object.keys(RV_VIRTUAL).forEach(k => Object.defineProperty(rvSettings, k, {
    get: () => viewPrefs[RV_VIRTUAL[k]], set: v => { viewPrefs[RV_VIRTUAL[k]] = v; applyViewPrefs(); }, enumerable: false, configurable: true,
  }));

  // ---------- Applying settings to the live UI ----------
  var rvsStyle = null;
  function rvApplySettings() {
    const root = document.documentElement;
    const dark = rvSettings.theme === 'dark' || (rvSettings.theme === 'system' && matchMedia('(prefers-color-scheme: dark)').matches);
    if (root.classList.contains('dark') !== dark) {
      root.classList.toggle('dark', dark);
      if ($('theme-label')) $('theme-label').textContent = dark ? 'Dark' : 'Light';
    }
    if (!rvsStyle) { rvsStyle = document.createElement('style'); rvsStyle.id = 'rv-settings-style'; document.head.appendChild(rvsStyle); }
    const css = [];
    const a = rvSettings.accent;
    if (a) css.push(
      '.text-light-primary,.text-light-primary-container,.dark .dark\\:text-dark-primary{color:' + a + ' !important}',
      '.bg-light-primary-container,.bg-light-primary{background-color:' + a + ' !important}',
      '.border-light-primary,.dark .dark\\:border-dark-primary{border-color:' + a + ' !important}');
    root.style.setProperty('--rvs-accent', a || '');
    if (rvSettings.interfaceFont) css.push('body,.rv-classic,button,input,select{font-family:' + JSON.stringify(rvSettings.interfaceFont) + ',system-ui,sans-serif !important}');
    if (rvSettings.textFont) css.push('#preview-content,#editor-textarea{font-family:' + JSON.stringify(rvSettings.textFont) + ',system-ui,sans-serif !important}');
    if (rvSettings.monoFont) css.push('code,pre{font-family:' + JSON.stringify(rvSettings.monoFont) + ',ui-monospace,monospace !important}');
    if (!rvSettings.showTabTitleBar) css.push('#tab-bar{display:none !important}');
    if (!rvSettings.showRibbon) css.push('#rv-ribbon{display:none !important}');
    if (!rvSettings.showModeInStatus) css.push('#status-view{display:none !important}');
    if (rvSettings.properties === 'hidden') css.push('#file-properties{display:none !important}');
    if (!rvSettings.inlineTitle) css.push('#rv-inline-title,.rv-cm-title{display:none !important}');
    if (!rvSettings.indentGuides) css.push('#preview-content ul ul,#preview-content ol ol{border-left:0 !important}');
    else css.push('#preview-content li>ul,#preview-content li>ol{border-left:1px solid rgba(127,127,127,.25);margin-left:.2em;padding-left:1.2em}');
    if (!rvPluginOn('word-count')) css.push('#status-words,#status-chars{display:none !important}');
    if (!rvPluginOn('canvas')) css.push('#btn-open-canvas{display:none !important}');
    if (!rvPluginOn('publish')) css.push('#btn-open-publish{display:none !important}');
    if (!rvPluginOn('sync')) css.push('#btn-open-sync{display:none !important}');
    if (!rvPluginOn('graph')) css.push('#btn-toggle-graph{display:none !important}');
    [['backlinks', 'backlinks'], ['outgoing-links', 'outgoing'], ['outline', 'outline'], ['tags', 'tags'], ['bookmarks', 'bookmarks'], ['search', 'search'], ['footnotes', 'footnotes']]
      .forEach(([pid, panel]) => { if (!rvPluginOn(pid)) css.push('.right-panel-btn[data-right-panel="' + panel + '"]{display:none !important}'); });
    if (!rvPluginOn('workspaces')) css.push('#rv-ws-btn{display:none !important}');
    if (!rvPluginOn('audio-recorder')) css.push('#rv-rec-btn{display:none !important}');
    rvsStyle.textContent = css.join('\n');
    document.body.style.zoom = rvSettings.zoom === 100 ? '' : rvSettings.zoom / 100;
    const ta = $('editor-textarea');
    if (ta) { ta.style.tabSize = rvSettings.tabSize; ta.dir = rvSettings.rtl ? 'rtl' : 'auto'; }
    if ($('preview-content')) $('preview-content').dir = rvSettings.rtl ? 'rtl' : 'auto';
    rvApplyLineNumbers();
  }
  function rvApplyMode(mode) {
    const b = document.querySelector('[data-view-mode="' + (mode === 'source' ? 'editor' : 'split') + '"]');
    if (b) b.click();
  }

  // Line numbers: show the editor's built-in line-number column.
  function rvApplyLineNumbers() {
    const shell = $('desktop-shell'); if (shell) shell.classList.toggle('rv-show-ln', !!rvSettings.lineNumbers);
    const ln = $('line-numbers'); if (ln && !shell.classList.contains('rv-classic')) ln.style.display = rvSettings.lineNumbers ? '' : 'none';
  }

  // ---------- Editor behaviours driven by settings ----------
  (function wireEditorSettings() {
    const ta = $('editor-textarea'); if (!ta) return;
    const PAIRS = { '(': ')', '[': ']', '{': '}', '"': '"', "'": "'" };
    const MD = ['*', '_', '~', '=', '`'];
    ta.addEventListener('keydown', e => {
      if (e.metaKey || e.ctrlKey || e.altKey || e.isComposing) return;
      const s = ta.selectionStart, en = ta.selectionEnd, sel = ta.value.slice(s, en);
      if (rvSettings.autoPairMarkdown && MD.includes(e.key) && sel) {
        e.preventDefault(); edReplace(s, en, e.key + sel + e.key, s + 1); ta.setSelectionRange(s + 1, s + 1 + sel.length); return;
      }
      if (!rvSettings.autoPairBrackets) return;
      if (PAIRS[e.key] !== undefined) {
        const before = ta.value[s - 1] || '';
        if ((e.key === "'" || e.key === '"') && /\w/.test(before) && !sel) return; // apostrophes
        e.preventDefault(); edReplace(s, en, e.key + sel + PAIRS[e.key], s + 1); ta.setSelectionRange(s + 1, s + 1 + sel.length); return;
      }
      if ([')', ']', '}', '"', "'"].includes(e.key) && !sel && ta.value[s] === e.key) { e.preventDefault(); ta.setSelectionRange(s + 1, s + 1); return; }
      if (e.key === 'Backspace' && !sel && s > 0 && PAIRS[ta.value[s - 1]] === ta.value[s] && ta.value[s] !== undefined) {
        e.preventDefault(); edReplace(s - 1, s + 1, '', s - 1);
      }
    });
    ta.addEventListener('wheel', e => {
      if (!rvSettings.quickFontAdjust || !(e.ctrlKey || e.metaKey)) return;
      e.preventDefault(); fontStep(e.deltaY < 0 ? 1 : -1);
    }, { passive: false });
    ta.addEventListener('paste', e => {
      if (!rvSettings.pasteHtml) return;
      const html = e.clipboardData && e.clipboardData.getData('text/html');
      if (!html) return;
      const md = rvHtmlToMd(html);
      if (md === null) return;
      e.preventDefault(); insertAtCursor(md);
    });
  })();
  function rvHtmlToMd(html) {
    const doc = new DOMParser().parseFromString(html, 'text/html');
    const walk = (n, ctx) => {
      if (n.nodeType === 3) return n.nodeValue.replace(/\s+/g, ' ');
      if (n.nodeType !== 1) return '';
      const t = n.tagName.toLowerCase(), kids = () => Array.from(n.childNodes).map(c => walk(c, ctx)).join('');
      if (/^h[1-6]$/.test(t)) return '\n\n' + '#'.repeat(+t[1]) + ' ' + kids().trim() + '\n\n';
      switch (t) {
        case 'script': case 'style': case 'head': return '';
        case 'br': return '\n';
        case 'p': case 'div': case 'section': case 'article': return '\n\n' + kids().trim() + '\n\n';
        case 'strong': case 'b': { const k = kids(); return k.trim() ? '**' + k.trim() + '**' : k; }
        case 'em': case 'i': { const k = kids(); return k.trim() ? '*' + k.trim() + '*' : k; }
        case 'del': case 's': return '~~' + kids() + '~~';
        case 'code': return n.closest('pre') ? kids() : '`' + kids() + '`';
        case 'pre': return '\n\n```\n' + n.textContent.replace(/\n$/, '') + '\n```\n\n';
        case 'a': { const href = n.getAttribute('href'); const k = kids().trim(); return href && !href.startsWith('javascript:') ? '[' + (k || href) + '](' + href + ')' : k; }
        case 'img': { const src = n.getAttribute('src'); return src ? '![' + (n.getAttribute('alt') || '') + '](' + src + ')' : ''; }
        case 'blockquote': return '\n\n' + kids().trim().split('\n').map(l => '> ' + l).join('\n') + '\n\n';
        case 'hr': return '\n\n---\n\n';
        case 'ul': case 'ol': {
          const depth = ctx.depth || 0; let i = 0;
          return '\n' + Array.from(n.children).filter(c => c.tagName === 'LI').map(li => {
            i++; const inner = Array.from(li.childNodes).map(c => walk(c, { depth: depth + 1 })).join('').trim();
            return '  '.repeat(depth) + (t === 'ol' ? i + '. ' : '- ') + inner;
          }).join('\n') + '\n';
        }
        default: return kids();
      }
    };
    const out = walk(doc.body, {}).replace(/[ \t]+\n/g, '\n').replace(/\n{3,}/g, '\n\n').trim();
    return out || null;
  }

  // ---------- Window ----------
  var rvsPage = 'general', rvsQuery = '';
  var ov = $('settings-view');
  function rvsOpen(page) {
    if (page) rvsPage = page;
    $('rvs-title').textContent = 'Settings - ' + rvsInfo.name + ' - Rust Vault' + (rvsInfo.version ? ' ' + rvsInfo.version : '');
    ov.hidden = false; rvsRender();
    setTimeout(() => $('settings-search').focus(), 0);
  }
  function rvsClose() { ov.hidden = true; if (currentView === 'settings') currentView = 'workspace'; }
  ov.querySelector('.rvs-close').onclick = rvsClose;
  ov.addEventListener('mousedown', e => { if (e.target === ov) rvsClose(); });
  document.addEventListener('keydown', e => { if (e.key === 'Escape' && !ov.hidden && !document.querySelector('.rv-modal-body')) { e.stopPropagation(); rvsClose(); } }, true);
  $('settings-search').addEventListener('input', e => { rvsQuery = e.target.value.trim().toLowerCase(); rvsRender(); });

  // Settings opens as a window over the workspace instead of replacing it.
  var _rvsPrevSwitch = switchDesktopView;
  switchDesktopView = function (view) {
    if (view === 'settings') { rvsOpen(); return; }
    if (!ov.hidden) rvsClose();
    return _rvsPrevSwitch(view);
  };
  window.switchDesktopView = switchDesktopView;
  window.openSettings = rvsOpen;
  // The old toolbar handler toggles via currentView; give it the new behaviour.
  (function rewireSettingsButton() {
    const b = $('btn-open-settings'); if (!b) return;
    const nb = b.cloneNode(true); b.replaceWith(nb);
    nb.addEventListener('click', () => ov.hidden ? rvsOpen() : rvsClose());
  })();

  function rvsNavItem(p) {
    const b = h('button', 'rvs-nav-item' + (p.id === rvsPage && !rvsQuery ? ' active' : ''), '<span class="material-symbols-outlined">' + p.icon + '</span><span>' + esc(p.name) + '</span>');
    b.type = 'button'; b.onclick = () => { rvsPage = p.id; rvsQuery = ''; $('settings-search').value = ''; rvsRender(); };
    return b;
  }
  function rvsRender() {
    const nav = $('rvs-nav-list'); nav.innerHTML = '';
    nav.appendChild(h('div', 'rvs-nav-head', 'Options'));
    RV_PAGES.filter(p => !p.plugin).forEach(p => nav.appendChild(rvsNavItem(p)));
    const pluginPages = RV_PAGES.filter(p => p.plugin && rvPluginOn(Object.keys(RV_PLUGIN_PAGE).find(k => RV_PLUGIN_PAGE[k] === p.id)));
    if (pluginPages.length) {
      nav.appendChild(h('div', 'rvs-nav-head', 'Core plugins'));
      pluginPages.forEach(p => nav.appendChild(rvsNavItem(p)));
    }
    const content = $('rvs-content'); content.innerHTML = ''; content.scrollTop = 0;
    if (rvsQuery) { rvsRenderSearch(content); return; }
    const page = RV_PAGES.find(p => p.id === rvsPage) || RV_PAGES[0];
    if (page.render) page.render(content); else page.sections().forEach(s => content.appendChild(rvsSection(s)));
  }
  function rvsSection(s) {
    const wrap = h('div', 'rvs-section');
    if (s.title) wrap.appendChild(h('h3', 'rvs-section-title', esc(s.title)));
    const card = h('div', 'rvs-card');
    s.rows.forEach(r => card.appendChild(rvsRow(r)));
    wrap.appendChild(card); return wrap;
  }
  function rvsRow(r) {
    const el = h('div', 'rvs-row' + (r.web === false ? ' rvs-row-na' : ''));
    const info = h('div', 'rvs-info');
    info.appendChild(h('div', 'rvs-name', esc(typeof r.name === 'function' ? r.name() : r.name)));
    if (r.desc) { const d = h('div', 'rvs-desc'); if (typeof r.desc === 'function') d.appendChild(r.desc()); else d.textContent = r.desc; info.appendChild(d); }
    const ctl = h('div', 'rvs-ctl'); if (r.ctl) ctl.appendChild(r.ctl());
    el.append(info, ctl); return el;
  }
  function rvsRenderSearch(content) {
    let any = false;
    RV_PAGES.filter(p => p.sections).forEach(p => {
      p.sections().forEach(s => {
        const rows = s.rows.filter(r => {
          const name = typeof r.name === 'function' ? r.name() : r.name;
          return (name + ' ' + (typeof r.desc === 'string' ? r.desc : '')).toLowerCase().includes(rvsQuery);
        });
        if (!rows.length) return;
        any = true;
        content.appendChild(rvsSection({ title: p.name + (s.title ? ' › ' + s.title : ''), rows }));
      });
    });
    if (!any) content.appendChild(h('div', 'rvs-empty', 'No settings match "' + esc(rvsQuery) + '".'));
  }

  // ---------- Hotkeys ----------
  var rvHotkeys = (() => { try { return JSON.parse(localStorage.getItem('rv-hotkeys') || '{}') || {}; } catch (_) { return {}; } })();
  var rvSaveHotkeys = () => localStorage.setItem('rv-hotkeys', JSON.stringify(rvHotkeys));
  function rvComboFromEvent(e) {
    if (['Meta', 'Control', 'Alt', 'Shift'].includes(e.key)) return null;
    let k = e.key.length === 1 ? e.key.toUpperCase() : e.key;
    if (e.code && /^Key[A-Z]$/.test(e.code)) k = e.code.slice(3);
    if (e.code && /^Digit\d$/.test(e.code)) k = e.code.slice(5);
    return (e.ctrlKey ? 'Ctrl+' : '') + (e.metaKey ? '⌘' : '') + (e.altKey ? '⌥' : '') + (e.shiftKey ? '⇧' : '') + k;
  }
  var rvsCapture = null;
  window.addEventListener('keydown', e => {
    if (rvsCapture) {
      e.preventDefault(); e.stopImmediatePropagation();
      if (e.key === 'Escape') { rvsCapture = null; rvsRender(); return; }
      const combo = rvComboFromEvent(e); if (!combo) return;
      const id = rvsCapture; rvsCapture = null;
      const clash = cmdCommands.find(c => c.id !== id && ((rvHotkeys[c.id] || []).includes(combo) || c.hotkey === combo));
      (rvHotkeys[id] = rvHotkeys[id] || []).includes(combo) || rvHotkeys[id].push(combo);
      rvSaveHotkeys(); rvsRender();
      if (clash) rvToast('Also assigned to "' + clash.label + '"', true);
      return;
    }
    const combo = rvComboFromEvent(e); if (!combo || !(e.metaKey || e.ctrlKey || e.altKey)) return;
    const id = Object.keys(rvHotkeys).find(k => rvHotkeys[k].includes(combo));
    const cmd = id && cmdCommands.find(c => c.id === id);
    if (cmd) { e.preventDefault(); e.stopImmediatePropagation(); cmd.action(); }
  }, true);
  var rvsHkFilter = '', rvsHkChip = 'all';
  function rvsRenderHotkeys(content) {
    const top = h('div', 'rvs-hk-top');
    const box = h('div', 'rvs-search rvs-hk-search', '<span class="material-symbols-outlined">search</span>');
    const inp = h('input'); inp.type = 'search'; inp.placeholder = 'Filter...'; inp.value = rvsHkFilter;
    box.appendChild(inp);
    const kb = h('span', 'material-symbols-outlined rvs-hk-kb', 'keyboard'); kb.title = 'Commands are listed with their current hotkeys';
    top.append(box, kb); content.appendChild(top);
    const chips = h('div', 'rvs-chips');
    [['all', 'All'], ['assigned', 'Assigned'], ['mine', 'Assigned by me'], ['unassigned', 'Unassigned']].forEach(([k, l]) => {
      const c = h('button', 'rvs-chip' + (rvsHkChip === k ? ' active' : ''), l); c.type = 'button';
      c.onclick = () => { rvsHkChip = k; rvsRender(); }; chips.appendChild(c);
    });
    content.appendChild(chips);
    const card = h('div', 'rvs-card'); content.appendChild(card);
    const draw = () => {
      card.innerHTML = '';
      const q = rvsHkFilter.toLowerCase();
      const list = cmdCommands.slice().sort((a, b) => a.label.localeCompare(b.label)).filter(c => {
        const mine = (rvHotkeys[c.id] || []).length > 0, def = !!c.hotkey;
        if (rvsHkChip === 'assigned' && !mine && !def) return false;
        if (rvsHkChip === 'mine' && !mine) return false;
        if (rvsHkChip === 'unassigned' && (mine || def)) return false;
        return !q || c.label.toLowerCase().includes(q) || (c.hotkey || '').toLowerCase().includes(q) || (rvHotkeys[c.id] || []).join(' ').toLowerCase().includes(q);
      });
      list.forEach(c => {
        const el = h('div', 'rvs-row');
        el.appendChild(h('div', 'rvs-info', '<div class="rvs-name">' + esc(c.label) + '</div>'));
        const ctl = h('div', 'rvs-ctl rvs-hk-ctl');
        const keys = (rvHotkeys[c.id] || []).slice();
        if (c.hotkey) ctl.appendChild(h('span', 'rvs-kbd rvs-kbd-default', esc(c.hotkey)));
        keys.forEach(k => {
          const pill = h('span', 'rvs-kbd', esc(k) + '<button type="button" title="Delete hotkey" class="rvs-kbd-x"><span class="material-symbols-outlined">close</span></button>');
          pill.querySelector('button').onclick = () => { rvHotkeys[c.id] = rvHotkeys[c.id].filter(x => x !== k); if (!rvHotkeys[c.id].length) delete rvHotkeys[c.id]; rvSaveHotkeys(); draw(); };
          ctl.appendChild(pill);
        });
        if (rvsCapture === c.id) ctl.appendChild(h('span', 'rvs-kbd rvs-kbd-wait', 'Press hotkey...'));
        else if (!c.hotkey && !keys.length) ctl.appendChild(h('span', 'rvs-blank', 'Blank'));
        const add = h('button', 'rvs-icon-btn', '<span class="material-symbols-outlined">add_circle</span>'); add.type = 'button'; add.title = 'Customize this command';
        add.onclick = () => { rvsCapture = c.id; draw(); };
        ctl.appendChild(add);
        el.appendChild(ctl); card.appendChild(el);
      });
      if (!list.length) card.appendChild(h('div', 'rvs-empty', 'No commands found.'));
    };
    inp.oninput = () => { rvsHkFilter = inp.value; draw(); };
    draw();
    setTimeout(() => inp.focus(), 0);
  }

  // ---------- Keychain ----------
  // Secrets stay in this browser's localStorage only and are never sent to the server.
  function rvsRenderKeychain(content) {
    let secrets = []; try { secrets = JSON.parse(localStorage.getItem('rv-keychain') || '[]'); } catch (_) {}
    const save = () => localStorage.setItem('rv-keychain', JSON.stringify(secrets));
    const head = h('div', 'rvs-row rvs-row-head');
    head.appendChild(h('div', 'rvs-info', '<div class="rvs-name">Secrets</div><div class="rvs-desc">Values that plugins can use, kept only in this browser. They are never shown again or sent to the server.</div>'));
    const add = h('button', 'rvs-icon-btn', '<span class="material-symbols-outlined">add</span>'); add.type = 'button'; add.title = 'Add secret';
    add.onclick = async () => {
      const name = await rvPrompt('Secret name', '', 'e.g. github-token'); if (!name) return;
      const value = await rvPrompt('Value for "' + name + '"', '', 'Paste the value'); if (!value) return;
      secrets = secrets.filter(s => s.name !== name).concat({ name, value }); save(); rvsRender();
    };
    const ctl = h('div', 'rvs-ctl'); ctl.appendChild(add); head.appendChild(ctl);
    const card = h('div', 'rvs-card'); card.appendChild(head);
    if (!secrets.length) card.appendChild(h('div', 'rvs-empty', 'No secrets yet. Add one with +.'));
    secrets.forEach(s => {
      const el = h('div', 'rvs-row');
      el.appendChild(h('div', 'rvs-info', '<div class="rvs-name">' + esc(s.name) + '</div><div class="rvs-desc">••••••••</div>'));
      el.appendChild(ctlButtons(['Remove', async () => { if (await rvConfirm('Remove secret', 'Remove "' + s.name + '"?', 'Remove')) { secrets = secrets.filter(x => x !== s); save(); rvsRender(); } }]));
      card.appendChild(el);
    });
    const wrap = h('div', 'rvs-section'); wrap.appendChild(card); content.appendChild(wrap);
  }

  // ---------- Core plugins list ----------
  var rvsPluginQ = '';
  function rvsRenderPlugins(content) {
    const box = h('div', 'rvs-search rvs-hk-search', '<span class="material-symbols-outlined">search</span>');
    const inp = h('input'); inp.type = 'search'; inp.placeholder = 'Search plugins...'; inp.value = rvsPluginQ; box.appendChild(inp);
    content.appendChild(box);
    const card = h('div', 'rvs-card'); content.appendChild(card);
    const draw = () => {
      card.innerHTML = '';
      RV_PLUGINS.filter(p => !rvsPluginQ || (p[1] + ' ' + p[2]).toLowerCase().includes(rvsPluginQ.toLowerCase())).forEach(([id, name, desc, , page]) => {
        const el = h('div', 'rvs-row');
        el.appendChild(h('div', 'rvs-info', '<div class="rvs-name">' + esc(name) + '</div><div class="rvs-desc">' + esc(desc) + '</div>'));
        const ctl = h('div', 'rvs-ctl rvs-hk-ctl');
        if (page && rvPluginOn(id)) {
          const g = h('button', 'rvs-icon-btn', '<span class="material-symbols-outlined">settings</span>'); g.type = 'button'; g.title = 'Options';
          g.onclick = () => { rvsPage = page; rvsRender(); }; ctl.appendChild(g);
        }
        const hk = h('button', 'rvs-icon-btn', '<span class="material-symbols-outlined">add_circle</span>'); hk.type = 'button'; hk.title = 'Hotkeys';
        hk.onclick = () => { rvsPage = 'hotkeys'; rvsHkFilter = name.split(' ')[0]; rvsRender(); }; ctl.appendChild(hk);
        const t = h('button', 'rvs-toggle' + (rvPluginOn(id) ? ' on' : '')); t.type = 'button'; t.setAttribute('role', 'switch'); t.setAttribute('aria-checked', String(rvPluginOn(id)));
        t.onclick = () => { rvSettings.plugins = Object.assign({}, rvSettings.plugins, { [id]: !rvPluginOn(id) }); rvSave(); rvApplySettings(); rvsRender(); };
        ctl.appendChild(t);
        el.appendChild(ctl); card.appendChild(el);
      });
    };
    inp.oninput = () => { rvsPluginQ = inp.value; draw(); };
    draw();
  }

  function rvsRenderCommunity(content) {
    const card = h('div', 'rvs-card rvs-pad');
    card.innerHTML = '<div class="rvs-name">Restricted mode is on</div><p class="rvs-desc">Community plugins run third-party code with access to your vault. Rust Vault does not load any yet: plugin support is planned as a sandboxed system.</p>' +
      '<div class="rvs-grid">' +
      [['verified_user', 'Code review', 'Plugins would be reviewed before being listed.'], ['code', 'Open source', 'Plugin source should be public and inspectable.'], ['groups', 'Peer audit', 'Anyone can read and report on a plugin.'], ['flag', 'Report mechanism', 'Problems can be reported for removal.']]
        .map(([i, t, d]) => '<div class="rvs-grid-item"><span class="material-symbols-outlined">' + i + '</span><div><div class="rvs-name">' + t + '</div><div class="rvs-desc">' + d + '</div></div></div>').join('') + '</div>';
    const b = ctlButtons(['Turn on community plugins', say('Community plugins are not available yet.'), 'primary']);
    b.classList.add('rvs-center'); card.appendChild(b);
    const wrap = h('div', 'rvs-section'); wrap.appendChild(card); content.appendChild(wrap);
  }

  function rvsRenderSync(content) {
    const card = h('div', 'rvs-card rvs-pad');
    card.innerHTML = '<div class="rvs-name">GitHub sync</div><p class="rvs-desc">Keep this vault in a GitHub repository with git: full history, and your notes on every computer. Set it up in a few steps.</p>';
    const go = h('button', 'rvs-btn primary', 'Open GitHub sync'); go.type = 'button'; go.style.marginTop = '10px';
    go.onclick = () => { rvsClose(); switchDesktopView('sync'); };
    card.appendChild(go);
    content.appendChild(card);
  }

  function rvsRenderPinned(content) {
    const head = h('div', 'rvs-row rvs-row-head');
    head.appendChild(h('div', 'rvs-info', '<div class="rvs-name">Pinned commands</div><div class="rvs-desc">Shown at the top of the command palette before you type.</div>'));
    const add = h('button', 'rvs-icon-btn', '<span class="material-symbols-outlined">add</span>'); add.type = 'button'; add.title = 'Pin a command';
    add.onclick = async () => {
      const id = await rvPick('Pin a command', cmdCommands.filter(c => !rvSettings.pinnedCommands.includes(c.id)).map(c => ({ label: c.label, value: c.id })));
      if (id) { rvSet('pinnedCommands', rvSettings.pinnedCommands.concat(id)); rvsRender(); }
    };
    const ctl = h('div', 'rvs-ctl'); ctl.appendChild(add); head.appendChild(ctl);
    const card = h('div', 'rvs-card'); card.appendChild(head);
    rvSettings.pinnedCommands.forEach(id => {
      const c = cmdCommands.find(x => x.id === id); if (!c) return;
      const el = h('div', 'rvs-row');
      el.appendChild(h('div', 'rvs-info', '<div class="rvs-name">' + esc(c.label) + '</div>'));
      el.appendChild(ctlButtons(['Unpin', () => { rvSet('pinnedCommands', rvSettings.pinnedCommands.filter(x => x !== id)); rvsRender(); }]));
      card.appendChild(el);
    });
    const wrap = h('div', 'rvs-section'); wrap.appendChild(card); content.appendChild(wrap);
  }

  // Command palette: pinned commands first when nothing is typed.
  var _rvsPrevRender = renderCmdList;
  renderCmdList = function (q) {
    if (q || !rvSettings.pinnedCommands.length) return _rvsPrevRender(q);
    const saved = cmdCommands.slice();
    const pinned = rvSettings.pinnedCommands.map(id => saved.find(c => c.id === id)).filter(Boolean);
    cmdCommands.length = 0; pinned.concat(saved.filter(c => !pinned.includes(c))).forEach(c => cmdCommands.push(c));
    // Recently-used ordering would move pinned items; temporarily hide recents.
    const recentCopy = cmdRecent.splice(0);
    try { _rvsPrevRender(q); } finally { cmdRecent.push(...recentCopy); cmdCommands.length = 0; saved.forEach(c => cmdCommands.push(c)); }
  };

  // ---------- Daily notes honour the settings ----------
  var _rvsPrevDaily = openDailyNote;
  openDailyNote = async function (dateOverride) {
    const fmt = (rvSettings.dailyFormat || '').trim();
    if (!fmt || fmt === 'YYYY-MM-DD') {
      if (!rvSettings.dailyFolder && !rvSettings.dailyTemplate) return _rvsPrevDaily(dateOverride);
    }
    const d = dateOverride || new Date();
    const stamp = rvFormatDate(d, fmt || 'YYYY-MM-DD');
    let folder = (rvSettings.dailyFolder || '').trim().replace(/^\/+|\/+$/g, '');
    if (!folder) { try { folder = ((await rvJson('/api/daily-config')).folder || '').replace(/\/+$/, ''); } catch (_) {} }
    const path = (folder ? folder + '/' : '') + stamp + '.md';
    if (allFiles.includes(path)) { openFile(path); return; }
    let content = '# ' + baseName(stamp) + '\n\n';
    const tpl = (rvSettings.dailyTemplate || '').trim().replace(/\.md$/, '');
    if (tpl) {
      const parts = tpl.split('/'), name = parts.pop() + '.md', tf = parts.join('/');
      try { content = (await rvJson('/api/template?name=' + encodeURIComponent(name) + '&title=' + encodeURIComponent(baseName(stamp)) + (tf ? '&folder=' + encodeURIComponent(tf) : ''))).content; }
      catch (e) { rvToast('Daily note template not found: ' + tpl, true); }
    }
    try {
      const r = await rvJson('/api/file?path=' + encodeURIComponent(path), { method: 'POST', body: content, headers: { 'Content-Type': 'text/plain' } });
      await loadFiles(); openFile(r.path);
    } catch (e) { rvToast(e.message, true); }
  };

  // ---------- New note: in-app prompt + location setting ----------
  async function rvNewNote() {
    const name = await rvPrompt('New note', 'Untitled', 'Note name'); if (!name) return;
    let folder = '';
    if (rvSettings.newNoteLocation === 'current' && currentFile && currentFile.includes('/')) folder = currentFile.split('/').slice(0, -1).join('/');
    if (rvSettings.newNoteLocation === 'folder') folder = (rvSettings.newNoteFolder || '').trim().replace(/^\/+|\/+$/g, '');
    const file = (name.endsWith('.md') ? name : name + '.md');
    const path = (folder ? folder + '/' : '') + file;
    try {
      const r = await rvJson('/api/file?path=' + encodeURIComponent(path), { method: 'POST', body: '', headers: { 'Content-Type': 'text/plain' } });
      await loadFiles(); openFile(r.path);
    } catch (e) { rvToast(e.message, true); }
  }
  newNote = rvNewNote; window.newNote = rvNewNote;
  ['btn-new-note', 'm-dock-new'].forEach(id => { const b = $(id); if (!b) return; const nb = b.cloneNode(true); b.replaceWith(nb); nb.addEventListener('click', rvNewNote); });

  // ---------- File explorer: excluded files ----------
  var _rvsPrevSidebar = renderSidebar;
  renderSidebar = function (list) {
    const ex = (rvSettings.excluded || '').split('\n').map(s => s.trim().replace(/^\/+/, '')).filter(Boolean);
    return _rvsPrevSidebar(ex.length ? list.filter(f => !ex.some(x => f === x || f.startsWith(x.endsWith('/') ? x : x + '/'))) : list);
  };

  // ---------- Remember last file / startup file ----------
  var _rvsPrevOpen2 = openFile;
  openFile = async function (path) { const r = await _rvsPrevOpen2(path); if (currentFile) localStorage.setItem('rv-last-file', currentFile); return r; };
  window._openFile = openFile;

  // ---------- Backlinks at the bottom of notes ----------
  var _rvsPrevPreview = updatePreview;
  updatePreview = async function () {
    const r = await _rvsPrevPreview.apply(this, arguments);
    const pv = $('preview-content');
    if (!pv || !currentFile) return r;
    const old = $('rv-doc-backlinks'); if (old) old.remove();
    if (rvSettings.backlinksInDoc && rvPluginOn('backlinks')) {
      const file = currentFile;
      const bl = await api('/api/backlinks?path=' + encodeURIComponent(file)).catch(() => []);
      if (file !== currentFile || $('rv-doc-backlinks')) return r;
      const box = h('div', 'rvs-doc-backlinks'); box.id = 'rv-doc-backlinks';
      box.innerHTML = '<div class="rvs-doc-bl-head">Linked mentions <span>' + (bl || []).length + '</span></div>' +
        ((bl || []).length ? (bl || []).map(b => { const p = b.path || b; return '<button type="button" data-bl-open="' + esc(p) + '">' + esc(baseName(p)) + '</button>'; }).join('') : '<div class="rvs-desc">No backlinks found.</div>');
      box.querySelectorAll('[data-bl-open]').forEach(b => b.onclick = () => openFile(b.dataset.blOpen));
      pv.appendChild(box);
    }
    return r;
  };

  // ---------- Vault name, version, vault switcher, About ----------
  rvJson('/api/vault-info').then(info => {
    rvsInfo = info;
    ['vault-name-label', 'vault-popup-name'].forEach(id => { if ($(id)) $(id).textContent = info.name; });
    document.querySelectorAll('.rv-version-label').forEach(el => el.textContent = 'Version ' + info.version);
    if ($('vault-list-name')) $('vault-list-name').textContent = info.name;
    if ($('vault-list-path')) $('vault-list-path').textContent = info.path || '';
  }).catch(() => {});
  var _rvsPrevLoad = loadFiles;
  loadFiles = async function () {
    if (rvSettings.fileSort.startsWith('mtime') || rvSettings.fileSort.startsWith('ctime')) await rvLoadFileTimes();
    const r = await _rvsPrevLoad.apply(this, arguments);
    ['vault-name-label', 'vault-popup-name'].forEach(id => { if ($(id) && rvsInfo.name !== 'Vault') $(id).textContent = rvsInfo.name; });
    return r;
  };

  // ---------- Commands ----------
  cmdCommands.push(
    { id: 'open-settings-hotkeys', label: 'Settings: Open hotkeys', icon: 'keyboard', hotkey: '', action: () => rvsOpen('hotkeys') },
    { id: 'open-settings-core-plugins', label: 'Settings: Open core plugins', icon: 'extension', hotkey: '', action: () => rvsOpen('core-plugins') },
    { id: 'toggle-line-numbers', label: 'Toggle line numbers', icon: 'format_list_numbered', hotkey: '', action: () => rvSet('lineNumbers', !rvSettings.lineNumbers) },
  );
  var settingsCmd = cmdCommands.find(c => c.id === 'open-settings'); if (settingsCmd) settingsCmd.action = () => rvsOpen();

  // ---------- Startup ----------
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => { if (rvSettings.theme === 'system') rvApplySettings(); });
  // The theme button now writes the setting, so the choice survives a reload.
  (function rewireTheme() {
    const b = $('btn-toggle-theme'); if (!b) return;
    const nb = b.cloneNode(true); b.replaceWith(nb);
    nb.addEventListener('click', () => rvSet('theme', document.documentElement.classList.contains('dark') ? 'light' : 'dark'));
  })();
  rvApplySettings();
  setTimeout(() => {
    if (rvSettings.defaultTabView !== 'split') { const b = document.querySelector('[data-view-mode="' + rvSettings.defaultTabView + '"]'); if (b) b.click(); }
    else if (rvSettings.editingMode === 'source') rvApplyMode('source');
    if (currentFile) return;
    if (rvSettings.dailyOnStartup || rvSettings.defaultFile === 'daily') { openDailyNote(); return; }
    const last = localStorage.getItem('rv-last-file');
    if (rvSettings.defaultFile === 'last' && last && allFiles.includes(last)) openFile(last);
  }, 400);

  // ================= LAYOUT: ribbon, explorer toolbar, view header, mentions =================
  var rvIconBtn = (icon, title, fn, id) => {
    const b = h('button', 'rv-ib', '<span class="material-symbols-outlined">' + icon + '</span>'); b.type = 'button'; b.title = title; b.setAttribute('aria-label', title);
    if (id) b.id = id; b.addEventListener('click', fn); return b;
  };
  var rvCmd = id => () => { const c = cmdCommands.find(x => x.id === id); if (c) c.action(); };
  (function buildRibbon() {
    const sb = $('sidebar'); if (!sb || $('rv-ribbon')) return;
    const rb = h('nav', 'rv-ribbon'); rb.id = 'rv-ribbon'; rb.setAttribute('aria-label', 'Ribbon');
    const top = h('div', 'rv-ribbon-group'), bottom = h('div', 'rv-ribbon-group');
    top.append(
      rvIconBtn('left_panel_close', 'Toggle left sidebar', () => toggleLeftSidebar()),
      rvIconBtn('manage_search', 'Open quick switcher', () => openQS()),
      rvIconBtn('hub', 'Open graph view', () => { const b = $('btn-toggle-graph'); if (b) b.click(); }),
      rvIconBtn('dashboard', 'Open canvas', () => { const b = $('btn-open-canvas'); if (b) b.click(); }),
      rvIconBtn('calendar_today', 'Open today\'s daily note', () => openDailyNote()),
      rvIconBtn('description', 'Insert template', () => insertTemplate()),
      rvIconBtn('terminal', 'Open command palette', () => toggleCmdPalette()),
      rvIconBtn('shuffle', 'Open random note', () => openRandomNote()),
    );
    bottom.append(
      rvIconBtn('help', 'Help', () => { const m = $('about-modal'); if (m) m.hidden = false; }),
      rvIconBtn('settings', 'Settings', () => rvsOpen()),
    );
    rb.append(top, bottom);
    sb.parentElement.insertBefore(rb, sb);
  })();

  (function wrapSidebarToolbar() {
    const _prev = renderSidebar;
    renderSidebar = function (list) {
      const r = _prev(list);
      const sb = $('sidebar'); if (!sb) return r;
      const bar = h('div', 'rv-explorer-bar');
      bar.append(
        rvIconBtn('edit_square', 'New note', () => newNote()),
        rvIconBtn('create_new_folder', 'New folder', () => newFolderNote()),
        rvIconBtn('swap_vert', 'Change sort order', e => { e.stopPropagation(); rvSortMenu(e.currentTarget); }),
        rvIconBtn('web_asset', 'Auto-reveal current file', () => { rvSet('autoReveal', !rvSettings.autoReveal); if (rvSettings.autoReveal) rvRevealCurrent(); else renderSidebar(files); }, 'rv-auto-reveal'),
        (() => {
          const all = Object.keys(rvFolderSet()), anyOpen = all.some(f => folderState[f] !== false);
          return rvIconBtn(anyOpen ? 'unfold_less' : 'unfold_more', anyOpen ? 'Collapse all' : 'Expand all', () => {
            if (anyOpen) all.forEach(f => folderState[f] = false); else all.forEach(f => delete folderState[f]);
            renderSidebar(files);
          });
        })(),
      );
      if (rvSettings.autoReveal) bar.querySelector('#rv-auto-reveal').classList.add('active');
      sb.prepend(bar);
      return r;
    };
    function rvFolderSet() { const s = {}; (files || []).forEach(f => { const p = f.split('/'); p.pop(); while (p.length) { s[p.join('/')] = 1; p.pop(); } }); return s; }
  })();

  // View header: back / forward, note title, reading toggle, "..." menu.
  (function buildViewHeader() {
    const tb = $('tab-bar'); if (!tb || $('rv-view-header')) return;
    const vh = h('div', 'rv-view-header'); vh.id = 'rv-view-header';
    const nav = h('div', 'rv-vh-nav');
    const back = rvIconBtn('arrow_back', 'Navigate back', () => goBack(), 'rv-vh-back');
    const fwd = rvIconBtn('arrow_forward', 'Navigate forward', () => goForward(), 'rv-vh-fwd');
    nav.append(back, fwd);
    const title = h('div', 'rv-vh-title'); title.id = 'rv-vh-title';
    const actions = h('div', 'rv-vh-actions');
    const modeBtn = rvIconBtn('chrome_reader_mode', 'Toggle reading view (⌘E)', () => toggleEditPreview(), 'rv-vh-mode');
    const more = rvIconBtn('more_horiz', 'More options', e => { e.stopPropagation(); rvVhMenu(more); });
    actions.append(modeBtn, more);
    vh.append(nav, title, actions);
    tb.after(vh);
    title.addEventListener('click', () => { if (currentFile) renameCurrent(); });
    title.title = 'Click to rename';
  })();
  function rvVhMenu(anchor) {
    const old = $('rv-vh-menu'); if (old) { old.remove(); return; }
    const m = h('div', 'rv-menu'); m.id = 'rv-vh-menu';
    const item = (icon, label, fn, danger) => { const b = h('button', 'rv-menu-item' + (danger ? ' danger' : ''), '<span class="material-symbols-outlined">' + icon + '</span><span>' + label + '</span>'); b.type = 'button'; b.onclick = () => { m.remove(); fn(); }; m.appendChild(b); };
    const sep = () => m.appendChild(h('div', 'rv-menu-sep'));
    item('chrome_reader_mode', 'Reading view', () => toggleEditPreview());
    item('vertical_split', 'Split view', () => { const b = document.querySelector('[data-view-mode="split"]'); if (b) b.click(); });
    sep();
    item('edit', 'Rename...', renameCurrent);
    item('drive_file_move', 'Move file to...', moveCurrent);
    item('bookmark', 'Bookmark...', toggleBookmarkCurrent);
    item('content_copy', 'Make a copy', duplicateCurrent);
    item('call_merge', 'Merge entire file with...', mergeCurrentInto);
    sep();
    item('link', 'Copy path', () => currentFile && copyText(currentFile, 'Path'));
    item('picture_as_pdf', 'Export to PDF...', exportPdf);
    item('history', 'Open version history', rvOpenRecovery);
    sep();
    item('delete', 'Delete file', deleteCurrent, true);
    document.body.appendChild(m);
    const r = anchor.getBoundingClientRect();
    m.style.top = (r.bottom + 4) + 'px'; m.style.right = (innerWidth - r.right) + 'px';
    setTimeout(() => document.addEventListener('click', function off(e) { if (!m.contains(e.target)) { m.remove(); } document.removeEventListener('click', off); }), 0);
  }
  function rvUpdateViewHeader() {
    const t = $('rv-vh-title'); if (!t) return;
    t.textContent = currentFile ? baseName(currentFile) : 'New tab';
    const crumbs = currentFile && currentFile.includes('/') ? currentFile.split('/').slice(0, -1).join(' / ') + ' / ' : '';
    t.dataset.crumb = crumbs;
    $('rv-vh-back').disabled = !navBack.length; $('rv-vh-fwd').disabled = !navFwd.length;
    const cur = document.querySelector('.view-mode-btn[aria-pressed="true"]');
    const reading = cur && cur.dataset.viewMode === 'preview';
    $('rv-vh-mode').querySelector('span').textContent = reading ? 'edit_note' : 'chrome_reader_mode';
    $('rv-vh-mode').title = reading ? 'Switch to editing view (⌘E)' : 'Switch to reading view (⌘E)';
  }
  var _rvsOpen3 = openFile;
  openFile = async function (path) { const r = await _rvsOpen3(path); rvUpdateViewHeader(); return r; };
  window._openFile = openFile;
  document.addEventListener('click', e => { if (e.target.closest('[data-view-mode]')) setTimeout(rvUpdateViewHeader, 0); });
  var _rvsSwitch2 = switchDesktopView;
  switchDesktopView = function (view) { const r = _rvsSwitch2(view); const vh = $('rv-view-header'); if (vh && view !== 'settings') vh.hidden = view !== 'workspace'; return r; };
  window.switchDesktopView = switchDesktopView;
  setTimeout(rvUpdateViewHeader, 500);

  // Backlinks pane: "Linked mentions" and "Unlinked mentions" sections.
  var _rvsPanel2 = updateRightPanel;
  updateRightPanel = async function (panel) {
    if (panel !== 'backlinks') return _rvsPanel2(panel);
    const body = $('right-panel-body'); if (!body) return;
    if ($('right-panel-title')) $('right-panel-title').textContent = 'Backlinks';
    if (!currentFile) { body.innerHTML = '<p class="rvs-desc">No file open.</p>'; return; }
    const file = currentFile, name = baseName(file);
    body.innerHTML = '';
    const mk = (label, open) => {
      const d = h('details', 'rv-mentions'); d.open = open;
      d.innerHTML = '<summary><span class="material-symbols-outlined rv-chev">chevron_right</span><span>' + label + '</span><span class="rv-count"></span></summary><div class="rv-mention-list"></div>';
      body.appendChild(d); return d;
    };
    const linked = mk('Linked mentions', true), unlinked = mk('Unlinked mentions', false);
    const row = p => '<button type="button" data-bl-open="' + esc(p) + '" class="rv-mention"><span class="material-symbols-outlined">description</span><span>' + esc(baseName(p)) + '</span></button>';
    const bind = el => el.querySelectorAll('[data-bl-open]').forEach(b => b.onclick = () => openFile(b.dataset.blOpen));
    const bl = (await api('/api/backlinks?path=' + encodeURIComponent(file)).catch(() => [])) || [];
    if (file !== currentFile) return;
    const linkedPaths = bl.map(b => b.path || b);
    linked.querySelector('.rv-count').textContent = linkedPaths.length;
    linked.querySelector('.rv-mention-list').innerHTML = linkedPaths.length ? linkedPaths.map(row).join('') : '<p class="rvs-desc">No backlinks found.</p>';
    bind(linked);
    let loaded = false;
    unlinked.addEventListener('toggle', async () => {
      if (!unlinked.open || loaded) return; loaded = true;
      const list = unlinked.querySelector('.rv-mention-list'); list.innerHTML = '<p class="rvs-desc">Searching...</p>';
      const hits = (await api('/api/search?q=' + encodeURIComponent(name)).catch(() => [])) || [];
      const esc_re = name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
      const word = new RegExp('(^|[^\\w])' + esc_re + '(?![\\w])', 'i');
      const found = [];
      for (const hit of hits.map(x => x.path).filter(p => p !== file && !linkedPaths.includes(p)).slice(0, 20)) {
        try {
          const c = ((await api('/api/file?path=' + encodeURIComponent(hit))) || {}).content || '';
          if (word.test(c.replace(/\[\[[^\]]*\]\]|\]\([^)]*\)/g, ''))) found.push(hit);
        } catch (_) {}
      }
      unlinked.querySelector('.rv-count').textContent = found.length;
      list.innerHTML = found.length ? found.map(row).join('') : '<p class="rvs-desc">No unlinked mentions found.</p>';
      bind(list);
    });
  };

  // ---------- File recovery: snapshot the on-disk version before each save ----------
  var rvSnapTimes = {};
  var _rvsSave = saveFile;
  saveFile = async function () {
    const file = currentFile;
    if (file && rvPluginOn('file-recovery')) {
      const now = Date.now(), last = rvSnapTimes[file] || 0;
      if (now - last >= (rvSettings.snapshotInterval || 5) * 60000) {
        rvSnapTimes[file] = now;
        try { await fetch('/api/history/save?path=' + encodeURIComponent(file), { method: 'PUT' }); } catch (_) {}
      }
    }
    return _rvsSave.apply(this, arguments);
  };
  window.saveFile = saveFile;
  async function rvOpenRecovery() {
    if (!requireFile()) return;
    const file = currentFile;
    let versions = [];
    try { versions = await rvJson('/api/history?path=' + encodeURIComponent(file)); } catch (e) { rvToast(e.message, true); return; }
    const cutoff = Date.now() / 1000 - (rvSettings.historyLength || 7) * 86400;
    versions = versions.filter(v => v >= cutoff);
    const wrap = rvModalShell('File recovery: ' + baseName(file));
    wrap.firstElementChild.style.width = '820px';
    wrap.addEventListener('click', e => { if (e.target === wrap) wrap.remove(); });
    const body = wrap.querySelector('.rv-modal-body');
    if (!versions.length) { body.innerHTML = '<p class="rvs-desc">No snapshots yet. A snapshot of the saved version is taken before you save changes, at most every ' + rvSettings.snapshotInterval + ' min.</p>'; return; }
    body.innerHTML = '<div class="rv-recovery"><div class="rv-rec-list"></div><div class="rv-rec-view"><pre class="rv-rec-pre"></pre><div class="rvs-btns"><button type="button" class="rvs-btn" data-x="copy">Copy</button><button type="button" class="rvs-btn primary" data-x="restore">Restore</button></div></div></div>';
    const list = body.querySelector('.rv-rec-list'), pre = body.querySelector('.rv-rec-pre');
    let content = '';
    const show = async (v, btn) => {
      list.querySelectorAll('button').forEach(b => b.classList.toggle('active', b === btn));
      try { content = (await rvJson('/api/history/version?path=' + encodeURIComponent(file) + '&version=' + v)).content; pre.textContent = content; }
      catch (e) { pre.textContent = e.message; content = ''; }
    };
    versions.forEach((v, i) => {
      const b = h('button', '', esc(new Date(v * 1000).toLocaleString())); b.type = 'button'; b.onclick = () => show(v, b); list.appendChild(b);
      if (i === 0) show(v, b);
    });
    body.querySelector('[data-x=copy]').onclick = () => copyText(content, 'Snapshot');
    body.querySelector('[data-x=restore]').onclick = async () => {
      if (!content || currentFile !== file) return;
      if (!await rvConfirm('Restore snapshot', 'Replace the current contents of "' + baseName(file) + '" with this snapshot? The current version is snapshotted first.', 'Restore')) return;
      rvSnapTimes[file] = 0;
      const ta = $('editor-textarea'); ta.value = content; dirty = true; await saveFile(); updatePreview();
      wrap.remove(); rvToast('Snapshot restored');
    };
  }
  cmdCommands.push({ id: 'file-recovery', label: 'File recovery: Open local history', icon: 'history', hotkey: '', action: rvOpenRecovery });


  // ---------- File explorer sort order ----------
  var RV_SORTS = [
    ['name-asc', 'File name (A to Z)'], ['name-desc', 'File name (Z to A)'],
    ['mtime-desc', 'Modified time (new to old)'], ['mtime-asc', 'Modified time (old to new)'],
    ['ctime-desc', 'Created time (new to old)'], ['ctime-asc', 'Created time (old to new)'],
  ];
  var rvFileTimes = {};
  function rvSortMode() { try { return rvSettings.fileSort || 'name-asc'; } catch (_) { return 'name-asc'; } }
  async function rvLoadFileTimes() { try { rvFileTimes = await rvJson('/api/file-times'); } catch (_) { rvFileTimes = {}; } }
  var rvCollator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
  function rvSortFiles(list) {
    const mode = rvSortMode();
    const name = f => f.split('/').pop();
    const byName = (a, b) => rvCollator.compare(name(a), name(b));
    const arr = list.slice();
    if (mode === 'name-asc') return arr.sort(byName);
    if (mode === 'name-desc') return arr.sort((a, b) => byName(b, a));
    const i = mode.startsWith('mtime') ? 0 : 1, dir = mode.endsWith('desc') ? -1 : 1;
    const t = f => (rvFileTimes[f] || [0, 0])[i];
    return arr.sort((a, b) => (t(a) - t(b)) * dir || byName(a, b));
  }
  // Folders follow the same order. For time sorts a folder's time is the latest time
  // of any note inside it (subfolders included); ties fall back to A to Z.
  function rvSortFolders(list) {
    const mode = rvSortMode();
    const arr = list.slice().sort((a, b) => rvCollator.compare(a, b));
    if (mode === 'name-asc') return arr;
    if (mode === 'name-desc') return arr.reverse();
    const i = mode.startsWith('mtime') ? 0 : 1, dir = mode.endsWith('desc') ? -1 : 1;
    const latest = {};
    Object.keys(rvFileTimes).forEach(f => {
      const t = rvFileTimes[f][i], parts = f.split('/'); parts.pop();
      while (parts.length) { const k = parts.join('/'); if (!(latest[k] >= t)) latest[k] = t; parts.pop(); }
    });
    return arr.sort((a, b) => ((latest[a] || 0) - (latest[b] || 0)) * dir || rvCollator.compare(a, b));
  }
  function rvSortMenu(anchor) {
    const old = $('rv-sort-menu'); if (old) { old.remove(); return; }
    const m = h('div', 'rv-menu'); m.id = 'rv-sort-menu';
    RV_SORTS.forEach(([id, label], i) => {
      if (i && i % 2 === 0) m.appendChild(h('div', 'rv-menu-sep'));
      const b = h('button', 'rv-menu-item', '<span class="material-symbols-outlined">' + (rvSettings.fileSort === id ? 'check' : '') + '</span><span>' + label + '</span>');
      b.type = 'button';
      b.onclick = async () => {
        m.remove(); rvSettings.fileSort = id; rvSave();
        if (id.startsWith('mtime') || id.startsWith('ctime')) await rvLoadFileTimes();
        renderSidebar(files);
      };
      m.appendChild(b);
    });
    document.body.appendChild(m);
    const r = anchor.getBoundingClientRect();
    m.style.top = (r.bottom + 4) + 'px'; m.style.left = r.left + 'px';
    setTimeout(() => document.addEventListener('click', function off(e) { if (!m.contains(e.target)) m.remove(); document.removeEventListener('click', off); }), 0);
  }

  // ================= CLASSIC LAYOUT: left sidebar | tabbed centre | right sidebar =================
  // Re-parents existing elements (ids and listeners are kept) into a three-column shell.
  (function buildClassicLayout() {
    const shell = $('desktop-shell'); if (!shell || $('rv-app')) return;
    shell.classList.add('rv-classic');
    const header = shell.querySelector(':scope > header');
    if (header) header.classList.add('rv-top-header');

    const app = h('div', 'rv-app'); app.id = 'rv-app';
    const left = h('div', 'rv-left'); left.id = 'rv-left';
    const center = h('div', 'rv-center'); center.id = 'rv-center';
    const right = h('div', 'rv-right'); right.id = 'rv-right';
    if (header) header.after(app); else shell.prepend(app);
    const ribbon = $('rv-ribbon');
    if (ribbon) app.appendChild(ribbon);
    app.append(left, center, right);

    // Centre column: tab bar, view header, then every view container.
    ['tab-bar', 'rv-view-header', 'new-tab-page', 'base-view', 'workspace-view', 'graph-view', 'canvas-view', 'sketch-view', 'publish-view', 'sync-view']
      .forEach(id => { const el = $(id); if (el) center.appendChild(el); });
    // Graph highlight search lives inside the graph view now.
    const gsb = $('graph-search-box'); if (gsb && $('graph-view')) { gsb.classList.add('rv-graph-search'); $('graph-view').appendChild(gsb); }

    // Tab bar: "+" stays, add a tab-list dropdown at the far end.
    const tb = $('tab-bar');
    if (tb) {
      tb.appendChild(h('div', 'rv-spacer'));
      tb.appendChild(rvIconBtn('expand_more', 'Show open tabs', e => { e.stopPropagation(); rvTabMenu(e.currentTarget); }));
    }

    // ---- Left sidebar ----
    const lTop = h('div', 'rv-side-top');
    const lTabs = h('div', 'rv-side-tabs');
    [['files', 'folder_open', 'Files'], ['search', 'search', 'Search'], ['bookmarks', 'bookmark', 'Bookmarks']].forEach(([id, icon, title]) => {
      const b = rvIconBtn(icon, title, () => rvLeftShow(id)); b.dataset.leftTab = id; lTabs.appendChild(b);
    });
    lTop.append(lTabs, h('div', 'rv-spacer'), rvIconBtn('left_panel_close', 'Collapse sidebar', () => rvToggleSide('left')));
    const lBody = h('div', 'rv-side-body');
    const sb = $('sidebar'); if (sb) lBody.appendChild(sb);
    const lSearch = h('div', 'rv-left-panel'); lSearch.id = 'rv-left-search'; lSearch.hidden = true;
    const lBm = h('div', 'rv-left-panel'); lBm.id = 'rv-left-bookmarks'; lBm.hidden = true;
    lBody.append(lSearch, lBm);
    const vaultBar = h('div', 'rv-vault-bar');
    const vsb = $('vault-switcher-btn');
    if (vsb) {
      const ic = vsb.querySelector('.material-symbols-outlined'); if (ic) ic.textContent = 'unfold_more';
      vsb.className = 'rv-vault-btn'; vaultBar.appendChild(vsb);
      const oldLeft = shell.querySelector('footer > div'); if (oldLeft && !oldLeft.contains(vsb)) oldLeft.classList.add('rv-footer-old');
    }
    vaultBar.append(h('div', 'rv-spacer'),
      rvIconBtn('help', 'Help', () => { const m = $('about-modal'); if (m) m.hidden = false; }),
      rvIconBtn('settings', 'Settings', () => rvsOpen()));
    left.append(lTop, lBody, vaultBar);
    // The footer's old decorative help/settings icons duplicate the vault bar.
    const ftLeft = shell.querySelector('footer > div:first-child'); if (ftLeft) ftLeft.classList.add('rv-footer-old');

    // ---- Right sidebar ----
    const rTop = h('div', 'rv-side-top');
    const rTabs = h('div', 'rv-side-tabs'); rTabs.id = 'rv-right-tabs';
    const btn = p => document.querySelector('.right-panel-btn[data-right-panel="' + p + '"]');
    // A properties panel button joins the existing ones.
    if (!btn('properties') && btn('tags')) {
      const pb = btn('tags').cloneNode(true); pb.dataset.rightPanel = 'properties'; pb.title = 'Properties';
      pb.querySelector('.material-symbols-outlined').textContent = 'inventory_2';
      btn('tags').after(pb);
      pb.addEventListener('click', () => rvRightActivate('properties'));
    }
    const ICONS = { backlinks: 'link', outgoing: 'arrow_outward', tags: 'sell', properties: 'inventory_2', outline: 'format_list_bulleted' };
    ['backlinks', 'outgoing', 'tags', 'properties', 'outline'].forEach(p => {
      const b = btn(p); if (!b) return;
      b.className = 'right-panel-btn rv-ib'; b.querySelector('.material-symbols-outlined').textContent = ICONS[p];
      rTabs.appendChild(b);
    });
    ['search', 'bookmarks'].forEach(p => { const b = btn(p); if (b) b.classList.add('rv-gone'); });
    // Clicking the active tab keeps it open instead of closing the panel.
    rTabs.addEventListener('click', e => {
      const b = e.target.closest('.right-panel-btn');
      if (b && b.dataset.rightPanel === activeRightPanel) { e.stopPropagation(); updateRightPanel(activeRightPanel); }
    }, true);
    rTabs.addEventListener('click', e => { const b = e.target.closest('.right-panel-btn'); if (b) setTimeout(rvRightMark, 0); });
    rTop.append(rTabs, h('div', 'rv-spacer'), rvIconBtn('right_panel_close', 'Collapse sidebar', () => rvToggleSide('right')));
    const rTools = h('div', 'rv-right-tools'); rTools.id = 'rv-right-tools';
    const rBody = h('div', 'rv-side-body rv-right-body');
    const body = $('right-panel-body'); if (body) { body.className = 'rv-right-panel-body'; rBody.appendChild(body); }
    right.append(rTop, rTools, rBody);
    const oldRight = $('right-sidebar'); if (oldRight) oldRight.classList.add('rv-gone');
    const rpc = $('right-panel-content'); if (rpc) rpc.hidden = false;

    // Collapsed state persists.
    const side = JSON.parse(localStorage.getItem('rv-sides') || '{}');
    if (side.left === false) left.hidden = true;
    if (side.right === false) right.hidden = true;
    rvLeftShow('files');
    setTimeout(() => { if (!activeRightPanel) rvRightActivate('backlinks'); }, 0);
  })();

  function rvToggleSide(which) {
    const el = $(which === 'left' ? 'rv-left' : 'rv-right'); if (!el) return;
    el.hidden = !el.hidden;
    const side = JSON.parse(localStorage.getItem('rv-sides') || '{}'); side[which] = !el.hidden;
    localStorage.setItem('rv-sides', JSON.stringify(side));
    if (currentView === 'graph' && typeof drawGraph === 'function') setTimeout(drawGraph, 0);
  }
  // Existing commands/shortcuts that toggle sidebars now act on the new columns.
  toggleLeftSidebar = () => rvToggleSide('left');
  if (typeof toggleRightSidebar === 'function') toggleRightSidebar = () => rvToggleSide('right');

  function rvRightActivate(panel) {
    const b = document.querySelector('.right-panel-btn[data-right-panel="' + panel + '"]');
    if (panel === 'properties') {
      activeRightPanel = 'properties';
      updateRightPanel('properties'); rvRightMark(); return;
    }
    if (b && activeRightPanel !== panel) b.click(); else updateRightPanel(panel);
    rvRightMark();
  }
  function rvRightMark() {
    // Older panel buttons highlight themselves with these classes; clear them from every tab but the active one.
    document.querySelectorAll('#rv-right-tabs .right-panel-btn').forEach(b => {
      const on = b.dataset.rightPanel === activeRightPanel;
      b.classList.toggle('active', on);
      if (!on) b.classList.remove('bg-light-surface-variant', 'dark:bg-dark-surface-variant', 'text-light-primary');
    });
    rvRightTools();
  }

  // ---- Left sidebar panels ----
  var rvLeftTab = 'files';
  function rvLeftShow(id) {
    if (!$('rv-left')) return;
    if ($('rv-left').hidden) rvToggleSide('left');
    rvLeftTab = id;
    document.querySelectorAll('[data-left-tab]').forEach(b => b.classList.toggle('active', b.dataset.leftTab === id));
    $('sidebar').hidden = id !== 'files';
    $('rv-left-search').hidden = id !== 'search';
    $('rv-left-bookmarks').hidden = id !== 'bookmarks';
    if (id === 'search') rvRenderLeftSearch();
    if (id === 'bookmarks') rvRenderLeftBookmarks();
  }
  var rvSearchQ = '', rvSearchTimer = null;
  function rvRenderLeftSearch(focus) {
    const p = $('rv-left-search');
    if (!p.firstChild) {
      p.innerHTML = '<div class="rvs-search rv-left-search-box"><span class="material-symbols-outlined">search</span><input type="search" placeholder="Search..." autocomplete="off"></div><div class="rv-search-results"></div>';
      const inp = p.querySelector('input');
      inp.addEventListener('input', () => { rvSearchQ = inp.value; clearTimeout(rvSearchTimer); rvSearchTimer = setTimeout(rvRunLeftSearch, 180); });
    }
    const inp = p.querySelector('input'); inp.value = rvSearchQ;
    setTimeout(() => inp.focus(), 0);
    rvRunLeftSearch();
  }
  async function rvRunLeftSearch() {
    const out = document.querySelector('#rv-left-search .rv-search-results'); if (!out) return;
    const q = rvSearchQ.trim();
    if (!q) { out.innerHTML = ''; return; }
    const res = (await api('/api/search?q=' + encodeURIComponent(q)).catch(() => [])) || [];
    if (q !== rvSearchQ.trim()) return;
    out.innerHTML = '<div class="rv-result-count">' + res.length + ' result' + (res.length === 1 ? '' : 's') + '</div>' +
      res.map(r => '<button type="button" class="rv-mention" data-open="' + esc(r.path) + '"><span class="material-symbols-outlined">description</span><span>' + esc(baseName(r.path)) + '</span>' +
        (r.path.includes('/') ? '<span class="rv-dim">' + esc(r.path.split('/').slice(0, -1).join('/')) + '</span>' : '') + '</button>').join('');
    out.querySelectorAll('[data-open]').forEach(b => b.onclick = () => openFile(b.dataset.open));
  }
  async function rvRenderLeftBookmarks() {
    const p = $('rv-left-bookmarks');
    const items = flatBookmarks(await loadBookmarks(), []);
    if (!items.length) { p.innerHTML = '<p class="rv-empty-note">No bookmarks yet. Use "Bookmark..." in a note\'s ⋯ menu.</p>'; return; }
    p.innerHTML = items.map((b, i) => '<button type="button" class="rv-mention" data-i="' + i + '"><span class="material-symbols-outlined">' + (b.type === 'search' ? 'search' : 'bookmark') + '</span><span>' +
      esc(b.title || (b.type === 'search' ? b.query : baseName(b.path || ''))) + '</span></button>').join('');
    p.querySelectorAll('[data-i]').forEach(btn => btn.onclick = () => {
      const b = items[+btn.dataset.i];
      if (b.type === 'search') { rvSearchQ = b.query || ''; rvLeftShow('search'); }
      else if (b.path) openFile(b.path);
    });
  }

  // ---- Tab list dropdown ----
  function rvTabMenu(anchor) {
    const old = $('rv-tab-menu'); if (old) { old.remove(); return; }
    const m = h('div', 'rv-menu'); m.id = 'rv-tab-menu';
    tabs.forEach(t => {
      const b = h('button', 'rv-menu-item', '<span class="material-symbols-outlined">' + (t.id === activeTabId ? 'check' : '') + '</span><span>' + esc(t.title || 'New tab') + '</span>');
      b.type = 'button'; b.onclick = () => { m.remove(); activateTab(t.id); }; m.appendChild(b);
    });
    m.appendChild(h('div', 'rv-menu-sep'));
    const nb = h('button', 'rv-menu-item', '<span class="material-symbols-outlined">add</span><span>New tab</span>'); nb.type = 'button';
    nb.onclick = () => { m.remove(); addNewTab(); }; m.appendChild(nb);
    document.body.appendChild(m);
    const r = anchor.getBoundingClientRect();
    m.style.top = (r.bottom + 4) + 'px'; m.style.right = (innerWidth - r.right) + 'px';
    setTimeout(() => document.addEventListener('click', function off(e) { if (!m.contains(e.target)) m.remove(); document.removeEventListener('click', off); }), 0);
  }

  // ---- Right sidebar: toolbar + extra panels ----
  var rvBlSort = 'az', rvBlFilter = '', rvBlFilterOpen = false, rvBlContext = false;
  function rvRightTools() {
    const t = $('rv-right-tools'); if (!t) return;
    t.innerHTML = '';
    if (activeRightPanel === 'backlinks') {
      t.append(
        rvIconBtn('format_list_bulleted', 'Collapse results', () => document.querySelectorAll('#right-panel-body details.rv-mentions').forEach(d => d.open = false)),
        rvIconBtn('height', rvBlContext ? 'Show less context' : 'Show more context', () => { rvBlContext = !rvBlContext; updateRightPanel('backlinks'); rvRightTools(); }, 'rv-bl-ctx'),
        rvIconBtn('swap_vert', rvBlSort === 'az' ? 'Sort Z to A' : 'Sort A to Z', () => { rvBlSort = rvBlSort === 'az' ? 'za' : 'az'; updateRightPanel('backlinks'); rvRightTools(); }),
        rvIconBtn('search', 'Filter', () => { rvBlFilterOpen = !rvBlFilterOpen; if (!rvBlFilterOpen) rvBlFilter = ''; updateRightPanel('backlinks'); }),
      );
    } else if (activeRightPanel === 'outline') {
      t.append(rvIconBtn('unfold_less', 'Scroll to top', () => { const ta = $('editor-textarea'); if (ta) ta.scrollTop = 0; const pv = $('preview-content'); if (pv) pv.scrollTop = 0; }));
    }
    const cb = $('rv-bl-ctx'); if (cb) cb.classList.toggle('active', rvBlContext);
    t.hidden = !t.childNodes.length;
  }
  var _rvClassicPanel = updateRightPanel;
  updateRightPanel = async function (panel) {
    const body = $('right-panel-body');
    if (panel === 'properties' && body) {
      const ta = $('editor-textarea');
      const m = ta && ta.value.match(/^---\n([\s\S]*?)\n---/);
      if (!currentFile) { body.innerHTML = '<p class="rv-empty-note">No file open.</p>'; return; }
      const props = [];
      if (m) m[1].split('\n').forEach(l => { const kv = l.match(/^([\w.-]+):\s*(.*)$/); if (kv) props.push([kv[1], kv[2]]); else if (/^\s+-\s+/.test(l) && props.length) props[props.length - 1][1] += (props[props.length - 1][1] ? ', ' : '') + l.replace(/^\s+-\s+/, ''); });
      body.innerHTML = props.length
        ? '<div class="rv-props">' + props.map(([k, v]) => '<div class="rv-prop"><span class="rv-prop-k">' + esc(k) + '</span><span class="rv-prop-v">' + esc(v || '—') + '</span></div>').join('') + '</div>'
        : '<p class="rv-empty-note">No properties in this note.</p>';
      return;
    }
    const r = await _rvClassicPanel(panel);
    if (panel === 'backlinks' && body) {
      // Sorting and filtering of the linked mentions list.
      const list = body.querySelector('details.rv-mentions .rv-mention-list');
      if (list) {
        const items = Array.from(list.querySelectorAll('.rv-mention'));
        items.sort((a, b) => rvCollator.compare(a.textContent, b.textContent) * (rvBlSort === 'az' ? 1 : -1)).forEach(i => list.appendChild(i));
        items.forEach(i => { i.hidden = !!rvBlFilter && !i.textContent.toLowerCase().includes(rvBlFilter.toLowerCase()); });
      }
      // "More context": the line(s) in each linking note that mention this note.
      if (rvBlContext && list && currentFile) {
        const target = currentFile, name = baseName(target).toLowerCase(), full = target.replace(/\.md$/, '').toLowerCase();
        for (const it of Array.from(list.querySelectorAll('.rv-mention'))) {
          const src = it.dataset.blOpen; if (!src) continue;
          const c = ((await api('/api/file?path=' + encodeURIComponent(src)).catch(() => null)) || {}).content || '';
          if (currentFile !== target) return r;
          const lines = c.split('\n').filter(l => { const m = l.toLowerCase(); return m.includes('[[' + name) || m.includes('[[' + full) || m.includes('](' + encodeURIComponent(baseName(target)).toLowerCase()); }).slice(0, 3);
          if (lines.length) { const ctx = h('div', 'rv-bl-context'); ctx.textContent = lines.map(l => l.trim()).join('\n'); it.after(ctx); }
        }
      }
      if (rvBlFilterOpen && !body.querySelector('.rv-bl-filter')) {
        const box = h('div', 'rvs-search rv-bl-filter', '<span class="material-symbols-outlined">search</span>');
        const inp = h('input'); inp.type = 'search'; inp.placeholder = 'Filter...'; inp.value = rvBlFilter; box.appendChild(inp);
        inp.oninput = () => { rvBlFilter = inp.value; body.querySelectorAll('details.rv-mentions .rv-mention').forEach(i => { i.hidden = !!rvBlFilter && !i.textContent.toLowerCase().includes(rvBlFilter.toLowerCase()); }); };
        body.prepend(box); setTimeout(() => inp.focus(), 0);
      }
    }
    return r;
  };

  // ---- View header follows the active view; non-note views get a close button ----
  var RV_VIEW_TITLES = { graph: 'Graph view', canvas: 'Canvas', publish: 'Publish', sync: 'Sync' };
  var _rvClassicHeader = rvUpdateViewHeader;
  rvUpdateViewHeader = function () {
    _rvClassicHeader();
    const t = $('rv-vh-title'); if (!t) return;
    const other = RV_VIEW_TITLES[currentView];
    if (other) { t.textContent = other; t.dataset.crumb = ''; }
    $('rv-vh-mode').hidden = !!other;
    let x = $('rv-vh-close');
    if (!x) { x = rvIconBtn('close', 'Close', () => switchDesktopView('workspace'), 'rv-vh-close'); $('rv-vh-mode').before(x); }
    x.hidden = !other;
  };
  var _rvClassicSwitch = switchDesktopView;
  switchDesktopView = function (view) {
    const r = _rvClassicSwitch(view);
    const vh = $('rv-view-header'); if (vh) vh.hidden = false;
    const tb = $('tab-bar'); if (tb) tb.hidden = false;
    rvUpdateViewHeader();
    return r;
  };
  window.switchDesktopView = switchDesktopView;

  // Keep the right panel current as notes change.
  var _rvClassicOpen = openFile;
  openFile = async function (path) {
    const r = await _rvClassicOpen(path);
    if (activeRightPanel) updateRightPanel(activeRightPanel);
    if (rvLeftTab === 'files') renderSidebar(files);
    return r;
  };
  window._openFile = openFile;

  // Reading view: double-click to start editing.
  if ($('preview-content')) $('preview-content').addEventListener('dblclick', e => {
    if (e.target.closest('a,button,input')) return;
    const cur = document.querySelector('.view-mode-btn[aria-pressed="true"]');
    if (cur && cur.dataset.viewMode === 'preview') { toggleEditPreview(); setTimeout(() => { const ta = $('editor-textarea'); if (ta) ta.focus(); }, 0); }
  });

  // Inline title: the file name above the note unless the note starts with the same H1.
  var _rvClassicPreview = updatePreview;
  updatePreview = async function () {
    const r = await _rvClassicPreview.apply(this, arguments);
    const pv = $('preview-content'); if (!pv || !currentFile) return r;
    const old = $('rv-inline-title'); if (old) old.remove();
    const art = pv.querySelector('article') || pv;
    const first = art.firstElementChild, name = baseName(currentFile);
    const dup = first && first.tagName === 'H1' && first.textContent.trim().toLowerCase() === name.toLowerCase();
    if (!dup) { const t = h('div', 'rv-inline-title'); t.id = 'rv-inline-title'; t.textContent = name; art.prepend(t); }
    return r;
  };

  // ================= WIKILINKS in reading view =================
  // Turns [[target#sub|alias]] text into links. Unresolved links are dimmed; clicking one creates the note.
  function rvResolveLink(link) {
    const t = link.replace(/\.md$/, '').trim();
    return allFiles.find(f => f.replace(/\.md$/, '') === t)
      || allFiles.find(f => baseName(f).toLowerCase() === t.split('/').pop().toLowerCase()) || null;
  }
  function rvLinkify(root) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
      acceptNode: n => n.nodeValue.includes('[[') && !n.parentElement.closest('code,pre,a,textarea') ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT,
    });
    const nodes = []; while (walker.nextNode()) nodes.push(walker.currentNode);
    nodes.forEach(node => {
      const re = /(!?)\[\[([^\]|#\n]+)(#[^\]|\n]*)?(?:\|([^\]\n]+))?\]\]/g;
      const text = node.nodeValue, frag = document.createDocumentFragment();
      let last = 0, m;
      while ((m = re.exec(text))) {
        if (m[1]) continue; // embeds are handled elsewhere
        frag.appendChild(document.createTextNode(text.slice(last, m.index)));
        const a = document.createElement('a');
        const target = m[2].trim(), hit = rvResolveLink(target);
        a.className = 'rv-ilink' + (hit ? '' : ' rv-unresolved');
        a.href = '#'; a.dataset.link = target; if (hit) a.dataset.path = hit;
        a.textContent = (m[4] || (target + (m[3] || ''))).trim();
        frag.appendChild(a); last = re.lastIndex;
      }
      if (!last) return;
      frag.appendChild(document.createTextNode(text.slice(last)));
      node.replaceWith(frag);
    });
  }
  async function rvFollowLink(a, inSplit) {
    let path = a.dataset.path || rvResolveLink(a.dataset.link);
    if (!path) {
      try {
        const r = await rvJson('/api/file?path=' + encodeURIComponent(a.dataset.link.replace(/\.md$/, '') + '.md'), { method: 'POST', body: '', headers: { 'Content-Type': 'text/plain' } });
        await loadFiles(); path = r.path;
      } catch (e) { rvToast(e.message, true); return; }
    }
    if (inSplit) rvSplitOpen({ type: 'note', path }); else openFile(path);
  }
  var _rvLinkPreview = updatePreview;
  updatePreview = async function () {
    const r = await _rvLinkPreview.apply(this, arguments);
    const pv = $('preview-content'); if (pv) rvLinkify(pv);
    const mp = $('m-preview'); if (mp) rvLinkify(mp);
    return r;
  };
  if ($('m-preview')) $('m-preview').addEventListener('click', e => {
    const a = e.target.closest('a.rv-ilink'); if (!a) return;
    e.preventDefault(); e.stopPropagation();
    rvFollowLink(a, false);
  }, true);
  if ($('preview-content')) $('preview-content').addEventListener('click', e => {
    const a = e.target.closest('a.rv-ilink'); if (!a) return;
    e.preventDefault(); e.stopPropagation();
    rvFollowLink(a, e.metaKey && e.altKey);
  }, true);

  // ================= SPLIT PANE (right) =================
  var RVB_KEY = 'rv-pane-b';
  var rvB = (() => { try { return JSON.parse(localStorage.getItem(RVB_KEY) || 'null'); } catch (_) { return null; } })()
    || { open: true, width: 50, active: 'b-graph', tabs: [{ id: 'b-graph', type: 'graph', back: [], fwd: [] }, { id: 'b-new', type: 'new', back: [], fwd: [] }] };
  var rvBSeq = Date.now();
  var rvBSave = () => localStorage.setItem(RVB_KEY, JSON.stringify({ open: rvB.open, closedByUser: !!rvB.closedByUser, width: rvB.width, active: rvB.active,
    graphOpts: rvB.graphOpts,
    tabs: rvB.tabs.map(t => ({ id: t.id, type: t.type, path: t.path, mode: t.mode, back: t.back || [], fwd: t.fwd || [] })) }));
  var rvBTab = () => rvB.tabs.find(t => t.id === rvB.active);

  (function buildPaneB() {
    const center = $('rv-center'); if (!center || $('rv-pane-b')) return;
    const paneA = h('div', 'rv-pane'); paneA.id = 'rv-pane-a';
    while (center.firstChild) paneA.appendChild(center.firstChild);
    const handle = h('div', 'rv-split-handle'); handle.id = 'rv-split-handle'; handle.title = 'Drag to resize';
    const paneB = h('div', 'rv-pane rv-pane-b'); paneB.id = 'rv-pane-b';
    paneB.innerHTML =
      '<div class="rv-tabbar-b" id="rv-b-tabbar"><div class="rv-b-tabs" id="rv-b-tabs"></div></div>' +
      '<div class="rv-view-header" id="rv-b-header"><div class="rv-vh-nav" id="rv-b-nav"></div><div class="rv-vh-title" id="rv-b-title"></div><div class="rv-vh-actions" id="rv-b-actions"></div></div>' +
      '<div class="rv-b-body" id="rv-b-body"></div>';
    center.classList.add('rv-center-split');
    center.append(paneA, handle, paneB);

    const tabbar = paneB.querySelector('#rv-b-tabbar');
    tabbar.append(rvIconBtn('add', 'New tab', () => rvSplitOpen({ type: 'new' })), h('div', 'rv-spacer'),
      rvIconBtn('expand_more', 'Show open tabs', e => { e.stopPropagation(); rvBTabMenu(e.currentTarget); }));
    paneB.querySelector('#rv-b-nav').append(
      rvIconBtn('arrow_back', 'Navigate back', () => rvBStep(-1), 'rv-b-back'),
      rvIconBtn('arrow_forward', 'Navigate forward', () => rvBStep(1), 'rv-b-fwd'));
    paneB.querySelector('#rv-b-actions').append(
      rvIconBtn('edit_note', 'Switch mode', () => { const t = rvBTab(); if (t && t.type === 'note') { t.mode = t.mode === 'edit' ? 'read' : 'edit'; rvBSave(); rvBRender(); } }, 'rv-b-mode'),
      rvIconBtn('more_horiz', 'More options', e => { e.stopPropagation(); rvBMenu(e.currentTarget); }));

    // Drag the divider to resize; width is a percentage of the centre column.
    handle.addEventListener('mousedown', e => {
      e.preventDefault(); document.body.classList.add('rv-resizing');
      const rect = center.getBoundingClientRect();
      const down = center.classList.contains('rv-split-down');
      document.body.classList.toggle('rv-resizing-v', down);
      const move = ev => { rvB.width = Math.min(80, Math.max(20, down ? (rect.bottom - ev.clientY) / rect.height * 100 : (rect.right - ev.clientX) / rect.width * 100)); paneB.style.flexBasis = rvB.width + '%'; };
      const up = () => { document.removeEventListener('mousemove', move); document.removeEventListener('mouseup', up); document.body.classList.remove('rv-resizing', 'rv-resizing-v'); rvBSave(); if (rvBTab() && rvBTab().type === 'graph') rvBGraphResize(); if (currentView === 'graph') drawGraph(); };
      document.addEventListener('mousemove', move); document.addEventListener('mouseup', up);
    });
    handle.addEventListener('dblclick', () => { rvB.width = 50; paneB.style.flexBasis = '50%'; rvBSave(); });
  })();

  function rvSplitOpen(spec) {
    // Re-use an existing tab for the same note/graph instead of duplicating it.
    let t = rvB.tabs.find(x => x.type === spec.type && ((spec.type !== 'note' && spec.type !== 'base') || x.path === spec.path) && spec.type !== 'new');
    const cur = rvBTab();
    if (!t && cur && cur.type === 'new') { Object.assign(cur, spec, { mode: spec.mode || 'read' }); t = cur; }
    if (!t) { t = Object.assign({ id: 'b' + (rvBSeq++), mode: 'read', back: [], fwd: [] }, spec); rvB.tabs.push(t); }
    rvB.active = t.id; rvB.open = true; rvBSave(); rvBRender();
  }
  function rvSplitClose() { rvB.open = false; rvB.closedByUser = true; rvB.tabs = []; rvB.active = null; rvBSave(); rvBRender(); }
  function rvBCloseTab(id) {
    const i = rvB.tabs.findIndex(t => t.id === id); if (i < 0) return;
    rvB.tabs.splice(i, 1);
    if (!rvB.tabs.length) { rvSplitClose(); return; }
    if (rvB.active === id) rvB.active = (rvB.tabs[i] || rvB.tabs[i - 1]).id;
    rvBSave(); rvBRender();
  }
  function rvBNavigate(path) {
    const t = rvBTab(); if (!t) return;
    if (t.type === 'note' && t.path && t.path !== path) { (t.back = t.back || []).push(t.path); t.fwd = []; }
    Object.assign(t, { type: 'note', path }); rvBSave(); rvBRender();
  }
  function rvBStep(dir) {
    const t = rvBTab(); if (!t || t.type !== 'note') return;
    const from = dir < 0 ? (t.back || []) : (t.fwd || []), to = dir < 0 ? (t.fwd = t.fwd || []) : (t.back = t.back || []);
    const p = from.pop(); if (!p) return;
    to.push(t.path); t.path = p; rvBSave(); rvBRender();
  }

  var RVB_TITLES = { graph: 'Graph view', new: 'New tab' };
  function rvBTitle(t) { return t.type === 'note' ? baseName(t.path || '') : t.type === 'base' ? baseName(t.path || '').replace(/\.base$/, '') : RVB_TITLES[t.type] || ''; }
  function rvBRender() {
    const pane = $('rv-pane-b'), handle = $('rv-split-handle'); if (!pane) return;
    pane.hidden = handle.hidden = !rvB.open;
    pane.style.flexBasis = rvB.width + '%';
    rvBStopGraph();
    if (!rvB.open) { if (currentView === 'graph') setTimeout(drawGraph, 0); return; }
    const tabsEl = $('rv-b-tabs'); tabsEl.innerHTML = '';
    rvB.tabs.forEach(t => {
      const el = h('div', 'rv-b-tab' + (t.id === rvB.active ? ' active' : ''));
      el.innerHTML = (t.type === 'graph' ? '<span class="material-symbols-outlined rv-tab-ic">hub</span>' : t.type === 'base' ? '<span class="material-symbols-outlined rv-tab-ic">table_view</span>' : '') + '<span class="rv-b-tab-title">' + esc(rvBTitle(t)) + '</span>' +
        '<button type="button" class="rv-b-tab-x" title="Close"><span class="material-symbols-outlined">close</span></button>';
      el.onclick = e => { if (e.target.closest('.rv-b-tab-x')) { rvBCloseTab(t.id); return; } rvB.active = t.id; rvBSave(); rvBRender(); };
      el.onauxclick = e => { if (e.button === 1) rvBCloseTab(t.id); };
      tabsEl.appendChild(el);
    });
    const t = rvBTab() || rvB.tabs[0]; if (!t) return;
    rvB.active = t.id;
    $('rv-b-title').textContent = rvBTitle(t);
    $('rv-b-title').dataset.crumb = t.type === 'note' && t.path.includes('/') ? t.path.split('/').slice(0, -1).join(' / ') + ' / ' : '';
    $('rv-b-back').disabled = !(t.back || []).length; $('rv-b-fwd').disabled = !(t.fwd || []).length;
    $('rv-b-mode').hidden = t.type !== 'note';
    $('rv-b-mode').querySelector('span').textContent = t.mode === 'edit' ? 'chrome_reader_mode' : 'edit_note';
    $('rv-b-mode').title = t.mode === 'edit' ? 'Switch to reading view' : 'Switch to editing view';
    const body = $('rv-b-body'); body.innerHTML = '';
    if (t.type === 'note') rvBNote(t, body);
    else if (t.type === 'graph') rvBGraph(body);
    else if (t.type === 'base') rvBBase(t, body);
    else rvBNewTab(body);
    if (currentView === 'graph') setTimeout(drawGraph, 0);
  }

  async function rvBNote(t, body) {
    if (!allFiles.includes(t.path)) { body.innerHTML = '<p class="rv-empty-note rv-b-pad">This note no longer exists.</p>'; return; }
    if (t.mode === 'edit') {
      const ta = h('textarea', 'rv-b-editor'); ta.spellcheck = !!viewPrefs.spellcheck; body.appendChild(ta);
      try { ta.value = (await rvJson('/api/file?path=' + encodeURIComponent(t.path))).content; } catch (e) { ta.value = ''; rvToast(e.message, true); }
      let timer = null;
      ta.addEventListener('input', () => { clearTimeout(timer); timer = setTimeout(() => rvBWrite(t.path, ta.value), 600); });
      ta.addEventListener('blur', () => { clearTimeout(timer); rvBWrite(t.path, ta.value); });
      ta.addEventListener('keydown', e => { if ((e.metaKey || e.ctrlKey) && e.key === 's') { e.preventDefault(); e.stopPropagation(); clearTimeout(timer); rvBWrite(t.path, ta.value); } });
      ta.focus();
      return;
    }
    const art = h('div', 'prose-vault rv-b-read');
    body.appendChild(art);
    try {
      let html = (await api('/api/preview?path=' + encodeURIComponent(t.path))).html || '';
      html = html.replace(/src="([^"]+\.(png|jpg|jpeg|gif|svg|webp))"/gi, 'src="/vault/$1"')
        .replace(/\[ \]/g, '<input type="checkbox" disabled>').replace(/\[x\]/g, '<input type="checkbox" checked disabled>');
      art.innerHTML = html;
      const first = art.firstElementChild, name = baseName(t.path);
      if (!(first && first.tagName === 'H1' && first.textContent.trim().toLowerCase() === name.toLowerCase())) art.prepend(Object.assign(h('div', 'rv-inline-title'), { textContent: name }));
      rvLinkify(art);
    } catch (e) { art.innerHTML = '<p class="rv-empty-note">' + esc(e.message) + '</p>'; }
    art.addEventListener('click', e => {
      const a = e.target.closest('a.rv-ilink'); if (!a) return;
      e.preventDefault();
      if (e.metaKey || e.ctrlKey) rvFollowLink(a, false);
      else { const p = a.dataset.path || rvResolveLink(a.dataset.link); if (p) rvBNavigate(p); else rvFollowLink(a, true); }
    });
    art.addEventListener('dblclick', e => { if (!e.target.closest('a,input')) { t.mode = 'edit'; rvBSave(); rvBRender(); } });
  }
  async function rvBWrite(path, content) {
    try {
      await fetch('/api/file?path=' + encodeURIComponent(path), { method: 'PUT', body: content, headers: { 'Content-Type': 'text/plain' } });
      // Keep the left pane in step when it shows the same note.
      if (currentFile === path) {
        if (!dirty) { const ta = $('editor-textarea'); if (ta.value !== content) { ta.value = content; updatePreview(); } }
        else rvToast('This note was also changed in the left pane; the last save wins.', true);
      }
    } catch (e) { rvToast(e.message, true); }
  }
  // Left-pane saves refresh the split pane when it shows the same note in reading view.
  var _rvBSave = saveFile;
  saveFile = async function () {
    const r = await _rvBSave.apply(this, arguments);
    const t = rvBTab(); if (rvB.open && t && t.type === 'note' && t.path === currentFile && t.mode !== 'edit') rvBRender();
    return r;
  };
  window.saveFile = saveFile;

  function rvBNewTab(body) {
    body.innerHTML = '<div class="rv-b-newtab"></div>';
    const box = body.firstChild;
    [['description', 'Open a note', async () => { const p = await rvPick('Open in split pane', allFiles.map(f => ({ label: baseName(f), sub: f.includes('/') ? f.split('/').slice(0, -1).join('/') : '', value: f }))); if (p) rvSplitOpen({ type: 'note', path: p }); }],
     ['hub', 'Graph view', () => { const t = rvBTab(); Object.assign(t, { type: 'graph' }); rvBSave(); rvBRender(); }],
     ['close', 'Close pane', rvSplitClose]].forEach(([icon, label, fn]) => {
      const b = h('button', 'rv-b-newtab-btn', '<span class="material-symbols-outlined">' + icon + '</span><span>' + label + '</span>'); b.type = 'button'; b.onclick = fn; box.appendChild(b);
    });
  }

  function rvBTabMenu(anchor) {
    const old = $('rv-tab-menu'); if (old) { old.remove(); return; }
    const m = h('div', 'rv-menu'); m.id = 'rv-tab-menu';
    rvB.tabs.forEach(t => {
      const b = h('button', 'rv-menu-item', '<span class="material-symbols-outlined">' + (t.id === rvB.active ? 'check' : '') + '</span><span>' + esc(rvBTitle(t)) + '</span>');
      b.type = 'button'; b.onclick = () => { m.remove(); rvB.active = t.id; rvBSave(); rvBRender(); }; m.appendChild(b);
    });
    document.body.appendChild(m);
    const r = anchor.getBoundingClientRect(); m.style.top = (r.bottom + 4) + 'px'; m.style.right = (innerWidth - r.right) + 'px';
    setTimeout(() => document.addEventListener('click', function off(e) { if (!m.contains(e.target)) m.remove(); document.removeEventListener('click', off); }), 0);
  }
  function rvBMenu(anchor) {
    const old = $('rv-vh-menu'); if (old) { old.remove(); return; }
    const t = rvBTab();
    const m = h('div', 'rv-menu'); m.id = 'rv-vh-menu';
    const item = (icon, label, fn) => { const b = h('button', 'rv-menu-item', '<span class="material-symbols-outlined">' + icon + '</span><span>' + label + '</span>'); b.type = 'button'; b.onclick = () => { m.remove(); fn(); }; m.appendChild(b); };
    if (t && t.type === 'note') {
      item('west', 'Open in left pane', () => openFile(t.path));
      item('link', 'Copy path', () => copyText(t.path, 'Path'));
      m.appendChild(h('div', 'rv-menu-sep'));
    }
    item('close', 'Close tab', () => rvBCloseTab(rvB.active));
    item('close_fullscreen', 'Close split pane', rvSplitClose);
    document.body.appendChild(m);
    const r = anchor.getBoundingClientRect(); m.style.top = (r.bottom + 4) + 'px'; m.style.right = (innerWidth - r.right) + 'px';
    setTimeout(() => document.addEventListener('click', function off(e) { if (!m.contains(e.target)) m.remove(); document.removeEventListener('click', off); }), 0);
  }

  // ---- Compact force-directed graph for the split pane ----
  var rvBG = null;
  function rvBStopGraph() { if (rvBG) { cancelAnimationFrame(rvBG.raf); if (rvBG.ro) rvBG.ro.disconnect(); if (rvBG.off) rvBG.off(); rvBG = null; } }
  function rvBGraphResize() { if (rvBG) rvBG.resize(); }
  async function rvBGraph(body) {
    const wrap = h('div', 'rv-b-graph'); body.appendChild(wrap);
    const canvas = h('canvas'); wrap.appendChild(canvas);
    // Graph options persist with the pane: filter, orphans, sizes and forces.
    const o = rvB.graphOpts = Object.assign({ filter: '', orphans: true, nodeSize: 1, linkDist: 90, repel: 300, labels: 0.55 }, rvB.graphOpts || {});
    const ctrls = h('div', 'rv-g-ctrls');
    const gear = rvIconBtn('settings', 'Open graph settings', () => { panel.hidden = !panel.hidden; gear.classList.toggle('active', !panel.hidden); });
    const wand = rvIconBtn('auto_fix_high', 'Animate', () => { nodes.forEach(n => { n.x = (Math.random() - .5) * 40; n.y = (Math.random() - .5) * 40; n.vx = n.vy = 0; }); g.alpha = 1; });
    ctrls.append(gear, wand); wrap.appendChild(ctrls);
    const panel = h('div', 'rv-g-panel'); panel.hidden = true; wrap.appendChild(panel);
    const slider = (label, key, min, max, stepv) => {
      const row = h('label', 'rv-g-row', '<span>' + label + '</span>');
      const r = h('input'); r.type = 'range'; r.min = min; r.max = max; r.step = stepv; r.value = o[key];
      r.oninput = () => { o[key] = +r.value; rvBSave(); g.alpha = Math.max(g.alpha, .5); };
      row.appendChild(r); panel.appendChild(row);
    };
    panel.appendChild(h('div', 'rv-g-head', 'Filters'));
    const fbox = h('div', 'rvs-search', '<span class="material-symbols-outlined">search</span>');
    const fin = h('input'); fin.type = 'search'; fin.placeholder = 'Search files...'; fin.value = o.filter; fbox.appendChild(fin); panel.appendChild(fbox);
    fin.oninput = () => { o.filter = fin.value; rvBSave(); };
    const orow = h('label', 'rv-g-row', '<span>Orphans</span>'); const ot = h('button', 'rvs-toggle' + (o.orphans ? ' on' : '')); ot.type = 'button';
    ot.onclick = e => { e.preventDefault(); o.orphans = !o.orphans; ot.classList.toggle('on', o.orphans); rvBSave(); };
    orow.appendChild(ot); panel.appendChild(orow);
    panel.appendChild(h('div', 'rv-g-head', 'Display'));
    slider('Text fade threshold', 'labels', 0.2, 1.5, 0.05);
    slider('Node size', 'nodeSize', 0.5, 3, 0.1);
    panel.appendChild(h('div', 'rv-g-head', 'Forces'));
    slider('Repel force', 'repel', 50, 1200, 10);
    slider('Link distance', 'linkDist', 30, 250, 5);

    let data; try { data = await rvJson('/api/graph'); } catch (e) { wrap.insertAdjacentHTML('beforeend', '<p class="rv-empty-note rv-b-pad">' + esc(e.message) + '</p>'); return; }
    if (!wrap.isConnected) return;
    const nodes = (data.nodes || []).map((n, i, arr) => {
      const id = n.id || n.path || n, a = i / Math.max(1, arr.length) * Math.PI * 2;
      return { id, label: n.label || baseName(String(id)), x: Math.cos(a) * 120, y: Math.sin(a) * 120, vx: 0, vy: 0, deg: 0 };
    });
    const byId = new Map(nodes.map(n => [n.id, n]));
    const edges = (data.edges || []).map(e => [byId.get(e.source), byId.get(e.target)]).filter(e => e[0] && e[1]);
    edges.forEach(([a, b]) => { a.deg++; b.deg++; });
    const g = rvBG = { raf: 0, scale: 1, ox: 0, oy: 0, w: 0, h: 0, hover: null, alpha: 1, drag: null };
    g.resize = () => {
      const r = wrap.getBoundingClientRect(), dpr = devicePixelRatio || 1;
      g.w = r.width; g.h = r.height; canvas.width = r.width * dpr; canvas.height = r.height * dpr;
      canvas.style.width = r.width + 'px'; canvas.style.height = r.height + 'px';
      canvas.getContext('2d').setTransform(dpr, 0, 0, dpr, 0, 0); g.alpha = Math.max(g.alpha, .3);
    };
    g.ro = new ResizeObserver(g.resize); g.ro.observe(wrap); g.resize();
    const visible = n => (o.orphans || n.deg > 0);
    const matches = n => !o.filter || n.label.toLowerCase().includes(o.filter.toLowerCase()) || String(n.id).toLowerCase().includes(o.filter.toLowerCase());
    const radius = n => (4 + Math.min(n.deg, 8) * 0.6) * o.nodeSize;
    const toWorld = (cx, cy) => [(cx - g.w / 2 - g.ox) / g.scale, (cy - g.h / 2 - g.oy) / g.scale];
    const hit = (cx, cy) => { const [x, y] = toWorld(cx, cy); return nodes.find(n => visible(n) && (n.x - x) ** 2 + (n.y - y) ** 2 < (radius(n) + 6) ** 2); };
    const step = () => {
      if (g.alpha > 0.01) {
        const vis = nodes.filter(visible);
        for (let i = 0; i < vis.length; i++) for (let j = i + 1; j < vis.length; j++) {
          const a = vis[i], b = vis[j]; const dx = a.x - b.x, dy = a.y - b.y, d2 = dx * dx + dy * dy || .01;
          const f = o.repel / d2; a.vx += dx * f; a.vy += dy * f; b.vx -= dx * f; b.vy -= dy * f;
        }
        edges.forEach(([a, b]) => { if (!visible(a) || !visible(b)) return; const dx = b.x - a.x, dy = b.y - a.y, d = Math.sqrt(dx * dx + dy * dy) || 1, f = (d - o.linkDist) * 0.02; a.vx += dx / d * f; a.vy += dy / d * f; b.vx -= dx / d * f; b.vy -= dy / d * f; });
        vis.forEach(n => { if (n === g.drag) return; n.vx -= n.x * 0.03; n.vy -= n.y * 0.03; n.x += n.vx * g.alpha; n.y += n.vy * g.alpha; n.vx *= 0.6; n.vy *= 0.6; });
        g.alpha *= 0.985;
      }
      draw(); g.raf = requestAnimationFrame(step);
    };
    const draw = () => {
      const ctx = canvas.getContext('2d'), dark = document.documentElement.classList.contains('dark');
      const accent = getComputedStyle($('desktop-shell')).getPropertyValue('--rv-accent').trim() || '#7b0015';
      ctx.clearRect(0, 0, g.w, g.h);
      ctx.save(); ctx.translate(g.w / 2 + g.ox, g.h / 2 + g.oy); ctx.scale(g.scale, g.scale);
      const focus = g.hover || (currentFile && byId.get(currentFile));
      const near = new Set(); if (focus) { near.add(focus); edges.forEach(([a, b]) => { if (a === focus) near.add(b); if (b === focus) near.add(a); }); }
      ctx.lineWidth = 1 / g.scale;
      edges.forEach(([a, b]) => {
        if (!visible(a) || !visible(b)) return;
        const on = focus && (a === focus || b === focus);
        ctx.globalAlpha = (o.filter && !(matches(a) || matches(b))) ? .15 : 1;
        ctx.strokeStyle = on ? accent : (dark ? 'rgba(255,255,255,.16)' : 'rgba(0,0,0,.14)');
        ctx.beginPath(); ctx.moveTo(a.x, a.y); ctx.lineTo(b.x, b.y); ctx.stroke();
      });
      nodes.forEach(n => {
        if (!visible(n)) return;
        const r = radius(n), dim = (focus && !near.has(n)) || (o.filter && !matches(n));
        ctx.globalAlpha = dim ? .25 : 1;
        ctx.fillStyle = n === focus ? accent : (dark ? '#b3b3b3' : '#8a8a8a');
        ctx.beginPath(); ctx.arc(n.x, n.y, r, 0, Math.PI * 2); ctx.fill();
        if (g.scale > o.labels || n === focus) {
          ctx.fillStyle = dark ? '#dadada' : '#333'; ctx.font = (11 / Math.max(g.scale, .8)) + 'px -apple-system,BlinkMacSystemFont,sans-serif'; ctx.textAlign = 'center';
          ctx.fillText(n.label, n.x, n.y + r + 13 / Math.max(g.scale, .8));
        }
      });
      ctx.restore(); ctx.globalAlpha = 1;
    };
    let pan = null, moved = false;
    canvas.addEventListener('mousedown', e => {
      const r = canvas.getBoundingClientRect(), n = hit(e.clientX - r.left, e.clientY - r.top); moved = false;
      if (n) { g.drag = n; g.alpha = Math.max(g.alpha, .5); } else pan = [e.clientX - g.ox, e.clientY - g.oy];
    });
    const onMove = e => {
      if (rvBG !== g) return;
      const r = canvas.getBoundingClientRect();
      if (g.drag) { const [x, y] = toWorld(e.clientX - r.left, e.clientY - r.top); g.drag.x = x; g.drag.y = y; g.drag.vx = g.drag.vy = 0; moved = true; g.alpha = Math.max(g.alpha, .3); }
      else if (pan) { g.ox = e.clientX - pan[0]; g.oy = e.clientY - pan[1]; moved = true; }
      else if (e.target === canvas) { g.hover = hit(e.clientX - r.left, e.clientY - r.top) || null; canvas.style.cursor = g.hover ? 'pointer' : 'grab'; }
    };
    const onUp = () => {
      if (rvBG !== g) return;
      if (g.drag && !moved && /\.md$/.test(g.drag.id) && allFiles.includes(g.drag.id)) openFile(g.drag.id);
      g.drag = null; pan = null;
    };
    window.addEventListener('mousemove', onMove); window.addEventListener('mouseup', onUp);
    g.off = () => { window.removeEventListener('mousemove', onMove); window.removeEventListener('mouseup', onUp); };
    canvas.addEventListener('wheel', e => {
      e.preventDefault();
      const r = canvas.getBoundingClientRect(), cx = e.clientX - r.left, cy = e.clientY - r.top, [wx, wy] = toWorld(cx, cy);
      g.scale = Math.min(4, Math.max(.2, g.scale * (e.deltaY < 0 ? 1.1 : 1 / 1.1)));
      g.ox = cx - g.w / 2 - wx * g.scale; g.oy = cy - g.h / 2 - wy * g.scale;
    }, { passive: false });
    step();
  }

  // ---- Entry points ----
  // ⌘⌥-click a note in the file list to open it in the split pane.
  if ($('sidebar')) $('sidebar').addEventListener('click', e => {
    const f = e.target.closest('.sidebar-file'); if (!f || !(e.metaKey && e.altKey)) return;
    e.preventDefault(); e.stopPropagation(); rvSplitOpen(/\.base$/i.test(f.dataset.file) ? { type: 'base', path: f.dataset.file } : { type: 'note', path: f.dataset.file });
  }, true);
  cmdCommands.push(
    { id: 'split-right', label: 'Split right', icon: 'vertical_split', hotkey: '', action: () => { if (currentFile) rvSplitOpen({ type: 'note', path: currentFile }); else rvSplitOpen({ type: 'new' }); } },
    { id: 'graph-in-split', label: 'Graph view: Open in split pane', icon: 'hub', hotkey: '', action: () => rvSplitOpen({ type: 'graph' }) },
    { id: 'close-split', label: 'Close split pane', icon: 'close_fullscreen', hotkey: '', action: rvSplitClose },
  );
  // "Split right" in the note's ⋯ menu.
  var _rvBVhMenu = rvVhMenu;
  rvVhMenu = function (anchor) {
    _rvBVhMenu(anchor);
    const m = $('rv-vh-menu'); if (!m) return;
    const b = h('button', 'rv-menu-item', '<span class="material-symbols-outlined">vertical_split</span><span>Split right</span>'); b.type = 'button';
    b.onclick = () => { m.remove(); if (currentFile) rvSplitOpen({ type: 'note', path: currentFile }); };
    m.prepend(b);
  };
  // Refresh notes after the file list changes (renames, deletes).
  var _rvBLoad = loadFiles;
  loadFiles = async function () {
    const r = await _rvBLoad.apply(this, arguments);
    if (rvB.open) {
      const n = rvB.tabs.length;
      rvB.tabs = rvB.tabs.filter(t => t.type !== 'note' || allFiles.includes(t.path));
      if (rvB.tabs.length !== n) { if (!rvB.tabs.length) rvB.open = false; rvBSave(); rvBRender(); }
    }
    return r;
  };
  setTimeout(() => { if (rvB.open) { rvB.tabs = rvB.tabs.filter(t => t.type !== 'note' || allFiles.includes(t.path)); if (!rvB.tabs.length) rvB.open = false; } rvBRender(); }, 600);


  // ---------- Auto-reveal: open the current note's folders and scroll it into view ----------
  function rvRevealCurrent() {
    if (!currentFile) { renderSidebar(files); return; }
    const parts = currentFile.split('/'); parts.pop();
    parts.forEach((_, i) => { delete folderState[parts.slice(0, i + 1).join('/')]; });
    renderSidebar(files);
    const el = Array.from(document.querySelectorAll('#sidebar .sidebar-file')).find(b => b.dataset.file === currentFile);
    if (el) el.scrollIntoView({ block: 'nearest' });
  }
  var _rvRevealOpen = openFile;
  openFile = async function (path) { const r = await _rvRevealOpen(path); if (rvSettings.autoReveal) rvRevealCurrent(); return r; };
  window._openFile = openFile;

  // ================= LIVE PREVIEW EDITOR (CodeMirror 6 bundle) =================
  // The hidden #editor-textarea stays the document model every other feature reads and writes;
  // CodeMirror is the visible editor. Changes flow both ways:
  //   CodeMirror edit  -> textarea.value + selection, then an 'input' event (dirty flag, preview, status)
  //   textarea.value = / setSelectionRange / focus / setRangeText from app code -> CodeMirror
  // var, not let: focus handlers can run during startup, before this line is reached.
  var rvLive = null;
  var rvBEditor = null;
  function rvLiveFocused() { return !!(rvLive && rvLive.hasFocus()); }
  function rvLiveOptions() {
    return {
      live: rvSettings.editingMode !== 'source', lineNumbers: !!rvSettings.lineNumbers,
      closeBrackets: !!rvSettings.autoPairBrackets, wrapMarkdown: !!rvSettings.autoPairMarkdown,
      spellcheck: !!viewPrefs.spellcheck, rtl: !!rvSettings.rtl, tabSize: rvSettings.tabSize || 4, indentTabs: !!rvSettings.indentTabs,
    };
  }
  function rvOpenLinkTarget(target, inSplit) {
    const name = target.replace(/#.*$/, '');
    const a = document.createElement('a'); a.dataset.link = name;
    const p = rvResolveLink(name); if (p) a.dataset.path = p;
    rvFollowLink(a, inSplit);
  }
  // Attachments (images etc.), for ![[embeds]] and relative image paths.
  var rvAssets = [];
  async function rvLoadAssets() {
    try { rvAssets = await rvJson('/api/assets'); } catch (_) { rvAssets = []; }
    if (rvLive) rvLive.refresh();
    if (rvBEditor) rvBEditor.refresh();
  }
  var rvVaultUrl = p => '/vault/' + p.split('/').map(encodeURIComponent).join('/');
  function rvResolveAsset(url, embed) {
    if (/^(https?:|data:image\/)/i.test(url)) return url;
    if (/^[a-z][\w+.-]*:/i.test(url)) return null;
    let name = url; try { name = decodeURIComponent(url); } catch (_) {}
    name = name.replace(/^\.?\//, '').replace(/[?#].*$/, '');
    if (!embed && currentFile && currentFile.includes('/')) {
      const rel = currentFile.split('/').slice(0, -1).concat(name.split('/')).reduce((a, x) => (x === '..' ? a.pop() : x !== '.' && a.push(x), a), []).join('/');
      if (rvAssets.includes(rel)) return rvVaultUrl(rel);
    }
    if (rvAssets.includes(name)) return rvVaultUrl(name);
    const lower = name.toLowerCase();
    const hit = rvAssets.find(a => a.toLowerCase() === lower) || rvAssets.find(a => a.toLowerCase().endsWith('/' + lower));
    if (hit) return rvVaultUrl(hit);
    return embed ? null : rvVaultUrl(name);
  }
  function rvCommonEditorOpts() {
    return Object.assign(rvLiveOptions(), {
      resolveAsset: rvResolveAsset,
      renderEmbed: (t, sec) => rvEmbedHtml(t, sec, 0),
      codeBlockLangs: ['base'],
      slashCommands: () => rvSlashCommands(),
      renderCodeBlock: (lang, code, box) => { if (lang === 'base' && window.rvRenderBaseBlock) window.rvRenderBaseBlock(box, code); },
      placeholder: 'Start writing...',
      resolveLink: t => !!rvResolveLink(t),
      listNotes: () => allFiles.map(f => ({ label: allFiles.filter(x => baseName(x) === baseName(f)).length > 1 ? f.replace(/\.md$/, '') : baseName(f), detail: f.includes('/') ? f.split('/').slice(0, -1).join('/') : '' })),
      openLink: (target, e) => rvOpenLinkTarget(target, e.metaKey && e.altKey),
      openUrl: url => {
        if (/^(https?|mailto|ftp):/i.test(url)) { window.open(url, '_blank', 'noopener'); return; }
        if (/^[a-z][\w+.-]*:/i.test(url)) { rvToast('Blocked link: ' + url, true); return; }
        const p = rvResolveLink(decodeURIComponent(url).replace(/#.*$/, '').replace(/\.md$/, ''));
        if (p) openFile(p); else rvToast('Note not found: ' + url, true);
      },
      pasteHtml: html => rvSettings.pasteHtml ? rvHtmlToMd(html) : null,
      wheelZoom: dir => { if (!rvSettings.quickFontAdjust) return false; fontStep(dir); },
    });
  }

  (function initLivePreview() {
    const ta = $('editor-textarea'), pane = $('pane-editor');
    if (!window.RVEditor || !ta || !pane) return; // bundle missing: keep the plain textarea
    const holder = ta.parentElement; holder.id = 'rv-ta-holder';
    const mount = h('div', 'rv-cm-mount'); mount.id = 'rv-cm-mount';
    const title = h('div', 'rv-cm-title'); title.id = 'rv-cm-title'; title.title = 'Click to rename';
    title.addEventListener('click', () => { if (currentFile) renameCurrent(); });
    const host = h('div', 'rv-cm-host');
    mount.append(title, host);
    holder.after(mount);
    pane.classList.add('rv-live-on');

    const proto = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value');
    const protoSel = HTMLTextAreaElement.prototype.setSelectionRange;
    const protoRange = HTMLTextAreaElement.prototype.setRangeText;
    let fromEditor = false;
    try {
      rvLive = RVEditor.create(host, Object.assign(rvCommonEditorOpts(), {
        doc: ta.value,
        onChange: doc => { fromEditor = true; proto.set.call(ta, doc); fromEditor = false; ta.dispatchEvent(new Event('input', { bubbles: true })); },
        onSelection: (a, b) => { fromEditor = true; protoSel.call(ta, a, b); fromEditor = false; },
        onBlur: () => ta.dispatchEvent(new Event('blur')),
      }));
    } catch (e) {
      console.error('Live Preview editor failed to start; using the plain editor.', e);
      mount.remove(); pane.classList.remove('rv-live-on'); rvLive = null; return;
    }
    Object.defineProperty(ta, 'value', {
      configurable: true,
      get() { return proto.get.call(ta); },
      set(v) { proto.set.call(ta, v); if (!fromEditor) rvLive.setDoc(String(v)); },
    });
    ta.setSelectionRange = function (a, b, dir) { protoSel.call(ta, a, b, dir); if (!fromEditor) rvLive.setSelection(a, b === undefined ? a : b); };
    ta.setRangeText = function (text, s, e) {
      const st = s === undefined ? ta.selectionStart : s, en = e === undefined ? ta.selectionEnd : e;
      rvLive.replace(st, en, text, st + text.length);
    };
    ta.focus = () => rvLive.focus();
    rvUpdateCmTitle();
  })();

  function rvUpdateCmTitle() {
    const t = $('rv-cm-title'); if (!t) return;
    t.textContent = currentFile ? baseName(currentFile) : '';
    t.hidden = !currentFile || !rvSettings.inlineTitle;
  }

  // Editor commands go straight to CodeMirror (undoable, same as typing).
  var _rvLiveReplace = edReplace;
  edReplace = function (start, end, text, selStart, selEnd) {
    if (!rvLive) return _rvLiveReplace(start, end, text, selStart, selEnd);
    rvLive.replace(start, end, text, selStart, selEnd);
    rvLive.focus();
  };
  var _rvLiveApply = rvApplySettings;
  rvApplySettings = function () {
    _rvLiveApply();
    if (rvLive) rvLive.configure(rvLiveOptions());
    if (rvBEditor) rvBEditor.configure(rvLiveOptions());
    rvUpdateCmTitle();
  };
  var _rvLiveView = applyViewPrefs;
  applyViewPrefs = function () {
    _rvLiveView();
    const shell = $('desktop-shell');
    if (shell) { shell.style.setProperty('--rv-editor-size', viewPrefs.fontSize + 'px'); shell.classList.toggle('rv-readable', !!viewPrefs.readable); }
    if (rvLive) rvLive.configure(rvLiveOptions());
  };
  applyViewPrefs();
  // "Default editing mode" now switches Live Preview / Source inside the editor.
  rvApplyMode = function () { const b = document.querySelector('[data-view-mode="editor"]'); if (b) b.click(); };
  var _rvLiveOpen = openFile;
  openFile = async function (path) {
    const r = await _rvLiveOpen(path);
    rvUpdateCmTitle();
    if (rvLive) { rvLive.refresh(); const m = $('rv-cm-mount'); if (m) m.scrollTop = 0; }
    return r;
  };
  window._openFile = openFile;
  // Link styling depends on which notes exist.
  var _rvLiveLoad = loadFiles;
  loadFiles = async function () { const r = await _rvLiveLoad.apply(this, arguments); rvLoadAssets(); return r; };
  rvLoadAssets();
  cmdCommands.push({ id: 'toggle-source-mode', label: 'Toggle Live Preview/Source mode', icon: 'code', hotkey: '', action: () => rvSet('editingMode', rvSettings.editingMode === 'source' ? 'live' : 'source') });

  // Split pane editing uses the same editor.
  var _rvLiveBNote = rvBNote;
  rvBNote = async function (t, body) {
    if (!window.RVEditor || t.mode !== 'edit' || !allFiles.includes(t.path)) return _rvLiveBNote(t, body);
    const mount = h('div', 'rv-cm-mount rv-b-cm');
    const title = h('div', 'rv-cm-title'); title.textContent = baseName(t.path); title.hidden = !rvSettings.inlineTitle;
    const host = h('div', 'rv-cm-host'); mount.append(title, host); body.appendChild(mount);
    let content = '';
    try { content = (await rvJson('/api/file?path=' + encodeURIComponent(t.path))).content; } catch (e) { rvToast(e.message, true); }
    if (!mount.isConnected) return;
    let timer = null;
    // Each editor saves only to its own note, and only when it has unsaved changes.
    const editor = RVEditor.create(host, Object.assign(rvCommonEditorOpts(), {
      doc: content,
      openLink: (target, e) => { const p = rvResolveLink(target.replace(/#.*$/, '')); if (p && !(e.metaKey || e.ctrlKey)) rvBNavigate(p); else rvOpenLinkTarget(target, false); },
      onChange: () => { editor.dirty = true; clearTimeout(timer); timer = setTimeout(() => editor.flush(), 600); },
      onBlur: () => editor.flush(),
    }));
    editor.path = t.path; editor.dirty = false;
    editor.flush = () => { clearTimeout(timer); if (editor.dirty) { editor.dirty = false; rvBWrite(editor.path, editor.getDoc()); } };
    rvBEditor = editor;
    editor.focus();
  };
  var _rvLiveBRender = rvBRender;
  rvBRender = function () {
    if (rvBEditor) { const e = rvBEditor; rvBEditor = null; try { e.flush(); } catch (_) {} try { e.destroy(); } catch (_) {} }
    return _rvLiveBRender.apply(this, arguments);
  };

  // One-time move to Live Preview as the default view (earlier builds defaulted to reading view).
  if ((rvSettings._v || 0) < 2) {
    if (rvSettings.defaultTabView === 'preview') rvSettings.defaultTabView = 'editor';
    rvSettings._v = 2; rvSave();
  }

  // ================= TAB VIEWS: every main-area view belongs to a tab =================
  // Graph/canvas/publish/sync used to be full-page modes drawn over the tab area, so a "New tab"
  // could show on top of a canvas. Now activating any tab hides every other view first, and the
  // canvas is a tab type of its own, like notes and bases.
  var RV_MAIN_VIEWS = ['new-tab-page', 'base-view', 'workspace-view', 'graph-view', 'canvas-view', 'publish-view', 'sync-view'];
  function rvHideMainViews(except) { RV_MAIN_VIEWS.forEach(v => { const el = $(v); if (el) el.hidden = v !== except; }); }
  function rvActiveTab() { return tabs.find(x => x.id === activeTabId); }
  function rvOpenCanvasTab() {
    let t = tabs.find(x => x.type === 'canvas');
    if (!t) {
      const cur = rvActiveTab();
      if (cur && cur.type === 'new') t = cur;
      else { tabCounter++; t = { id: 'tab-' + tabCounter }; tabs.push(t); }
      Object.assign(t, { type: 'canvas', title: 'Untitled canvas', icon: 'draw', file: null });
    }
    activateTab(t.id);
  }
  var _rvTvActivate = activateTab;
  activateTab = function (id) {
    const t = tabs.find(x => x.id === id); if (!t) return;
    // Leave any full-page mode (graph, publish, sync, old canvas) before showing the tab.
    if (['graph', 'canvas', 'publish', 'sync'].includes(currentView)) _rvTvSwitch('workspace');
    if (t.type === 'canvas') {
      activeTabId = id; renderTabs();
      rvHideMainViews('canvas-view');
      $('status-view').textContent = 'Canvas'; $('status-file').textContent = t.title;
    } else {
      rvHideMainViews(t.type === 'new' ? 'new-tab-page' : t.type === 'base' ? 'base-view' : 'workspace-view');
      _rvTvActivate(id);
      if (t.type === 'new') { $('status-view').textContent = ''; $('status-file').textContent = 'New tab'; }
    }
    rvUpdateViewHeader();
  };
  var _rvTvSwitch = switchDesktopView;
  switchDesktopView = function (view) {
    if (view === 'canvas') { rvOpenCanvasTab(); return; }
    const r = _rvTvSwitch(view);
    // Coming back to the tab area restores whatever the active tab shows.
    if (view === 'workspace') { const t = rvActiveTab(); if (t) rvHideMainViews(t.type === 'canvas' ? 'canvas-view' : t.type === 'new' ? 'new-tab-page' : t.type === 'base' ? 'base-view' : 'workspace-view'); }
    return r;
  };
  window.switchDesktopView = switchDesktopView;
  var _rvTvHeader = rvUpdateViewHeader;
  rvUpdateViewHeader = function () {
    _rvTvHeader();
    const t = rvActiveTab(), title = $('rv-vh-title');
    if (!t || !title || currentView !== 'workspace') return;
    const label = { new: 'New tab', base: t.title || 'Untitled', canvas: t.title || 'Untitled canvas', sketch: t.title || 'Untitled sketch' }[t.type];
    if (label) {
      title.textContent = label; title.dataset.crumb = '';
      $('rv-vh-mode').hidden = true;
      const x = $('rv-vh-close'); if (x) x.hidden = !(t.type === 'canvas' && tabs.length > 1);
    }
  };
  // Closing the canvas tab's header "x" closes the tab.
  document.addEventListener('click', e => {
    if (!e.target.closest('#rv-vh-close')) return;
    const t = rvActiveTab(); if (t && t.type === 'canvas' && tabs.length > 1) { e.stopImmediatePropagation(); closeTab(t.id); }
  }, true);
  { const t = rvActiveTab(); if (t) activateTab(t.id); }

  // "Reset workspace layout": both sidebars, explorer + backlinks, split with Graph view and a New tab.
  function rvResetLayout() {
    localStorage.setItem('rv-sides', JSON.stringify({ left: true, right: true }));
    ['rv-left', 'rv-right'].forEach(id => { const el = $(id); if (el) el.hidden = false; });
    rvLeftShow('files'); rvRightActivate('backlinks');
    rvB.tabs = [{ id: 'b' + (rvBSeq++), type: 'graph', mode: 'read', back: [], fwd: [] }, { id: 'b' + (rvBSeq++), type: 'new', mode: 'read', back: [], fwd: [] }];
    rvB.active = rvB.tabs[0].id; rvB.open = true; rvB.closedByUser = false; rvB.width = 50; rvBSave(); rvBRender();
    rvToast('Workspace layout reset');
  }
  cmdCommands.push({ id: 'reset-layout', label: 'Reset workspace layout', icon: 'dashboard_customize', hotkey: '', action: rvResetLayout });

  // ================= TWO TABBED PANES, GRAPH ALWAYS ON THE RIGHT =================
  // The right pane opens with a Graph view tab. Closing its last tab closes the split, and it
  // stays closed across reloads until a split is opened again; the graph follows vault changes.
  function rvBEnsureGraph() {
    if (rvB.closedByUser && !rvB.open) return;
    if (!rvB.tabs.some(t => t.type === 'graph')) rvB.tabs.unshift({ id: 'b' + (rvBSeq++), type: 'graph', mode: 'read', back: [], fwd: [] });
    if (!rvB.tabs.some(t => t.type === 'new')) rvB.tabs.push({ id: 'b' + (rvBSeq++), type: 'new', mode: 'read', back: [], fwd: [] });
    if (!rvB.open) rvB.active = rvB.tabs.find(t => t.type === 'graph').id;
    rvB.open = true;
    if (!rvB.width || rvB.width < 20 || rvB.width > 80) rvB.width = 50;
  }
  rvBEnsureGraph(); rvBSave(); rvBRender();

  rvBCloseTab = function (id) {
    const i = rvB.tabs.findIndex(t => t.id === id); if (i < 0) return;
    if (rvB.tabs.length === 1) { rvSplitClose(); return; }
    rvB.tabs.splice(i, 1);
    if (rvB.active === id) rvB.active = (rvB.tabs[i] || rvB.tabs[i - 1]).id;
    rvBSave(); rvBRender();
  };

  // The same New tab page on both sides; actions from the right pane land in the right pane.
  var RV_NEWTAB_ITEMS = [
    ['note', 'edit_square', 'New note', '⌘ N'],
    ['base', 'view_list', 'New base', ''],
    ['canvas', 'grid_view', 'New canvas', ''],
    ['sketch', 'gesture', 'New sketch', ''],
    ['goto', 'search', 'Go to file', '⌘ O'],
  ];
  function rvNewTabButtons(box, run) {
    box.innerHTML = '';
    RV_NEWTAB_ITEMS.forEach(([action, icon, label, key]) => {
      const b = h('button', 'rv-nt-btn', '<span class="material-symbols-outlined">' + icon + '</span><span>' + label + '</span>' + (key ? '<kbd>' + key + '</kbd>' : ''));
      b.type = 'button'; b.onclick = () => run(action); box.appendChild(b);
    });
  }
  (function restyleNewTabA() {
    const page = $('new-tab-page'); if (!page) return;
    // The original buttons keep their click handlers; park them out of sight and trigger them.
    const parked = h('div'); parked.hidden = true;
    page.querySelectorAll('[data-newtab-action]').forEach(b => parked.appendChild(b));
    page.innerHTML = ''; page.append(parked);
    const box = h('div', 'rv-nt'); page.appendChild(box);
    rvNewTabButtons(box, action => { const o = parked.querySelector('[data-newtab-action="' + action + '"]'); if (o) o.click(); });
  })();
  rvBNewTab = function (body) {
    const box = h('div', 'rv-nt'); body.appendChild(box);
    rvNewTabButtons(box, async action => {
      if (action === 'note') {
        const name = await rvPrompt('New note', 'Untitled', 'Note name'); if (!name) return;
        let folder = '';
        if (rvSettings.newNoteLocation === 'folder') folder = (rvSettings.newNoteFolder || '').trim().replace(/^\/+|\/+$/g, '');
        const path = (folder ? folder + '/' : '') + (name.endsWith('.md') ? name : name + '.md');
        let r; try { r = await rvJson('/api/file?path=' + encodeURIComponent(path), { method: 'POST', body: '', headers: { 'Content-Type': 'text/plain' } }); }
        catch (e) { rvToast(e.message, true); return; }
        await loadFiles();
        const t = rvBTab(); Object.assign(t, { type: 'note', path: r.path, mode: 'edit' }); rvBSave(); rvBRender();
      } else if (action === 'goto') {
        const p = await rvPick('Open in this pane', allFiles.map(f => ({ label: baseName(f), sub: f.includes('/') ? f.split('/').slice(0, -1).join('/') : '', value: f })));
        if (p) rvSplitOpen({ type: 'note', path: p });
      } else if (action === 'canvas') rvOpenCanvasTab();
      else if (action === 'base') rvNewBase(null, 'b');
      else { const o = document.querySelector('[data-newtab-action="' + action + '"]'); if (o) o.click(); }
    });
  };

  // Keep the graph current: when notes or links change, redraw it (only if something changed).
  var rvBGraphSig = '';
  var rvGraphSig = d => JSON.stringify([(d.nodes || []).map(n => n.id).sort(), (d.edges || d.links || []).map(e => (e.source.id || e.source) + '>' + (e.target.id || e.target)).sort()]);
  var _rvP2Graph = rvBGraph;
  rvBGraph = async function (body) {
    rvJson('/api/graph').then(d => { rvBGraphSig = rvGraphSig(d); }).catch(() => {});
    return _rvP2Graph(body);
  };
  var rvBGraphTimer = null;
  function rvBGraphMaybeRefresh() {
    clearTimeout(rvBGraphTimer);
    rvBGraphTimer = setTimeout(async () => {
      const t = rvBTab(); if (!rvB.open || !t || t.type !== 'graph') return;
      try { const d = await rvJson('/api/graph'); const sig = rvGraphSig(d); if (rvBGraphSig && sig !== rvBGraphSig) { rvBGraphSig = sig; rvBRender(); } } catch (_) {}
    }, 1200);
  }
  var _rvP2Load = loadFiles;
  loadFiles = async function () { const r = await _rvP2Load.apply(this, arguments); rvBGraphMaybeRefresh(); return r; };
  var _rvP2Save = saveFile;
  saveFile = async function () { const r = await _rvP2Save.apply(this, arguments); rvBGraphMaybeRefresh(); return r; };

  // ================= EMBEDS: ![[Note]] / ![[Note#Heading]] in Live Preview and reading view =================
  var rvEmbedCache = new Map();
  async function rvEmbedHtml(target, section, depth) {
    const path = rvResolveLink(target);
    if (!path) return null;
    if (path === currentFile && !section) return '<p class="cm-rv-embed-empty">This note embeds itself.</p>';
    let html = rvEmbedCache.get(path);
    if (html === undefined) {
      try { html = (await rvJson('/api/preview?path=' + encodeURIComponent(path))).html || ''; } catch (e) { return '<p class="cm-rv-embed-empty">' + esc(e.message) + '</p>'; }
      rvEmbedCache.set(path, html);
    }
    const tmp = document.createElement('div'); tmp.innerHTML = html;
    tmp.querySelectorAll('script,iframe[srcdoc]').forEach(x => x.remove());
    // Only the heading's section: the heading and everything up to the next heading of the same or higher level.
    if (section && !section.startsWith('^')) {
      const want = section.trim().toLowerCase();
      const hs = [...tmp.querySelectorAll('h1,h2,h3,h4,h5,h6')];
      const hd = hs.find(x => x.textContent.trim().toLowerCase() === want);
      if (!hd) return '<p class="cm-rv-embed-empty">Heading “' + esc(section) + '” not found in ' + esc(baseName(path)) + '.</p>';
      const lvl = +hd.tagName[1], out = document.createElement('div'); let n = hd.nextElementSibling;
      while (n && !(/^H[1-6]$/.test(n.tagName) && +n.tagName[1] <= lvl)) { const nx = n.nextElementSibling; out.appendChild(n); n = nx; }
      tmp.innerHTML = ''; tmp.append(...out.childNodes);
    }
    tmp.querySelectorAll('img[src]').forEach(img => {
      const src = img.getAttribute('src'); if (/^(https?:|data:|\/)/i.test(src)) return;
      const r = rvResolveAsset(src, false); if (r) img.setAttribute('src', r);
    });
    rvLinkify(tmp);
    tmp.querySelectorAll('a.rv-ilink').forEach(a => { a.dataset.target = a.dataset.link; });
    // Nested embeds, two levels deep at most.
    if ((depth || 0) < 2) {
      const re = /!\[\[([^\]#|]+?)(?:#([^\]|]*))?(?:\|[^\]]*)?\]\]/g;
      if (re.test(tmp.innerHTML)) {
        tmp.innerHTML = tmp.innerHTML.replace(re, (m, t, sec) => '<div class="rv-embed" data-embed-target="' + esc(t) + '" data-embed-section="' + esc(sec || '') + '"></div>');
        await rvFillEmbeds(tmp, (depth || 0) + 1);
      }
    }
    return tmp.innerHTML;
  }
  async function rvFillEmbeds(root, depth) {
    const boxes = [...root.querySelectorAll('.rv-embed[data-embed-target]:not([data-filled])')];
    await Promise.all(boxes.map(async box => {
      box.dataset.filled = '1';
      const t = box.dataset.embedTarget, sec = box.dataset.embedSection;
      if (/\.(png|jpe?g|gif|svg|webp|avif|bmp)$/i.test(t)) { const src = rvResolveAsset(t, true); box.outerHTML = src ? '<img src="' + esc(src) + '" alt="' + esc(t) + '">' : '<p class="cm-rv-embed-empty">Image not found: ' + esc(t) + '</p>'; return; }
      if (/\.pdf$/i.test(t)) { const src = rvResolveAsset(t, true); box.innerHTML = src ? '<iframe class="cm-rv-media" src="' + esc(src) + '"></iframe>' : '<p class="cm-rv-embed-empty">File not found: ' + esc(t) + '</p>'; return; }
      box.innerHTML = '<div class="cm-rv-embed-head"><span class="cm-rv-embed-name">' + esc(t + (sec ? ' › ' + sec : '')) + '</span></div><div class="cm-rv-embed-body">Loading…</div>';
      box.classList.add('cm-rv-embed-box');
      const html = await rvEmbedHtml(t, sec, depth);
      box.querySelector('.cm-rv-embed-body').innerHTML = html == null ? '<p class="cm-rv-embed-empty">“' + esc(t) + '” is not created yet.</p>' : (html || '<p class="cm-rv-embed-empty">Empty note</p>');
      const name = box.querySelector('.cm-rv-embed-name'); name.classList.add('rv-ilink'); name.dataset.link = t; name.title = 'Open ' + t;
    }));
  }
  // Reading view: fill the placeholders after each render.
  var _rvEmbPrev = updatePreview;
  updatePreview = async function () { const r = await _rvEmbPrev.apply(this, arguments); const pv = $('preview-content'); if (pv) rvFillEmbeds(pv, 0); const mp = $('m-preview'); if (mp) rvFillEmbeds(mp, 0); return r; };
  // Saved notes change what embeds show.
  var _rvEmbSave = saveFile;
  saveFile = async function () { const r = await _rvEmbSave.apply(this, arguments); rvEmbedCache.delete(currentFile); return r; };
  var _rvEmbLoad = loadFiles;
  loadFiles = async function () { rvEmbedCache.clear(); return _rvEmbLoad.apply(this, arguments); };
  // Live Preview editors (both panes) render embeds with the same code.

  // ================= CANVAS (.canvas files, JSON Canvas format) =================
  // An infinite board of cards (text, notes, files, links, groups) joined by arrows, saved to a
  // .canvas file in the vault. Unknown fields in the file are preserved when saving.
  var rvCanvases = [];
  var RVEditorSafe = { renderBlocks: t => (window.RVEditor && RVEditor.renderBlocks) ? RVEditor.renderBlocks(t) : '<p>' + esc(t).replace(/\n/g, '<br>') + '</p>' };
  async function rvLoadCanvases() { try { rvCanvases = await rvJson('/api/canvases'); } catch (_) { rvCanvases = []; } }
  var RVC_COLORS = { 1: '233,49,71', 2: '236,117,0', 3: '224,172,0', 4: '8,185,78', 5: '0,191,188', 6: '120,82,238' };
  var rvcRgb = c => {
    if (!c) return null;
    if (RVC_COLORS[c]) return RVC_COLORS[c];
    const m = /^#?([0-9a-f]{6})$/i.exec(c); if (!m) return null;
    const n = parseInt(m[1], 16); return ((n >> 16) & 255) + ',' + ((n >> 8) & 255) + ',' + (n & 255);
  };
  var rvcId = () => Math.random().toString(16).slice(2, 10) + Math.random().toString(16).slice(2, 10);
  var RVC_SIDES = { top: [0, -1], bottom: [0, 1], left: [-1, 0], right: [1, 0] };
  function rvcSidePoint(n, side) {
    if (side === 'top') return [n.x + n.width / 2, n.y];
    if (side === 'bottom') return [n.x + n.width / 2, n.y + n.height];
    if (side === 'left') return [n.x, n.y + n.height / 2];
    return [n.x + n.width, n.y + n.height / 2];
  }
  function rvcBestSides(a, b) {
    const dx = (b.x + b.width / 2) - (a.x + a.width / 2), dy = (b.y + b.height / 2) - (a.y + a.height / 2);
    return Math.abs(dx) > Math.abs(dy) ? (dx > 0 ? ['right', 'left'] : ['left', 'right']) : (dy > 0 ? ['bottom', 'top'] : ['top', 'bottom']);
  }
  function rvcNearestSide(n, wx, wy) {
    let best = 'top', bd = Infinity;
    Object.keys(RVC_SIDES).forEach(s => { const [px, py] = rvcSidePoint(n, s); const d = (px - wx) ** 2 + (py - wy) ** 2; if (d < bd) { bd = d; best = s; } });
    return best;
  }
  function rvcCurve(p1, s1, p2, s2) {
    const d = Math.max(40, Math.min(160, Math.hypot(p2[0] - p1[0], p2[1] - p1[1]) / 2));
    const n1 = RVC_SIDES[s1] || [0, 0], n2 = RVC_SIDES[s2] || [0, 0];
    const c1 = [p1[0] + n1[0] * d, p1[1] + n1[1] * d], c2 = [p2[0] + n2[0] * d, p2[1] + n2[1] * d];
    const mid = [.125 * p1[0] + .375 * c1[0] + .375 * c2[0] + .125 * p2[0], .125 * p1[1] + .375 * c1[1] + .375 * c2[1] + .125 * p2[1]];
    return { d: 'M' + p1 + ' C' + c1 + ' ' + c2 + ' ' + p2, mid };
  }

  var rvc = { path: null, data: null, view: { x: 0, y: 0, zoom: 1 }, sel: new Set(), selEdge: null, undo: [], redo: [], editing: null, els: new Map(), saveTimer: null, root: null, space: false, clip: null };

  function rvcSnapshot() { rvc.undo.push(JSON.stringify(rvc.data)); if (rvc.undo.length > 100) rvc.undo.shift(); rvc.redo = []; }
  function rvcUndo(redo) {
    const from = redo ? rvc.redo : rvc.undo, to = redo ? rvc.undo : rvc.redo;
    if (!from.length) return;
    to.push(JSON.stringify(rvc.data)); rvc.data = JSON.parse(from.pop());
    rvc.sel = new Set([...rvc.sel].filter(id => rvc.data.nodes.some(n => n.id === id))); rvc.selEdge = null;
    rvcRender(); rvcSave();
  }
  function rvcSave() {
    clearTimeout(rvc.saveTimer);
    const path = rvc.path, text = JSON.stringify(rvc.data, null, '\t');
    rvc.saveTimer = setTimeout(async () => {
      try { await rvJson('/api/canvas?path=' + encodeURIComponent(path), { method: 'PUT', body: text, headers: { 'Content-Type': 'application/json' } }); }
      catch (e) { rvToast('Canvas not saved: ' + e.message, true); }
    }, 400);
  }
  function rvcFlush() { if (rvc.saveTimer && rvc.path && rvc.data) { clearTimeout(rvc.saveTimer); rvc.saveTimer = null; const text = JSON.stringify(rvc.data, null, '\t'); fetch('/api/canvas?path=' + encodeURIComponent(rvc.path), { method: 'PUT', body: text, headers: { 'Content-Type': 'application/json' }, keepalive: true }); } }
  window.addEventListener('beforeunload', rvcFlush);

  // ---------- DOM ----------
  function rvcBuild() {
    const host = $('canvas-view'); if (!host || rvc.root) return;
    const parked = h('div'); parked.hidden = true; while (host.firstChild) parked.appendChild(host.firstChild);
    host.className = 'rvc-host'; host.appendChild(parked);
    const root = h('div', 'rvc'); root.tabIndex = 0; host.appendChild(root); rvc.root = root;
    root.innerHTML =
      '<div class="rvc-world"><svg class="rvc-edges"><g class="rvc-edge-layer"></g><path class="rvc-temp-edge" hidden/></svg><div class="rvc-node-layer"></div></div>' +
      '<div class="rvc-marquee" hidden></div>' +
      '<div class="rvc-empty" hidden><div class="rvc-empty-title">Empty canvas</div><div>Double-click to add a card, or use the toolbar below.</div></div>' +
      '<div class="rvc-seltools" hidden></div>';
    const ctrl = h('div', 'rvc-controls');
    ctrl.append(
      rvIconBtn('add', 'Zoom in', () => rvcZoomAt(1.25)), rvIconBtn('remove', 'Zoom out', () => rvcZoomAt(0.8)),
      rvIconBtn('fit_screen', 'Zoom to fit (⇧1)', () => rvcFit()), rvIconBtn('crop_free', 'Reset zoom (100%)', () => { rvc.view.zoom = 1; rvcApplyView(); }),
      h('div', 'rvc-sep'),
      rvIconBtn('undo', 'Undo (⌘Z)', () => rvcUndo(false)), rvIconBtn('redo', 'Redo (⇧⌘Z)', () => rvcUndo(true)),
      h('div', 'rvc-sep'),
      rvIconBtn('help', 'Canvas help', () => rvToast('Double-click: new card · Drag empty space: select · Space/middle-drag or scroll: pan · ⌘/Ctrl+scroll: zoom · Drag a side dot to connect · Del: delete · ⌘D: duplicate · ⌘Z: undo')));
    const zl = h('div', 'rvc-zoom-label'); ctrl.appendChild(zl);
    root.appendChild(ctrl);
    const bar = h('div', 'rvc-toolbar');
    bar.append(
      rvIconBtn('note_stack_add', 'Add card', () => rvcAddText()),
      rvIconBtn('description', 'Add note from vault', () => rvcAddFile('note')),
      rvIconBtn('perm_media', 'Add media from vault', () => rvcAddFile('media')),
      rvIconBtn('link', 'Add web page', () => rvcAddLink()),
      rvIconBtn('select', 'Add group', () => rvcAddGroup()));
    root.appendChild(bar);
    rvcWire(root);
  }
  var rvcWorld = () => rvc.root.querySelector('.rvc-world');
  function rvcApplyView() {
    const v = rvc.view, root = rvc.root; if (!root) return;
    rvcWorld().style.transform = 'translate(' + v.x + 'px,' + v.y + 'px) scale(' + v.zoom + ')';
    const g = 22 * v.zoom;
    root.style.backgroundSize = g + 'px ' + g + 'px';
    root.style.backgroundPosition = v.x + 'px ' + v.y + 'px';
    root.querySelector('.rvc-zoom-label').textContent = Math.round(v.zoom * 100) + '%';
    if (rvc.path) localStorage.setItem('rv-canvas-view:' + rvc.path, JSON.stringify(v));
    rvcSelTools();
  }
  var rvcToWorld = (cx, cy) => { const r = rvc.root.getBoundingClientRect(); return [(cx - r.left - rvc.view.x) / rvc.view.zoom, (cy - r.top - rvc.view.y) / rvc.view.zoom]; };
  function rvcZoomAt(f, cx, cy) {
    const r = rvc.root.getBoundingClientRect();
    if (cx === undefined) { cx = r.left + r.width / 2; cy = r.top + r.height / 2; }
    const [wx, wy] = rvcToWorld(cx, cy);
    const z = Math.min(4, Math.max(0.1, rvc.view.zoom * f));
    rvc.view.zoom = z; rvc.view.x = cx - r.left - wx * z; rvc.view.y = cy - r.top - wy * z;
    rvcApplyView();
  }
  function rvcBounds(nodes) {
    if (!nodes.length) return null;
    const x1 = Math.min(...nodes.map(n => n.x)), y1 = Math.min(...nodes.map(n => n.y));
    const x2 = Math.max(...nodes.map(n => n.x + n.width)), y2 = Math.max(...nodes.map(n => n.y + n.height));
    return { x: x1, y: y1, w: x2 - x1, h: y2 - y1 };
  }
  function rvcFit(nodes) {
    const r = rvc.root.getBoundingClientRect(), b = rvcBounds(nodes || rvc.data.nodes);
    if (!b || !r.width) { rvc.view = { x: r.width / 2, y: r.height / 2, zoom: 1 }; rvcApplyView(); return; }
    const z = Math.min(1.5, Math.max(0.1, Math.min((r.width - 120) / b.w, (r.height - 160) / b.h)));
    rvc.view = { zoom: z, x: r.width / 2 - (b.x + b.w / 2) * z, y: r.height / 2 - (b.y + b.h / 2) * z };
    rvcApplyView();
  }
  var rvcNode = id => rvc.data.nodes.find(n => n.id === id);
  var rvcCenter = () => { const r = rvc.root.getBoundingClientRect(); return rvcToWorld(r.left + r.width / 2, r.top + r.height / 2); };

  // ---------- Rendering ----------
  function rvcNodeKey(n) { return [n.type, n.text, n.file, n.subpath, n.url, n.label, n.color].join('\u0001'); }
  function rvcFillNode(el, n) {
    const body = el.querySelector('.rvc-body');
    if (n.type === 'text') {
      body.innerHTML = n.text ? RVEditorSafe.renderBlocks(n.text) : '<p class="rvc-placeholder">Double-click to write…</p>';
    } else if (n.type === 'file') {
      const f = n.file || '';
      if (/\.(png|jpe?g|gif|svg|webp|avif|bmp)$/i.test(f)) {
        const src = rvResolveAsset(f, true);
        body.innerHTML = src ? '<img class="rvc-img" draggable="false" src="' + esc(src) + '" alt="' + esc(f) + '">' : '<p class="rvc-placeholder">Image not found: ' + esc(f) + '</p>';
      } else if (/\.md$/i.test(f)) {
        body.innerHTML = '<div class="rvc-file-head"><span class="material-symbols-outlined">description</span>' + esc(baseName(f)) + '</div><div class="rvc-file-body">Loading…</div>';
        rvEmbedHtml(f.replace(/\.md$/i, ''), (n.subpath || '').replace(/^#/, ''), 1).then(html => {
          const fb = body.querySelector('.rvc-file-body'); if (fb) fb.innerHTML = html == null ? '<p class="rvc-placeholder">Note not found: ' + esc(f) + '</p>' : (html || '<p class="rvc-placeholder">Empty note</p>');
        });
      } else body.innerHTML = '<div class="rvc-file-head"><span class="material-symbols-outlined">draft</span>' + esc(f.split('/').pop()) + '</div>';
    } else if (n.type === 'link') {
      let host = n.url || ''; try { host = new URL(n.url).host; } catch (_) {}
      body.innerHTML = '<div class="rvc-file-head"><span class="material-symbols-outlined">public</span>' + esc(host) + '</div><a class="rvc-url" data-url="' + esc(n.url || '') + '">' + esc(n.url || '') + '</a>';
    } else if (n.type === 'group') {
      body.innerHTML = '';
    }
    const lab = el.querySelector('.rvc-group-label');
    if (lab) lab.textContent = n.label || '';
  }
  function rvcRender() {
    if (!rvc.root || !rvc.data) return;
    const layer = rvc.root.querySelector('.rvc-node-layer');
    const seen = new Set();
    // Groups first so they sit underneath the cards inside them.
    const order = [...rvc.data.nodes.filter(n => n.type === 'group'), ...rvc.data.nodes.filter(n => n.type !== 'group')];
    order.forEach(n => {
      seen.add(n.id);
      let el = rvc.els.get(n.id);
      if (!el) {
        el = h('div', 'rvc-node'); el.dataset.id = n.id;
        el.innerHTML = (n.type === 'group' ? '<div class="rvc-group-label"></div>' : '') + '<div class="rvc-body"></div>' +
          '<div class="rvc-resize"></div>' + Object.keys(RVC_SIDES).map(s => '<div class="rvc-dot" data-side="' + s + '"></div>').join('');
        rvc.els.set(n.id, el);
      }
      layer.appendChild(el); // keeps z-order: groups, then cards
      el.className = 'rvc-node rvc-' + n.type + (rvc.sel.has(n.id) ? ' is-selected' : '') + (rvc.editing === n.id ? ' is-editing' : '');
      el.style.left = n.x + 'px'; el.style.top = n.y + 'px'; el.style.width = n.width + 'px'; el.style.height = n.height + 'px';
      const rgb = rvcRgb(n.color); if (rgb) el.style.setProperty('--c', rgb); else el.style.removeProperty('--c');
      const key = rvcNodeKey(n);
      if (el._key !== key && rvc.editing !== n.id) { el._key = key; rvcFillNode(el, n); }
    });
    rvc.els.forEach((el, id) => { if (!seen.has(id)) { el.remove(); rvc.els.delete(id); } });
    rvcRenderEdges();
    rvc.root.querySelector('.rvc-empty').hidden = rvc.data.nodes.length > 0;
    rvcSelTools();
  }
  function rvcRenderEdges() {
    const g = rvc.root.querySelector('.rvc-edge-layer');
    let html = '';
    (rvc.data.edges || []).forEach(e => {
      const a = rvcNode(e.fromNode), b = rvcNode(e.toNode); if (!a || !b) return;
      const [sa, sb] = rvcBestSides(a, b);
      const s1 = e.fromSide || sa, s2 = e.toSide || sb;
      const c = rvcCurve(rvcSidePoint(a, s1), s1, rvcSidePoint(b, s2), s2);
      const rgb = rvcRgb(e.color), stroke = rgb ? 'rgb(' + rgb + ')' : 'var(--rvc-edge)';
      const mid = 'rvc-m-' + String(e.id).replace(/[^\w-]/g, '');
      const start = (e.fromEnd || 'none') === 'arrow' ? ' marker-start="url(#' + mid + ')"' : '';
      const end = (e.toEnd || 'arrow') === 'arrow' ? ' marker-end="url(#' + mid + ')"' : '';
      html += '<g class="rvc-edge' + (rvc.selEdge === e.id ? ' is-selected' : '') + '" data-edge="' + esc(e.id) + '">' +
        '<defs><marker id="' + mid + '" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" markerUnits="strokeWidth" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" style="fill:' + stroke + '"/></marker></defs>' +
        '<path class="rvc-edge-hit" d="' + c.d + '"/>' +
        '<path class="rvc-edge-line" d="' + c.d + '" stroke="' + stroke + '"' + start + end + '/>' +
        (e.label ? '<foreignObject x="' + (c.mid[0] - 80) + '" y="' + (c.mid[1] - 14) + '" width="160" height="28"><div class="rvc-edge-label">' + esc(e.label) + '</div></foreignObject>' : '') +
        '</g>';
    });
    g.innerHTML = html;
  }
  // Floating toolbar above the selection: colour, zoom to, edit/open, delete.
  function rvcSelTools() {
    const box = rvc.root && rvc.root.querySelector('.rvc-seltools'); if (!box) return;
    const nodes = [...rvc.sel].map(rvcNode).filter(Boolean);
    const edge = rvc.selEdge && (rvc.data.edges || []).find(e => e.id === rvc.selEdge);
    if ((!nodes.length && !edge) || rvc.editing) { box.hidden = true; return; }
    box.hidden = false; box.innerHTML = '';
    const items = nodes.length ? nodes : [edge];
    const colors = h('div', 'rvc-colors');
    [''].concat(Object.keys(RVC_COLORS)).forEach(c => {
      const sw = h('button', 'rvc-swatch' + (c ? '' : ' none')); sw.type = 'button'; sw.title = c ? 'Colour ' + c : 'No colour';
      if (c) sw.style.background = 'rgb(' + RVC_COLORS[c] + ')';
      sw.onclick = () => { rvcSnapshot(); items.forEach(it => { if (c) it.color = c; else delete it.color; }); rvcRender(); rvcSave(); };
      colors.appendChild(sw);
    });
    box.appendChild(colors);
    if (nodes.length) box.appendChild(rvIconBtn('center_focus_strong', 'Zoom to selection', () => rvcFit(nodes)));
    if (nodes.length === 1 && nodes[0].type === 'text') box.appendChild(rvIconBtn('edit', 'Edit', () => rvcEdit(nodes[0].id)));
    if (nodes.length === 1 && nodes[0].type === 'file' && /\.md$/i.test(nodes[0].file || '')) box.appendChild(rvIconBtn('open_in_new', 'Open note', () => openFile(nodes[0].file)));
    if (nodes.length === 1 && nodes[0].type === 'group') box.appendChild(rvIconBtn('label', 'Rename group', () => rvcRenameGroup(nodes[0])));
    if (edge) box.appendChild(rvIconBtn('label', 'Edit label', () => rvcEdgeLabel(edge)));
    if (edge) box.appendChild(rvIconBtn('swap_horiz', 'Arrow direction', () => { rvcSnapshot(); const f = edge.fromEnd || 'none', t = edge.toEnd || 'arrow'; if (t === 'arrow' && f === 'none') { edge.fromEnd = 'arrow'; } else if (t === 'arrow') { edge.toEnd = 'none'; } else { edge.fromEnd = 'none'; edge.toEnd = 'arrow'; } rvcRender(); rvcSave(); }));
    box.appendChild(rvIconBtn('delete', 'Delete (Del)', rvcDelete));
    // Position: centred above the selection's bounding box.
    const b = nodes.length ? rvcBounds(nodes) : null;
    const v = rvc.view;
    let sx, sy;
    if (b) { sx = v.x + (b.x + b.w / 2) * v.zoom; sy = v.y + b.y * v.zoom - 52; }
    else { const p = rvc.root.querySelector('.rvc-edge.is-selected .rvc-edge-line'); if (!p) { box.hidden = true; return; } const pr = p.getBoundingClientRect(), rr = rvc.root.getBoundingClientRect(); sx = pr.left - rr.left + pr.width / 2; sy = pr.top - rr.top - 52; }
    box.style.left = Math.max(8, sx - box.offsetWidth / 2) + 'px'; box.style.top = Math.max(8, sy) + 'px';
  }

  // ---------- Editing ----------
  function rvcEdit(id) {
    const n = rvcNode(id), el = rvc.els.get(id); if (!n || n.type !== 'text' || !el) return;
    if (rvc.editing) rvcEndEdit();
    rvc.editing = id; rvc.sel = new Set([id]); el.classList.add('is-editing');
    const body = el.querySelector('.rvc-body'); body.innerHTML = '';
    const before = n.text || '';
    let ed;
    const finish = () => { if (rvc.editing !== id) return; const txt = ed.get(); rvc.editing = null; if (ed.destroy) ed.destroy(); if (txt !== before) { rvcSnapshot(); n.text = txt; rvcSave(); } el._key = null; rvcRender(); };
    if (window.RVEditor) {
      const cm = RVEditor.create(body, Object.assign(rvCommonEditorOpts(), { doc: before, lineNumbers: false, placeholder: 'Type here…', onBlur: () => setTimeout(() => { if (!el.contains(document.activeElement)) finish(); }, 0) }));
      ed = { get: () => cm.getDoc(), destroy: () => cm.destroy() };
      cm.view.dom.addEventListener('keydown', e => { if (e.key === 'Escape') { e.preventDefault(); finish(); } });
      cm.focus(); cm.setSelection(before.length);
    } else {
      const ta = h('textarea', 'rvc-ta'); ta.value = before; body.appendChild(ta);
      ed = { get: () => ta.value };
      ta.addEventListener('blur', finish); ta.addEventListener('keydown', e => { if (e.key === 'Escape') { e.preventDefault(); finish(); } });
      ta.focus();
    }
    rvc.endEdit = finish;
    rvcSelTools();
  }
  function rvcEndEdit() { if (rvc.editing && rvc.endEdit) rvc.endEdit(); }
  function rvcPlace(w, hgt, at) {
    const [cx, cy] = at || rvcCenter();
    // Nudge down until it doesn't sit exactly on another card.
    let x = Math.round(cx - w / 2), y = Math.round(cy - hgt / 2);
    while (rvc.data.nodes.some(n => n.x === x && n.y === y)) { x += 30; y += 30; }
    return { x, y };
  }
  function rvcAdd(node, edit) {
    rvcSnapshot(); rvc.data.nodes.push(node); rvc.sel = new Set([node.id]); rvc.selEdge = null; rvcRender(); rvcSave();
    if (edit) setTimeout(() => rvcEdit(node.id), 0);
    return node;
  }
  function rvcAddText(at) { return rvcAdd(Object.assign({ id: rvcId(), type: 'text', text: '', width: 250, height: 60 }, rvcPlace(250, 60, at)), true); }
  async function rvcAddFile(kind) {
    await rvLoadAssets();
    const list = kind === 'note' ? allFiles : rvAssets.filter(a => !/\.canvas$/i.test(a) && !a.startsWith('_publish/'));
    if (!list.length) { rvToast(kind === 'note' ? 'No notes in this vault yet' : 'No images or other files in this vault yet', true); return; }
    const p = await rvPick(kind === 'note' ? 'Add note to canvas' : 'Add media to canvas', list.map(f => ({ label: f.split('/').pop().replace(/\.md$/, ''), sub: f.includes('/') ? f.split('/').slice(0, -1).join('/') : '', value: f })));
    if (!p) return;
    const img = /\.(png|jpe?g|gif|svg|webp|avif|bmp)$/i.test(p);
    const w = img ? 400 : 400, hgt = img ? 300 : 400;
    rvcAdd(Object.assign({ id: rvcId(), type: 'file', file: p, width: w, height: hgt }, rvcPlace(w, hgt)));
  }
  async function rvcAddLink() {
    let url = await rvPrompt('Add web page', 'https://', 'Web address'); if (!url) return;
    url = url.trim(); if (!/^https?:\/\//i.test(url)) url = 'https://' + url;
    rvcAdd(Object.assign({ id: rvcId(), type: 'link', url, width: 400, height: 120 }, rvcPlace(400, 120)));
  }
  function rvcAddGroup() {
    const sel = [...rvc.sel].map(rvcNode).filter(Boolean), b = rvcBounds(sel);
    const g = b ? { x: b.x - 40, y: b.y - 40, width: b.w + 80, height: b.h + 80 } : Object.assign({ width: 500, height: 400 }, rvcPlace(500, 400));
    rvcAdd(Object.assign({ id: rvcId(), type: 'group', label: 'Group' }, g));
  }
  async function rvcRenameGroup(n) { const v = await rvPrompt('Group name', n.label || '', 'Name'); if (v === null || v === undefined) return; rvcSnapshot(); n.label = v; rvcRender(); rvcSave(); }
  async function rvcEdgeLabel(e) { const v = await rvPrompt('Arrow label', e.label || '', 'Label'); if (v === null || v === undefined) return; rvcSnapshot(); if (v) e.label = v; else delete e.label; rvcRender(); rvcSave(); }
  function rvcDelete() {
    if (!rvc.sel.size && !rvc.selEdge) return;
    rvcSnapshot();
    if (rvc.sel.size) {
      rvc.data.nodes = rvc.data.nodes.filter(n => !rvc.sel.has(n.id));
      rvc.data.edges = (rvc.data.edges || []).filter(e => !rvc.sel.has(e.fromNode) && !rvc.sel.has(e.toNode));
    }
    if (rvc.selEdge) rvc.data.edges = (rvc.data.edges || []).filter(e => e.id !== rvc.selEdge);
    rvc.sel = new Set(); rvc.selEdge = null; rvcRender(); rvcSave();
  }
  function rvcCopy() {
    const nodes = rvc.data.nodes.filter(n => rvc.sel.has(n.id)); if (!nodes.length) return false;
    rvc.clip = JSON.stringify({ nodes, edges: (rvc.data.edges || []).filter(e => rvc.sel.has(e.fromNode) && rvc.sel.has(e.toNode)) });
    return true;
  }
  function rvcPaste(offset) {
    if (!rvc.clip) return;
    const c = JSON.parse(rvc.clip), map = {};
    rvcSnapshot();
    c.nodes.forEach(n => { map[n.id] = rvcId(); n.id = map[n.id]; n.x += offset; n.y += offset; rvc.data.nodes.push(n); });
    c.edges.forEach(e => { e.id = rvcId(); e.fromNode = map[e.fromNode]; e.toNode = map[e.toNode]; rvc.data.edges.push(e); });
    rvc.sel = new Set(Object.values(map)); rvc.selEdge = null;
    rvc.clip = JSON.stringify({ nodes: c.nodes, edges: c.edges });
    rvcRender(); rvcSave();
  }

  // ---------- Pointer & keyboard ----------
  function rvcWire(root) {
    let drag = null;
    const nodeAt = t => { const el = t.closest('.rvc-node'); return el ? rvcNode(el.dataset.id) : null; };
    root.addEventListener('pointerdown', e => {
      if (e.target.closest('.rvc-controls,.rvc-toolbar,.rvc-seltools')) return;
      if (rvc.editing && e.target.closest('.rvc-node.is-editing')) return;
      root.focus({ preventScroll: true });
      const [wx, wy] = rvcToWorld(e.clientX, e.clientY);
      const base = { sx: e.clientX, sy: e.clientY, wx, wy, moved: false };
      if (e.button === 1 || rvc.space) { drag = Object.assign(base, { kind: 'pan', vx: rvc.view.x, vy: rvc.view.y }); }
      else if (e.button !== 0) return;
      else if (e.target.closest('.rvc-dot')) {
        const n = nodeAt(e.target), side = e.target.closest('.rvc-dot').dataset.side;
        drag = Object.assign(base, { kind: 'connect', from: n, side });
      } else if (e.target.closest('.rvc-resize')) {
        const n = nodeAt(e.target); drag = Object.assign(base, { kind: 'resize', node: n, w: n.width, hgt: n.height });
      } else if (e.target.closest('.rvc-edge')) {
        rvcEndEdit(); rvc.selEdge = e.target.closest('.rvc-edge').dataset.edge; rvc.sel = new Set(); rvcRender(); return;
      } else if (nodeAt(e.target)) {
        rvcEndEdit();
        const n = nodeAt(e.target);
        if (e.shiftKey) { rvc.sel.has(n.id) ? rvc.sel.delete(n.id) : rvc.sel.add(n.id); }
        else if (!rvc.sel.has(n.id)) rvc.sel = new Set([n.id]);
        rvc.selEdge = null;
        // Moving a group moves everything inside it.
        const moving = new Set(rvc.sel);
        rvc.data.nodes.filter(g => g.type === 'group' && moving.has(g.id)).forEach(g => rvc.data.nodes.forEach(m => {
          if (m.x >= g.x && m.y >= g.y && m.x + m.width <= g.x + g.width && m.y + m.height <= g.y + g.height) moving.add(m.id);
        }));
        drag = Object.assign(base, { kind: 'move', start: [...moving].map(id => { const m = rvcNode(id); return [m, m.x, m.y]; }) });
        rvcRender();
      } else {
        rvcEndEdit();
        drag = Object.assign(base, { kind: 'marquee', add: e.shiftKey ? new Set(rvc.sel) : new Set() });
        if (!e.shiftKey) { rvc.sel = new Set(); rvc.selEdge = null; rvcRender(); }
      }
      root.setPointerCapture(e.pointerId);
    });
    root.addEventListener('pointermove', e => {
      if (!drag) return;
      const dx = e.clientX - drag.sx, dy = e.clientY - drag.sy;
      if (!drag.moved && Math.hypot(dx, dy) < 3) return;
      if (!drag.moved && (drag.kind === 'move' || drag.kind === 'resize')) rvcSnapshot();
      drag.moved = true;
      const z = rvc.view.zoom, [wx, wy] = rvcToWorld(e.clientX, e.clientY);
      if (drag.kind === 'pan') { rvc.view.x = drag.vx + dx; rvc.view.y = drag.vy + dy; rvcApplyView(); }
      else if (drag.kind === 'move') {
        const snap = v => e.altKey ? v : Math.round(v / 10) * 10;
        drag.start.forEach(([m, x0, y0]) => { m.x = snap(x0 + dx / z); m.y = snap(y0 + dy / z); const el = rvc.els.get(m.id); if (el) { el.style.left = m.x + 'px'; el.style.top = m.y + 'px'; } });
        rvcRenderEdges(); rvcSelTools();
      } else if (drag.kind === 'resize') {
        const n = drag.node; n.width = Math.max(80, Math.round(drag.w + dx / z)); n.height = Math.max(40, Math.round(drag.hgt + dy / z));
        const el = rvc.els.get(n.id); el.style.width = n.width + 'px'; el.style.height = n.height + 'px';
        rvcRenderEdges(); rvcSelTools();
      } else if (drag.kind === 'connect') {
        const p1 = rvcSidePoint(drag.from, drag.side);
        const tgtEl = document.elementFromPoint(e.clientX, e.clientY), tgt = tgtEl && tgtEl.closest('.rvc-node') ? rvcNode(tgtEl.closest('.rvc-node').dataset.id) : null;
        const s2 = tgt && tgt !== drag.from ? rvcNearestSide(tgt, wx, wy) : null;
        const p2 = s2 ? rvcSidePoint(tgt, s2) : [wx, wy];
        const tmp = root.querySelector('.rvc-temp-edge'); tmp.hidden = false; tmp.setAttribute('d', rvcCurve(p1, drag.side, p2, s2 || '').d);
      } else if (drag.kind === 'marquee') {
        const r = root.getBoundingClientRect(), mq = root.querySelector('.rvc-marquee');
        const x = Math.min(e.clientX, drag.sx) - r.left, y = Math.min(e.clientY, drag.sy) - r.top;
        Object.assign(mq.style, { left: x + 'px', top: y + 'px', width: Math.abs(dx) + 'px', height: Math.abs(dy) + 'px' }); mq.hidden = false;
        const x1 = Math.min(wx, drag.wx), y1 = Math.min(wy, drag.wy), x2 = Math.max(wx, drag.wx), y2 = Math.max(wy, drag.wy);
        rvc.sel = new Set(drag.add);
        rvc.data.nodes.forEach(n => { if (n.x < x2 && n.x + n.width > x1 && n.y < y2 && n.y + n.height > y1) rvc.sel.add(n.id); });
        rvc.els.forEach((el, id) => el.classList.toggle('is-selected', rvc.sel.has(id)));
      }
    });
    root.addEventListener('pointerup', e => {
      if (!drag) return;
      const d = drag; drag = null;
      root.querySelector('.rvc-marquee').hidden = true;
      if (d.kind === 'connect') {
        root.querySelector('.rvc-temp-edge').hidden = true;
        if (!d.moved) return;
        const [wx, wy] = rvcToWorld(e.clientX, e.clientY);
        const tEl = document.elementFromPoint(e.clientX, e.clientY);
        let tgt = tEl && tEl.closest('.rvc-node') ? rvcNode(tEl.closest('.rvc-node').dataset.id) : null;
        if (tgt === d.from) return;
        rvcSnapshot();
        // Dropping on empty space makes a new card there, already connected.
        if (!tgt) { tgt = Object.assign({ id: rvcId(), type: 'text', text: '', width: 250, height: 60 }, { x: Math.round(wx - 125), y: Math.round(wy - 30) }); rvc.data.nodes.push(tgt); setTimeout(() => rvcEdit(tgt.id), 0); }
        (rvc.data.edges = rvc.data.edges || []).push({ id: rvcId(), fromNode: d.from.id, fromSide: d.side, toNode: tgt.id, toSide: rvcNearestSide(tgt, wx, wy) });
        rvc.sel = new Set([tgt.id]); rvcRender(); rvcSave(); return;
      }
      if (d.moved && (d.kind === 'move' || d.kind === 'resize')) { rvcRender(); rvcSave(); return; }
      if (d.kind === 'marquee') { rvcRender(); return; }
      if (!d.moved && d.kind === 'move') {
        // A plain click on a link inside a card follows it.
        const a = e.target.closest('[data-target],[data-url],a.rv-ilink');
        if (a && rvc.sel.size === 1) {
          if (a.dataset.url) { const u = a.dataset.url; if (/^(https?|mailto):/i.test(u)) window.open(u, '_blank', 'noopener'); }
          else rvOpenLinkTarget(a.dataset.target || a.dataset.link, e.metaKey && e.altKey);
        }
      }
    });
    root.addEventListener('dblclick', e => {
      if (e.target.closest('.rvc-controls,.rvc-toolbar,.rvc-seltools,.is-editing')) return;
      const edgeEl = e.target.closest('.rvc-edge'); if (edgeEl) { const ed = rvc.data.edges.find(x => x.id === edgeEl.dataset.edge); if (ed) rvcEdgeLabel(ed); return; }
      const n = nodeAt(e.target);
      if (!n) { rvcAddText(rvcToWorld(e.clientX, e.clientY)); return; }
      if (n.type === 'text') rvcEdit(n.id);
      else if (n.type === 'group') rvcRenameGroup(n);
      else if (n.type === 'file' && /\.md$/i.test(n.file || '')) openFile(n.file);
      else if (n.type === 'link' && /^https?:/i.test(n.url || '')) window.open(n.url, '_blank', 'noopener');
    });
    root.addEventListener('wheel', e => {
      if (e.target.closest('.is-editing') || (e.target.closest('.rvc-file-body,.rvc-body') && !(e.ctrlKey || e.metaKey) && (() => { const s = e.target.closest('.rvc-file-body,.rvc-body'); return s.scrollHeight > s.clientHeight; })())) return;
      e.preventDefault();
      if (e.ctrlKey || e.metaKey) rvcZoomAt(Math.exp(-e.deltaY * (e.ctrlKey && !e.metaKey && Math.abs(e.deltaY) < 50 ? 0.01 : 0.0025)), e.clientX, e.clientY);
      else { rvc.view.x -= e.deltaX; rvc.view.y -= e.deltaY; rvcApplyView(); }
    }, { passive: false });
    root.addEventListener('keydown', e => {
      if (rvc.editing || e.target.closest('input,textarea,.cm-editor')) return;
      const mod = e.metaKey || e.ctrlKey;
      if (e.key === ' ') { rvc.space = true; root.classList.add('is-panning'); e.preventDefault(); return; }
      if (e.key === 'Delete' || e.key === 'Backspace') { e.preventDefault(); rvcDelete(); }
      else if (mod && e.key.toLowerCase() === 'z') { e.preventDefault(); rvcUndo(e.shiftKey); }
      else if (mod && e.key.toLowerCase() === 'y') { e.preventDefault(); rvcUndo(true); }
      else if (mod && e.key.toLowerCase() === 'a') { e.preventDefault(); rvc.sel = new Set(rvc.data.nodes.map(n => n.id)); rvcRender(); }
      else if (mod && e.key.toLowerCase() === 'd') { e.preventDefault(); if (rvcCopy()) rvcPaste(30); }
      else if (mod && e.key.toLowerCase() === 'c') { if (rvcCopy()) e.preventDefault(); }
      else if (mod && e.key.toLowerCase() === 'v') { if (rvc.clip) { e.preventDefault(); rvcPaste(40); } }
      else if (e.key === 'Escape') { rvc.sel = new Set(); rvc.selEdge = null; rvcRender(); }
      else if (e.key === 'Enter' && rvc.sel.size === 1) { const n = rvcNode([...rvc.sel][0]); if (n && n.type === 'text') { e.preventDefault(); rvcEdit(n.id); } }
      else if (e.shiftKey && e.code === 'Digit1') { e.preventDefault(); rvcFit(); }
      else if (e.shiftKey && e.code === 'Digit2' && rvc.sel.size) { e.preventDefault(); rvcFit([...rvc.sel].map(rvcNode).filter(Boolean)); }
      else if (!mod && (e.key === '=' || e.key === '+')) rvcZoomAt(1.2);
      else if (!mod && e.key === '-') rvcZoomAt(1 / 1.2);
    });
    root.addEventListener('keyup', e => { if (e.key === ' ') { rvc.space = false; root.classList.remove('is-panning'); } });
    root.addEventListener('blur', () => { rvc.space = false; root.classList.remove('is-panning'); });
    new ResizeObserver(() => rvcSelTools()).observe(root);
  }

  // ---------- Opening canvases ----------
  async function rvcShow(path) {
    rvcBuild();
    if (rvc.path === path && rvc.data) { rvcApplyView(); rvcRender(); rvc.root.focus({ preventScroll: true }); return; }
    rvcEndEdit(); rvcFlush();
    rvc.path = path; rvc.data = { nodes: [], edges: [] }; rvc.sel = new Set(); rvc.selEdge = null; rvc.undo = []; rvc.redo = [];
    rvc.els.forEach(el => el.remove()); rvc.els.clear(); rvcRender();
    let d;
    try {
      const r = await rvJson('/api/canvas?path=' + encodeURIComponent(path));
      d = JSON.parse(r.content || '{}');
    } catch (e) { rvToast('Could not open canvas: ' + e.message, true); return; }
    if (rvc.path !== path) return;
    d.nodes = Array.isArray(d.nodes) ? d.nodes.filter(n => n && n.id) : []; d.edges = Array.isArray(d.edges) ? d.edges.filter(e => e && e.id) : [];
    d.nodes.forEach(n => { ['x', 'y'].forEach(k => n[k] = +n[k] || 0); n.width = +n.width || 250; n.height = +n.height || 60; });
    rvc.data = d;
    const saved = (() => { try { return JSON.parse(localStorage.getItem('rv-canvas-view:' + path)); } catch (_) { return null; } })();
    requestAnimationFrame(() => { if (saved && saved.zoom) { rvc.view = saved; rvcApplyView(); } else rvcFit(); rvcRender(); rvc.root.focus({ preventScroll: true }); });
  }
  async function rvNewCanvas() {
    let folder = '';
    if (rvSettings.canvasLocation === 'current' && currentFile && currentFile.includes('/')) folder = currentFile.split('/').slice(0, -1).join('/') + '/';
    try {
      const r = await rvJson('/api/canvas?path=' + encodeURIComponent(folder + 'Untitled.canvas'), { method: 'POST', body: JSON.stringify({ nodes: [], edges: [] }), headers: { 'Content-Type': 'application/json' } });
      await rvLoadCanvases(); renderSidebar(files);
      rvOpenCanvasFile(r.path);
    } catch (e) { rvToast('Could not create canvas: ' + e.message, true); }
  }
  function rvOpenCanvasFile(path) {
    let t = tabs.find(x => x.type === 'canvas' && x.file === path);
    if (!t) {
      const cur = rvActiveTab();
      if (cur && (cur.type === 'new' || (cur.type === 'canvas' && !cur.file))) t = cur;
      else { tabCounter++; t = { id: 'tab-' + tabCounter }; tabs.push(t); }
      Object.assign(t, { type: 'canvas', file: path, title: baseName(path).replace(/\.canvas$/, ''), icon: 'dashboard' });
    }
    activateTab(t.id);
  }
  // Every "canvas" entry point (New canvas, ribbon, command) now creates a real canvas file.
  rvOpenCanvasTab = rvNewCanvas;
  var _rvcActivate = activateTab;
  activateTab = function (id) {
    const t = tabs.find(x => x.id === id);
    if (rvc.editing) rvcEndEdit();
    const r = _rvcActivate(id);
    if (t && t.type === 'canvas') {
      if (t.file) rvcShow(t.file);
      else { rvcBuild(); rvc.path = null; rvc.data = { nodes: [], edges: [] }; rvcRender(); }
      $('status-file').textContent = t.file || 'Canvas';
    } else rvcFlush();
    return r;
  };
  // Explorer: canvases appear alongside notes and open in a canvas tab.
  var _rvcSidebar = renderSidebar;
  renderSidebar = function (list) {
    const r = _rvcSidebar((list || []).concat(rvCanvases.filter(c => !(list || []).includes(c))));
    document.querySelectorAll('#sidebar .sidebar-file[data-file$=".canvas"]').forEach(b => {
      if (!b.querySelector('.rv-file-badge')) b.insertAdjacentHTML('beforeend', '<span class="rv-file-badge">CANVAS</span>');
      const t = rvActiveTab(); b.classList.toggle('rv-canvas-active', !!(t && t.type === 'canvas' && t.file === b.dataset.file));
    });
    return r;
  };
  var _rvcOpen = openFile;
  openFile = async function (path) {
    if (/\.canvas$/i.test(path || '')) { rvOpenCanvasFile(path); return; }
    return _rvcOpen.apply(this, arguments);
  };
  window._openFile = openFile;
  var _rvcLoad = loadFiles;
  loadFiles = async function () { await rvLoadCanvases(); return _rvcLoad.apply(this, arguments); };
  cmdCommands.push({ id: 'new-canvas', label: 'Create new canvas', icon: 'dashboard', hotkey: '', action: rvNewCanvas });
  rvLoadCanvases().then(() => renderSidebar(files));

  // ================= KEEP THE PAGE IN STEP WITH THE SERVER =================
  // A tab left open across a rebuild keeps running old code; offer a reload. Also say when the
  // server is unreachable, since nothing can be saved then.
  (function rvWatchServer() {
    let notice = null, down = false;
    const show = (text, reload) => {
      if (!notice) { notice = h('div', 'rv-server-notice'); document.body.appendChild(notice); }
      notice.innerHTML = '<span class="material-symbols-outlined">' + (reload ? 'system_update' : 'cloud_off') + '</span><span>' + esc(text) + '</span>';
      if (reload) {
        const b = h('button', 'rv-server-reload', 'Reload'); b.type = 'button';
        b.onclick = async () => { try { if (dirty) await saveFile(); if (rvBEditor) rvBEditor.flush(); rvcFlush(); } catch (_) {} setTimeout(() => location.reload(), 300); };
        notice.appendChild(b);
      }
      notice.hidden = false;
    };
    const hide = () => { if (notice) notice.hidden = true; };
    async function check() {
      try {
        const r = await fetch('/api/vault-info', { cache: 'no-store' });
        const d = await r.json();
        if (down) { down = false; hide(); }
        if (d.build && window.RV_BUILD && !window.RV_BUILD.startsWith('__') && d.build !== window.RV_BUILD) show('rust-vault was updated. Reload to use the new version.', true);
      } catch (_) { down = true; show('The rust-vault server is not running. Changes cannot be saved until it is back.', false); }
    }
    setInterval(check, 15000);
    window.addEventListener('focus', check);
    document.addEventListener('visibilitychange', () => { if (!document.hidden) check(); });
  })();

  // The editor shows front matter as properties inside the note; the separate
  // properties panel above it would duplicate that, so it is hidden while editing with Live Preview.
  function rvSyncPropsPanel() {
    const shell = $('desktop-shell'); if (!shell) return;
    const cur = document.querySelector('.view-mode-btn[aria-pressed="true"]');
    const reading = cur && cur.dataset.viewMode === 'preview';
    shell.classList.toggle('rv-props-in-note', !!rvLive && !reading);
  }
  document.addEventListener('click', e => { if (e.target.closest('[data-view-mode]')) setTimeout(rvSyncPropsPanel, 0); });
  var _rvPropsOpen = openFile;
  openFile = async function () { const r = await _rvPropsOpen.apply(this, arguments); rvSyncPropsPanel(); return r; };
  window._openFile = openFile;
  rvSyncPropsPanel();

  // ---------- Base formula language ----------
  // Expressions like: file.hasTag("book") && status != "done", price / pages, if(done, "✓", "")
  var RVX = (function () {
    const OPS = ['&&', '||', '==', '!=', '>=', '<=', '>', '<', '+', '-', '*', '/', '%', '!', '(', ')', '[', ']', ',', '.'];
    function tokenize(src) {
      const out = []; let i = 0;
      while (i < src.length) {
        const c = src[i];
        if (/\s/.test(c)) { i++; continue; }
        if (/[0-9]/.test(c) || (c === '.' && /[0-9]/.test(src[i + 1] || ''))) {
          const m = /^\d*\.?\d+(?:[eE][+-]?\d+)?/.exec(src.slice(i)); out.push({ t: 'num', v: parseFloat(m[0]) }); i += m[0].length; continue;
        }
        if (c === '"' || c === "'") {
          let j = i + 1, s = '';
          while (j < src.length && src[j] !== c) { if (src[j] === '\\' && j + 1 < src.length) { j++; s += ({ n: '\n', t: '\t' })[src[j]] || src[j]; } else s += src[j]; j++; }
          if (j >= src.length) throw new Error('Unclosed string');
          out.push({ t: 'str', v: s }); i = j + 1; continue;
        }
        if (/[A-Za-z_$\u00C0-\uFFFF]/.test(c)) {
          const m = /^[A-Za-z_$\u00C0-\uFFFF][\w$\u00C0-\uFFFF]*/.exec(src.slice(i));
          out.push({ t: 'id', v: m[0] }); i += m[0].length; continue;
        }
        const op = OPS.find(o => src.startsWith(o, i));
        if (!op) throw new Error('Unexpected "' + c + '"');
        out.push({ t: 'op', v: op }); i += op.length;
      }
      return out;
    }
    const BIN = { '||': 1, '&&': 2, '==': 3, '!=': 3, '<': 4, '>': 4, '<=': 4, '>=': 4, '+': 5, '-': 5, '*': 6, '/': 6, '%': 6 };
    function parse(src) {
      const toks = tokenize(String(src)); let p = 0;
      const peek = () => toks[p], next = () => toks[p++];
      const expect = v => { const t = next(); if (!t || t.v !== v) throw new Error('Expected "' + v + '"'); };
      function primary() {
        const t = next(); if (!t) throw new Error('Unexpected end');
        if (t.t === 'num' || t.t === 'str') return { k: 'lit', v: t.v };
        if (t.t === 'id') {
          if (t.v === 'true' || t.v === 'false') return { k: 'lit', v: t.v === 'true' };
          if (t.v === 'null') return { k: 'lit', v: null };
          return { k: 'id', name: t.v };
        }
        if (t.v === '(') { const e = expr(0); expect(')'); return e; }
        if (t.v === '[') { const items = []; if (!(peek() && peek().v === ']')) { do { items.push(expr(0)); } while (peek() && peek().v === ',' && next()); } expect(']'); return { k: 'list', items }; }
        if (t.v === '!' || t.v === '-') return { k: 'un', op: t.v, a: unary() };
        throw new Error('Unexpected "' + t.v + '"');
      }
      function postfix(e) {
        for (;;) {
          const t = peek();
          if (t && t.v === '.') { next(); const n = next(); if (!n || n.t !== 'id') throw new Error('Expected a name after "."'); e = { k: 'mem', o: e, name: n.v }; }
          else if (t && t.v === '[') { next(); const ix = expr(0); expect(']'); e = { k: 'idx', o: e, i: ix }; }
          else if (t && t.v === '(') { next(); const args = []; if (!(peek() && peek().v === ')')) { do { args.push(expr(0)); } while (peek() && peek().v === ',' && next()); } expect(')'); e = { k: 'call', f: e, args }; }
          else return e;
        }
      }
      function unary() { const t = peek(); if (t && t.t === 'op' && (t.v === '!' || t.v === '-')) { next(); return { k: 'un', op: t.v, a: unary() }; } return postfix(primary()); }
      function expr(min) {
        let left = unary();
        for (;;) {
          const t = peek(); if (!t || t.t !== 'op' || !(t.v in BIN) || BIN[t.v] < min + 1) return left;
          next(); left = { k: 'bin', op: t.v, a: left, b: expr(BIN[t.v]) };
        }
      }
      const e = expr(0);
      if (p < toks.length) throw new Error('Unexpected "' + toks[p].v + '"');
      return e;
    }

    // ---- values ----
    class Link { constructor(path, display) { this.path = path; this.display = display || path.replace(/\.md$/, '').split('/').pop(); } toString() { return this.display; } }
    const isDate = v => v instanceof Date && !isNaN(v);
    const pad = n => String(n).padStart(2, '0');
    function fmtDate(d, f) {
      const map = { YYYY: d.getFullYear(), MM: pad(d.getMonth() + 1), DD: pad(d.getDate()), HH: pad(d.getHours()), mm: pad(d.getMinutes()), ss: pad(d.getSeconds()), M: d.getMonth() + 1, D: d.getDate() };
      return f.replace(/YYYY|MM|DD|HH|mm|ss|M|D/g, k => map[k]);
    }
    function toDate(v) {
      if (isDate(v)) return v;
      if (typeof v === 'number') return new Date(v);
      if (typeof v === 'string' && /^\d{4}-\d{2}-\d{2}/.test(v)) { const d = new Date(v.length === 10 ? v + 'T00:00:00' : v.replace(' ', 'T')); return isNaN(d) ? null : d; }
      return null;
    }
    const DUR = { y: 31536e6, year: 31536e6, years: 31536e6, M: 2592e6, month: 2592e6, months: 2592e6, w: 6048e5, week: 6048e5, weeks: 6048e5, d: 864e5, day: 864e5, days: 864e5, h: 36e5, hour: 36e5, hours: 36e5, m: 6e4, minute: 6e4, minutes: 6e4, s: 1e3, second: 1e3, seconds: 1e3 };
    function duration(v) {
      if (typeof v !== 'string') return null;
      const m = /^\s*(-?\d+(?:\.\d+)?)\s*([A-Za-z]+)\s*$/.exec(v); if (!m || !(m[2] in DUR)) return null;
      return parseFloat(m[1]) * DUR[m[2]];
    }
    const isEmpty = v => v == null || v === '' || (Array.isArray(v) && v.length === 0) || (typeof v === 'object' && !Array.isArray(v) && !isDate(v) && !(v instanceof Link) && Object.keys(v).length === 0);
    const truthy = v => !isEmpty(v) && v !== false && v !== 0;
    const str = v => v == null ? '' : isDate(v) ? fmtDate(v, v.getHours() || v.getMinutes() ? 'YYYY-MM-DD HH:mm' : 'YYYY-MM-DD') : Array.isArray(v) ? v.map(str).join(', ') : String(v);
    const linkText = v => v instanceof Link ? v.path.replace(/\.md$/, '').split('/').pop().toLowerCase() : typeof v === 'string' ? v.replace(/^\[\[|\]\]$/g, '').replace(/\|.*$/, '').replace(/\.md$/, '').split('/').pop().toLowerCase() : null;
    function eq(a, b) {
      const wl = v => typeof v === 'string' && /^\[\[[^\]]+\]\]$/.test(v.trim());
      if (a instanceof Link || b instanceof Link || wl(a) || wl(b)) return linkText(a) === linkText(b);
      const da = isDate(a) ? a : null, db = isDate(b) ? b : null;
      if (da || db) { const x = toDate(a), y = toDate(b); return !!(x && y) && x.getTime() === y.getTime(); }
      if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((x, i) => eq(x, b[i]));
      if (typeof a === 'number' && typeof b === 'string' && b.trim() !== '' && !isNaN(b)) return a === +b;
      if (typeof b === 'number' && typeof a === 'string' && a.trim() !== '' && !isNaN(a)) return +a === b;
      if (a == null || b == null) return (a == null || a === '') && (b == null || b === '');
      return a === b;
    }
    function cmp(a, b) {
      const x = toDate(a), y = toDate(b);
      if ((isDate(a) || isDate(b)) && x && y) return x - y;
      if (typeof a === 'number' && typeof b === 'number') return a - b;
      if (!isNaN(+a) && !isNaN(+b) && a !== '' && b !== '' && a != null && b != null && typeof a !== 'boolean') return +a - +b;
      return str(a).localeCompare(str(b), undefined, { numeric: true, sensitivity: 'base' });
    }
    function arith(op, a, b) {
      if (op === '+' || op === '-') {
        if (isDate(a)) { const d = duration(b) ?? (typeof b === 'number' ? b : null); if (d != null) return new Date(a.getTime() + (op === '+' ? d : -d)); if (op === '-' && toDate(b)) return a - toDate(b); }
        if (op === '+' && (typeof a === 'string' || typeof b === 'string')) return str(a) + str(b);
        if (op === '+' && Array.isArray(a)) return a.concat(b);
      }
      const x = Number(a), y = Number(b);
      if (a == null || b == null || isNaN(x) || isNaN(y)) return null;
      return op === '+' ? x + y : op === '-' ? x - y : op === '*' ? x * y : op === '/' ? (y === 0 ? null : x / y) : x % y;
    }

    // ---- evaluation ----
    // ctx: { row, rows, formulas: {name: source}, thisRow, resolve(linktext) -> path|null }
    function fileObj(row, ctx) {
      if (!row) return null;
      const path = row.path, name = path.split('/').pop();
      return {
        __file: row, name, basename: name.replace(/\.[^.]+$/, ''), path, ext: (name.match(/\.([^.]+)$/) || [, ''])[1],
        folder: path.includes('/') ? path.split('/').slice(0, -1).join('/') : '', size: row.size || 0,
        ctime: row.ctime ? new Date(row.ctime) : null, mtime: row.mtime ? new Date(row.mtime) : null,
        tags: (row.tags || []).map(t => '#' + t), links: (row.links || []).map(p => new Link(p)), backlinks: (row.backlinks || []).map(p => new Link(p)),
        properties: row.properties || {},
      };
    }
    function fileMethod(f, name, args, ctx) {
      const row = f.__file;
      if (name === 'hasTag') { const tags = (row.tags || []).map(t => t.toLowerCase()); return args.some(a => { const t = str(a).replace(/^#/, '').toLowerCase(); return tags.some(x => x === t || x.startsWith(t + '/')); }); }
      if (name === 'inFolder') { const want = str(args[0]).replace(/^\/+|\/+$/g, ''); return want === '' || f.folder === want || f.folder.startsWith(want + '/'); }
      if (name === 'hasLink') { const want = args[0] instanceof Link ? args[0].path : (ctx.resolve && ctx.resolve(str(args[0]))) || str(args[0]); const t = linkText(want); return (row.links || []).some(p => p === want || linkText(p) === t); }
      if (name === 'hasProperty') return Object.prototype.hasOwnProperty.call(row.properties || {}, str(args[0]));
      if (name === 'asLink') return new Link(row.path, args[0] != null ? str(args[0]) : undefined);
      throw new Error('file.' + name + '() is not a function');
    }
    function method(v, name, args) {
      if (name === 'isEmpty') return isEmpty(v);
      if (name === 'toString') return str(v);
      if (name === 'isTruthy') return truthy(v);
      if (v == null) return null;
      if (Array.isArray(v)) {
        const has = x => v.some(y => eq(y, x) || (typeof y === 'string' && typeof x === 'string' && y.replace(/^#/, '') === x.replace(/^#/, '')));
        switch (name) {
          case 'contains': return has(args[0]);
          case 'containsAll': return args.every(has);
          case 'containsAny': return args.some(has);
          case 'join': return v.map(str).join(args.length ? str(args[0]) : ', ');
          case 'sort': return v.slice().sort(cmp);
          case 'reverse': return v.slice().reverse();
          case 'unique': return v.filter((x, i) => v.findIndex(y => eq(x, y)) === i);
          case 'flat': return v.flat();
          case 'slice': return v.slice(args[0], args[1]);
          case 'filled': return v.filter(x => !isEmpty(x));
        }
        const nums = v.map(x => typeof x === 'number' ? x : (typeof x === 'string' && x.trim() !== '' && !isNaN(x) ? +x : null)).filter(x => x != null);
        switch (name) {
          case 'sum': return nums.reduce((a, b) => a + b, 0);
          case 'mean': case 'average': return nums.length ? nums.reduce((a, b) => a + b, 0) / nums.length : null;
          case 'median': { if (!nums.length) return null; const o = nums.slice().sort((a, b) => a - b), m = o.length >> 1; return o.length % 2 ? o[m] : (o[m - 1] + o[m]) / 2; }
          case 'min': return v.length ? v.filter(x => !isEmpty(x)).reduce((m, x) => m == null || cmp(x, m) < 0 ? x : m, null) : null;
          case 'max': return v.length ? v.filter(x => !isEmpty(x)).reduce((m, x) => m == null || cmp(x, m) > 0 ? x : m, null) : null;
        }
      }
      if (isDate(v)) {
        switch (name) {
          case 'format': return fmtDate(v, args.length ? str(args[0]) : 'YYYY-MM-DD');
          case 'date': return new Date(v.getFullYear(), v.getMonth(), v.getDate());
          case 'time': return fmtDate(v, 'HH:mm:ss');
          case 'relative': { const d = Date.now() - v.getTime(), a = Math.abs(d), u = [[31536e6, 'year'], [2592e6, 'month'], [864e5, 'day'], [36e5, 'hour'], [6e4, 'minute']].find(([ms]) => a >= ms) || [1e3, 'second']; const n = Math.round(a / u[0]); return d >= 0 ? n + ' ' + u[1] + (n === 1 ? '' : 's') + ' ago' : 'in ' + n + ' ' + u[1] + (n === 1 ? '' : 's'); }
        }
      }
      if (typeof v === 'number') {
        switch (name) {
          case 'toFixed': return v.toFixed(args[0] || 0);
          case 'round': { const k = Math.pow(10, args[0] || 0); return Math.round(v * k) / k; }
          case 'floor': return Math.floor(v);
          case 'ceil': return Math.ceil(v);
          case 'abs': return Math.abs(v);
        }
      }
      const s = str(v);
      switch (name) {
        case 'contains': return s.toLowerCase().includes(str(args[0]).toLowerCase());
        case 'containsAll': return args.every(a => s.toLowerCase().includes(str(a).toLowerCase()));
        case 'containsAny': return args.some(a => s.toLowerCase().includes(str(a).toLowerCase()));
        case 'startsWith': return s.toLowerCase().startsWith(str(args[0]).toLowerCase());
        case 'endsWith': return s.toLowerCase().endsWith(str(args[0]).toLowerCase());
        case 'lower': return s.toLowerCase();
        case 'upper': return s.toUpperCase();
        case 'title': return s.replace(/\b\w/g, c => c.toUpperCase());
        case 'trim': return s.trim();
        case 'replace': return s.split(str(args[0])).join(str(args[1]));
        case 'split': return s.split(args.length ? str(args[0]) : ',').map(x => x.trim());
        case 'slice': return s.slice(args[0], args[1]);
      }
      throw new Error('.' + name + '() is not available here');
    }
    function prop(v, name, ctx) {
      if (v == null) return null;
      if (v.__file) return name in v ? v[name] : null;
      if (v.__this) return name === 'file' ? v.file : v.props ? v.props[name] ?? null : null;
      if (v.__note) return v.props[name] ?? null;
      if (v.__formula) return evalFormula(name, ctx);
      if (name === 'length' && (Array.isArray(v) || typeof v === 'string')) return v.length;
      if (isDate(v)) { const m = { year: v.getFullYear(), month: v.getMonth() + 1, day: v.getDate(), hour: v.getHours(), minute: v.getMinutes() }; if (name in m) return m[name]; }
      if (v instanceof Link) return name === 'path' ? v.path : name === 'display' ? v.display : null;
      if (typeof v === 'object' && !Array.isArray(v)) return v[name] ?? null;
      return null;
    }
    function evalFormula(name, ctx) {
      const src = ctx.formulas && ctx.formulas[name]; if (src == null) return null;
      ctx.stack = ctx.stack || [];
      if (ctx.stack.includes(name)) throw new Error('Formula "' + name + '" refers to itself');
      ctx.stack.push(name);
      try { return ev(compile(src), ctx); } finally { ctx.stack.pop(); }
    }
    const GLOBALS = {
      if: (a, ctx) => truthy(ev(a[0], ctx)) ? (a[1] ? ev(a[1], ctx) : null) : (a[2] ? ev(a[2], ctx) : null),
    };
    const FUNCS = {
      now: () => new Date(),
      today: () => { const d = new Date(); return new Date(d.getFullYear(), d.getMonth(), d.getDate()); },
      date: a => toDate(a[0]),
      number: a => { if (typeof a[0] === 'boolean') return a[0] ? 1 : 0; if (isDate(a[0])) return a[0].getTime(); const n = parseFloat(a[0]); return isNaN(n) ? null : n; },
      string: a => str(a[0]),
      list: a => Array.isArray(a[0]) ? a[0] : a[0] == null ? [] : [a[0]],
      link: a => new Link(str(a[0]), a[1] != null ? str(a[1]) : undefined),
      min: a => { const v = a.flat().filter(x => x != null); return v.length ? v.reduce((m, x) => cmp(x, m) < 0 ? x : m) : null; },
      max: a => { const v = a.flat().filter(x => x != null); return v.length ? v.reduce((m, x) => cmp(x, m) > 0 ? x : m) : null; },
      duration: a => duration(str(a[0])),
    };
    function ev(n, ctx) {
      switch (n.k) {
        case 'lit': return n.v;
        case 'list': return n.items.map(x => ev(x, ctx));
        case 'id':
          if (n.name === 'file') return fileObj(ctx.row, ctx);
          if (n.name === 'note') return { __note: true, props: (ctx.row && ctx.row.properties) || {} };
          if (n.name === 'formula') return { __formula: true };
          if (ctx.vars && Object.prototype.hasOwnProperty.call(ctx.vars, n.name)) return ctx.vars[n.name];
          if (n.name === 'this') return ctx.thisRow ? { __this: true, file: fileObj(ctx.thisRow, ctx), props: ctx.thisRow.properties || {} } : null;
          return ctx.row && ctx.row.properties ? ctx.row.properties[n.name] ?? null : null;
        case 'mem': return prop(ev(n.o, ctx), n.name, ctx);
        case 'idx': { const o = ev(n.o, ctx), i = ev(n.i, ctx); if (o == null) return null; if (Array.isArray(o)) return o[i < 0 ? o.length + i : i] ?? null; return prop(o, str(i), ctx); }
        case 'un': { const a = ev(n.a, ctx); return n.op === '!' ? !truthy(a) : arith('-', 0, a); }
        case 'bin': {
          if (n.op === '&&') return truthy(ev(n.a, ctx)) && truthy(ev(n.b, ctx));
          if (n.op === '||') return truthy(ev(n.a, ctx)) || truthy(ev(n.b, ctx));
          const a = ev(n.a, ctx), b = ev(n.b, ctx);
          switch (n.op) {
            case '==': return eq(a, b);
            case '!=': return !eq(a, b);
            case '<': return a != null && b != null && cmp(a, b) < 0;
            case '>': return a != null && b != null && cmp(a, b) > 0;
            case '<=': return a != null && b != null && cmp(a, b) <= 0;
            case '>=': return a != null && b != null && cmp(a, b) >= 0;
            default: return arith(n.op, a, b);
          }
        }
        case 'call': {
          if (n.f.k === 'id') {
            if (GLOBALS[n.f.name]) return GLOBALS[n.f.name](n.args, ctx);
            if (FUNCS[n.f.name]) return FUNCS[n.f.name](n.args.map(a => ev(a, ctx)), ctx);
            throw new Error(n.f.name + '() is not a function');
          }
          if (n.f.k === 'mem') {
            const obj = ev(n.f.o, ctx), args = n.args.map(a => ev(a, ctx));
            if (obj && obj.__file) return fileMethod(obj, n.f.name, args, ctx);
            return method(obj, n.f.name, args);
          }
          throw new Error('Not a function');
        }
      }
      return null;
    }
    const cache = new Map();
    function compile(src) {
      let c = cache.get(src);
      if (!c) { try { c = { ast: parse(src) }; } catch (e) { c = { err: e }; } cache.set(src, c); if (cache.size > 2000) cache.delete(cache.keys().next().value); }
      if (c.err) throw c.err;
      return c.ast;
    }
    function evaluate(src, ctx) { return ev(compile(src), ctx); }
    function check(src) { try { compile(src); return null; } catch (e) { return e.message; } }
    // Filter trees: a string expression, or { and | or | not: [ ... ] }.
    function test(filter, ctx) {
      if (filter == null || filter === '') return true;
      if (typeof filter === 'string') { try { return truthy(evaluate(filter, ctx)); } catch (_) { return false; } }
      if (Array.isArray(filter)) return filter.every(f => test(f, ctx));
      if (filter.and) return (filter.and || []).every(f => test(f, ctx));
      if (filter.or) return !filter.or.length || filter.or.some(f => test(f, ctx));
      if (filter.not) return !(filter.not || []).some(f => test(f, ctx));
      return true;
    }
    return { parse, evaluate, check, test, Link, str, cmp, eq, isEmpty, isDate, toDate, fmtDate, fileObj };
  })();

  // ================= BASES (.base files) =================
  // A base is a YAML file describing views over the vault's notes: filters, formulas, property
  // columns, sort and group. Views render as a table, cards or a list. Editing a cell writes the
  // value into that note's front matter.
  const besc = v => esc(String(v == null ? '' : v));
  var rvBases = [];
  async function rvLoadBases() { try { rvBases = await rvJson('/api/bases'); } catch (_) { rvBases = []; } }
  var rvNotesMeta = null, rvNotesMetaAt = 0;
  async function rvGetNotesMeta(force) {
    if (!rvNotesMeta || force || Date.now() - rvNotesMetaAt > 5000) { rvNotesMeta = await rvJson('/api/notes-meta'); rvNotesMetaAt = Date.now(); }
    return rvNotesMeta;
  }
  const RVB_FILE_PROPS = [['file.name', 'file name'], ['file.basename', 'file base name'], ['file.path', 'file path'], ['file.folder', 'folder'], ['file.ext', 'extension'],
    ['file.size', 'file size'], ['file.ctime', 'created time'], ['file.mtime', 'modified time'], ['file.tags', 'file tags'], ['file.links', 'links'], ['file.backlinks', 'backlinks']];
  const RVB_LAYOUTS = { table: ['table', 'Table'], cards: ['grid_view', 'Cards'], list: ['list', 'List'], map: ['map', 'Map'] };
  // Property ids: "file.x", "formula.x", or a note property ("status"; "note.status" is accepted too).
  const rvbNorm = id => String(id || '').replace(/^note\./, '');
  const rvbExprFor = id => { id = rvbNorm(id); return /^(file|formula)\.[A-Za-z_$][\w$]*$/.test(id) || /^[A-Za-z_$][\w$]*$/.test(id) ? id : 'note[' + JSON.stringify(id) + ']'; };
  function rvbLabel(base, id) {
    id = rvbNorm(id);
    const p = base.properties && (base.properties[id] || base.properties['note.' + id]);
    if (p && p.displayName) return p.displayName;
    const f = RVB_FILE_PROPS.find(x => x[0] === id); if (f) return f[1];
    return id.replace(/^formula\./, '');
  }
  function rvbValue(row, id, ctx) {
    id = rvbNorm(id);
    try { return RVX.evaluate(rvbExprFor(id), Object.assign({}, ctx, { row })); } catch (e) { return { __error: e.message }; }
  }

  // ---------- state ----------
  const rvbState = new WeakMap(); // host element -> state
  function rvbView(st) { const vs = st.data.views || (st.data.views = []); if (!vs.length) vs.push({ type: 'table', name: 'Table' }); if (st.viewIdx >= vs.length) st.viewIdx = 0; return vs[st.viewIdx]; }
  function rvbSave(st) {
    if (!st.path) return; // embedded bases only change in memory
    clearTimeout(st.saveTimer);
    st.saveTimer = setTimeout(async () => {
      try { await rvJson('/api/base?path=' + encodeURIComponent(st.path), { method: 'PUT', body: JSON.stringify(st.data), headers: { 'Content-Type': 'application/json' } }); rvbSiblings(st); }
      catch (e) { rvToast('Base not saved: ' + e.message, true); }
    }, 300);
  }
  function rvbChange(st, fn) { fn(); rvbSave(st); rvbRender(st); }

  // ---------- query ----------
  function rvbQuery(st, rows) {
    const base = st.data, view = rvbView(st);
    const ctx = { formulas: base.formulas || {}, thisRow: st.thisRow, resolve: t => rvResolveLink(t) };
    let out = rows.filter(r => RVX.test(base.filters, Object.assign({}, ctx, { row: r })) && RVX.test(view.filters, Object.assign({}, ctx, { row: r })));
    const q = (st.search || '').trim().toLowerCase();
    const cols = rvbColumns(st);
    if (q) out = out.filter(r => r.path.toLowerCase().includes(q) || cols.some(c => RVX.str(rvbValue(r, c, ctx)).toLowerCase().includes(q)));
    const sorts = (view.sort || []).filter(s => s && s.property);
    if (sorts.length) {
      // Names sort without their extension, like the file explorer ("2026-12-17" before "2026-12-17 1").
      const key = (r, p) => /^file\.(name|basename)$/.test(rvbNorm(p)) ? r.path.split('/').pop().replace(/\.[^.]+$/, '') : rvbValue(r, p, ctx);
      const keyed = out.map(r => ({ r, k: sorts.map(s => key(r, s.property)) }));
      keyed.sort((a, b) => {
        for (let i = 0; i < sorts.length; i++) {
          const x = a.k[i], y = b.k[i], ex = RVX.isEmpty(x), ey = RVX.isEmpty(y);
          if (ex || ey) { if (ex && ey) continue; return ex ? 1 : -1; } // empty values last
          const c = RVX.cmp(x, y); if (c) return String(sorts[i].direction || 'ASC').toUpperCase() === 'DESC' ? -c : c;
        }
        return a.r.path.localeCompare(b.r.path);
      });
      out = keyed.map(x => x.r);
    }
    const total = out.length;
    const all = out;
    if (view.limit > 0) out = out.slice(0, view.limit);
    return { rows: out, all, total, ctx };
  }
  function rvbColumns(st) {
    const view = rvbView(st);
    const order = (view.order && view.order.length ? view.order : ['file.name']).map(rvbNorm);
    return order.filter((c, i) => order.indexOf(c) === i);
  }
  function rvbAllProps(st, rows) {
    const seen = new Set();
    rows.forEach(r => Object.keys(r.properties || {}).forEach(k => seen.add(k)));
    return {
      file: RVB_FILE_PROPS.map(x => x[0]),
      note: [...seen].sort((a, b) => a.localeCompare(b)),
      formula: Object.keys(st.data.formulas || {}).map(k => 'formula.' + k),
    };
  }

  // ---------- value rendering ----------
  function rvbCell(v, id) {
    if (v && v.__error) return '<span class="rvb-err" title="' + besc(v.__error) + '">Error</span>';
    if (v == null || v === '') return '';
    if (id === 'file.name' || id === 'file.basename') return besc(v);
    if (typeof v === 'boolean') return '<input type="checkbox" class="rvb-check" ' + (v ? 'checked' : '') + ' tabindex="-1">';
    if (v instanceof RVX.Link) return '<a class="rvb-link" data-open="' + besc(v.path) + '">' + besc(v.display) + '</a>';
    if (RVX.isDate(v)) return besc(RVX.str(v));
    if (Array.isArray(v)) return '<span class="rvb-pills">' + v.map(x => '<span class="rvb-pill">' + (x instanceof RVX.Link || typeof x === 'string' && /^\[\[/.test(x) ? rvbCell(x, '') : besc(RVX.str(x))) + '</span>').join('') + '</span>';
    if (typeof v === 'number') return besc(Number.isInteger(v) ? String(v) : String(Math.round(v * 1e4) / 1e4));
    if (typeof v === 'object') return besc(JSON.stringify(v));
    const s = String(v), m = /^\[\[([^\]|#]+)(?:#[^\]|]*)?(?:\|([^\]]+))?\]\]$/.exec(s.trim());
    if (m) { const p = rvResolveLink(m[1].trim()); return '<a class="rvb-link' + (p ? '' : ' rv-unresolved') + '" data-open="' + besc(p || m[1].trim()) + '">' + besc((m[2] || m[1]).trim()) + '</a>'; }
    if (/^https?:\/\/\S+$/.test(s)) return '<a class="rvb-link" data-url="' + besc(s) + '">' + besc(s.replace(/^https?:\/\//, '')) + '</a>';
    return besc(s);
  }
  // ---------- summaries (footer row of a table) ----------
  const RVB_SUMMARIES = {
    Sum: v => rvbNums(v).reduce((a, b) => a + b, 0),
    Average: v => { const n = rvbNums(v); return n.length ? n.reduce((a, b) => a + b, 0) / n.length : null; },
    Median: v => { const n = rvbNums(v).sort((a, b) => a - b), m = n.length >> 1; return !n.length ? null : n.length % 2 ? n[m] : (n[m - 1] + n[m]) / 2; },
    Min: v => { const n = rvbNums(v); return n.length ? Math.min(...n) : null; },
    Max: v => { const n = rvbNums(v); return n.length ? Math.max(...n) : null; },
    Range: v => { const n = rvbNums(v); return n.length ? Math.max(...n) - Math.min(...n) : null; },
    Stddev: v => { const n = rvbNums(v); if (!n.length) return null; const m = n.reduce((a, b) => a + b, 0) / n.length; return Math.sqrt(n.reduce((a, b) => a + (b - m) * (b - m), 0) / n.length); },
    Earliest: v => { const d = rvbDates(v); return d.length ? new Date(Math.min(...d.map(x => x.getTime()))) : null; },
    Latest: v => { const d = rvbDates(v); return d.length ? new Date(Math.max(...d.map(x => x.getTime()))) : null; },
    'Date range': v => { const d = rvbDates(v).map(x => x.getTime()); if (!d.length) return null; const days = Math.round((Math.max(...d) - Math.min(...d)) / 864e5); return days + ' day' + (days === 1 ? '' : 's'); },
    Checked: v => v.filter(x => x === true).length,
    Unchecked: v => v.filter(x => x !== true).length,
    Empty: v => v.filter(x => RVX.isEmpty(x)).length,
    Filled: v => v.filter(x => !RVX.isEmpty(x)).length,
    Unique: v => new Set(v.filter(x => !RVX.isEmpty(x)).map(x => RVX.str(x).toLowerCase())).size,
  };
  const RVB_SUMMARY_LABELS = { Stddev: 'Std. dev.' };
  const rvbNums = v => v.map(x => typeof x === 'number' ? x : typeof x === 'string' && x.trim() !== '' && !isNaN(x) ? +x : null).filter(x => x != null && isFinite(x));
  const rvbDates = v => v.map(x => RVX.toDate(x)).filter(Boolean);
  function rvbSummary(st, id, rows) {
    const view = rvbView(st), sums = view.summaries || {};
    const name = sums[id] || sums['note.' + id]; if (!name) return null;
    const values = rows.map(r => rvbValue(r, id, st.ctx)).map(v => v && v.__error ? null : v);
    let val;
    try {
      if (RVB_SUMMARIES[name]) val = RVB_SUMMARIES[name](values);
      else { const src = (st.data.summaries || {})[name]; if (src == null) return { name, val: { __error: 'Unknown summary "' + name + '"' } }; val = RVX.evaluate(src, Object.assign({}, st.ctx, { row: null, vars: { values } })); }
    } catch (e) { val = { __error: e.message }; }
    return { name, val };
  }
  function rvbSummaryMenu(st, td) {
    const id = td.dataset.col, view = rvbView(st);
    const set = name => rvbChange(st, () => { view.summaries = Object.assign({}, view.summaries); if (name) view.summaries[id] = name; else delete view.summaries[id]; if (!Object.keys(view.summaries).length) delete view.summaries; });
    const cur = (view.summaries || {})[id];
    const items = [{ icon: 'block', label: 'None', check: !cur, run: () => set(null) }, '-'];
    Object.keys(RVB_SUMMARIES).forEach(n => items.push({ icon: 'functions', label: RVB_SUMMARY_LABELS[n] || n, check: cur === n, run: () => set(n) }));
    const custom = Object.keys(st.data.summaries || {});
    if (custom.length) { items.push('-'); custom.forEach(n => items.push({ icon: 'function', label: n, check: cur === n, run: () => set(n) })); }
    items.push('-', { icon: 'add', label: 'Custom summary formula…', run: async () => {
      const name = await rvPrompt('Summary name', '', 'e.g. Total pages'); if (!name) return;
      const src = await rvPrompt('Formula for “' + name + '” (the column’s values are in “values”)', 'values.sum()', 'e.g. values.filled().length'); if (src == null) return;
      const err = RVX.check(src); if (err) rvToast('Formula has an error: ' + err, true);
      rvbChange(st, () => { st.data.summaries = Object.assign({}, st.data.summaries, { [name]: src }); view.summaries = Object.assign({}, view.summaries, { [id]: name }); });
    } });
    rvbMenu(td, items);
  }

  // Editable: note properties only (file.* and formulas are computed).
  const rvbEditable = id => !/^(file|formula)\./.test(rvbNorm(id));
  async function rvbWriteProp(st, path, key, raw, original) {
    let value = raw;
    if (raw === null) value = null;
    else if (typeof original === 'boolean') value = !!raw;
    else if (Array.isArray(original) || key === 'tags' || key === 'aliases') value = String(raw).split(',').map(x => x.trim()).filter(Boolean);
    else if (typeof original === 'number' || (original == null && /^-?\d+(\.\d+)?$/.test(String(raw).trim()))) { const n = parseFloat(raw); value = isNaN(n) ? String(raw) : n; }
    else value = String(raw);
    if (value === '') value = null;
    try {
      await rvJson('/api/property?path=' + encodeURIComponent(path), { method: 'POST', body: JSON.stringify({ key, value }), headers: { 'Content-Type': 'application/json' } });
      // The open note shows the new value too.
      if (path === currentFile) { try { const c = (await rvJson('/api/file?path=' + encodeURIComponent(path))).content; const ta = $('editor-textarea'); if (ta && ta.value !== c) { ta.value = c; dirty = false; } } catch (_) {} }
      await rvGetNotesMeta(true); rvbRender(st);
    } catch (e) { rvToast(e.message, true); }
  }

  // ---------- rendering ----------
  function rvbMount(host, opts) {
    // cm-rv-noedit: inside Live Preview, clicks work the table instead of moving the cursor into the source.
    host.classList.add('rvb', 'cm-rv-noedit');
    host.innerHTML = '<div class="rvb-toolbar"></div><div class="rvb-body"></div>';
    const st = { host, path: opts.path || null, data: opts.data || {}, viewIdx: 0, search: '', thisRow: opts.thisRow || null, embedded: !!opts.embedded };
    if (opts.viewName) { const i = (st.data.views || []).findIndex(v => v.name === opts.viewName); if (i >= 0) st.viewIdx = i; }
    rvbState.set(host, st);
    host.addEventListener('click', e => rvbClick(st, e));
    rvbRender(st);
    return st;
  }
  async function rvbRender(st) {
    const host = st.host; if (!host.isConnected && !st.embedded) return;
    let rows;
    try { rows = await rvGetNotesMeta(); } catch (e) { host.querySelector('.rvb-body').innerHTML = '<p class="rvb-empty">' + besc(e.message) + '</p>'; return; }
    const view = rvbView(st), { rows: shown, all, total, ctx } = rvbQuery(st, rows);
    st.lastRows = shown; st.allShown = all; st.ctx = ctx; st.allRows = rows;
    rvbToolbar(st, total);
    const body = host.querySelector('.rvb-body');
    if (!total) { body.innerHTML = '<div class="rvb-empty">' + (rows.length ? 'No notes match this view’s filters.' : 'This vault has no notes yet.') + '</div>'; return; }
    const type = RVB_LAYOUTS[view.type] ? view.type : 'table';
    if (type !== 'map' && st.map) { try { st.map.remove(); } catch (_) {} st.map = null; }
    if (type === 'cards') rvbCards(st, body, shown);
    else if (type === 'map') rvbMap(st, body, shown);
    else if (type === 'list') rvbList(st, body, shown);
    else rvbTable(st, body, shown);
  }
  function rvbGroups(st, rows) {
    const view = rvbView(st), g = view.groupBy && (view.groupBy.property || view.groupBy);
    if (!g || typeof g !== 'string') return [{ key: null, rows }];
    const map = new Map();
    rows.forEach(r => { const v = rvbValue(r, g, st.ctx), k = RVX.isEmpty(v) ? '' : RVX.str(v); if (!map.has(k)) map.set(k, { key: k, value: v, rows: [] }); map.get(k).rows.push(r); });
    const groups = [...map.values()];
    const desc = String((view.groupBy && view.groupBy.direction) || 'ASC').toUpperCase() === 'DESC';
    groups.sort((a, b) => (a.key === '') - (b.key === '') || (desc ? -1 : 1) * RVX.cmp(a.value, b.value));
    return groups.map(x => Object.assign(x, { label: x.key === '' ? 'None' : x.key, prop: g }));
  }
  function rvbTable(st, body, rows) {
    const view = rvbView(st), cols = rvbColumns(st), sizes = view.columnSize || {};
    const sortOf = id => (view.sort || []).find(s => rvbNorm(s.property) === id);
    let html = '<div class="rvb-table-wrap"><table class="rvb-table"><colgroup>' + cols.map(c => '<col style="width:' + (sizes[c] || sizes['note.' + c] || (c === 'file.name' ? 240 : 160)) + 'px">').join('') + '</colgroup><thead><tr>' +
      cols.map(c => { const s = sortOf(c); return '<th data-col="' + besc(c) + '"><span class="rvb-th-label">' + besc(rvbLabel(st.data, c)) + '</span>' + (s ? '<span class="material-symbols-outlined rvb-th-sort">' + (String(s.direction).toUpperCase() === 'DESC' ? 'arrow_downward' : 'arrow_upward') + '</span>' : '') + '<span class="rvb-resize" data-resize="' + besc(c) + '"></span></th>'; }).join('') + '</tr></thead><tbody>';
    rvbGroups(st, rows).forEach(g => {
      if (g.key !== null) html += '<tr class="rvb-group-row"><td colspan="' + cols.length + '"><span class="rvb-group-label">' + besc(rvbLabel(st.data, g.prop)) + ':</span> ' + (g.key === '' ? '<em>None</em>' : rvbCell(g.value, g.prop)) + '<span class="rvb-count">' + g.rows.length + '</span></td></tr>';
      g.rows.forEach(r => {
        html += '<tr data-path="' + besc(r.path) + '">' + cols.map(c => {
          const v = rvbValue(r, c, st.ctx);
          if (c === 'file.name' || c === 'file.basename') return '<td class="rvb-name"><a class="rvb-link rvb-note" data-open="' + besc(r.path) + '">' + besc(r.path.split('/').pop().replace(/\.md$/, '')) + '</a></td>';
          return '<td data-col="' + besc(c) + '"' + (rvbEditable(c) ? ' class="rvb-editable"' : '') + '>' + rvbCell(v, c) + '</td>';
        }).join('') + '</tr>';
      });
    });
    // Summary row: every column gets a cell; empty ones show their menu on hover.
    html += '</tbody><tfoot><tr>' + cols.map(c => {
      const sm = rvbSummary(st, c, st.allShown || rows);
      return '<td class="rvb-sum" data-col="' + besc(c) + '">' + (sm ? '<span class="rvb-sum-name">' + besc(RVB_SUMMARY_LABELS[sm.name] || sm.name) + '</span> <span class="rvb-sum-val">' + rvbCell(sm.val, '') + '</span>' : '<span class="rvb-sum-add">Summarize</span>') + '</td>';
    }).join('') + '</tr></tfoot>';
    body.innerHTML = html + '</table></div>';
  }
  function rvbCards(st, body, rows) {
    const view = rvbView(st), cols = rvbColumns(st).filter(c => c !== 'file.name' && c !== 'file.basename');
    const imgId = view.image ? rvbNorm(view.image) : null;
    let html = '';
    rvbGroups(st, rows).forEach(g => {
      if (g.key !== null) html += '<div class="rvb-group-head">' + besc(rvbLabel(st.data, g.prop)) + ': ' + (g.key === '' ? '<em>None</em>' : rvbCell(g.value, g.prop)) + '<span class="rvb-count">' + g.rows.length + '</span></div>';
      html += '<div class="rvb-cards">' + g.rows.map(r => {
        let img = '';
        if (imgId) {
          let iv = rvbValue(r, imgId, st.ctx); if (Array.isArray(iv)) iv = iv[0];
          const s = iv instanceof RVX.Link ? iv.path : RVX.str(iv).replace(/^!?\[\[|\]\]$/g, '').replace(/\|.*$/, '');
          const src = s ? (/^https?:/.test(s) ? s : rvResolveAsset(s, true)) : null;
          img = '<div class="rvb-card-cover">' + (src ? '<img src="' + besc(src) + '" alt="" loading="lazy">' : '') + '</div>';
        }
        return '<div class="rvb-card" data-path="' + besc(r.path) + '">' + img + '<div class="rvb-card-body"><a class="rvb-link rvb-note rvb-card-title" data-open="' + besc(r.path) + '">' + besc(r.path.split('/').pop().replace(/\.md$/, '')) + '</a>' +
          cols.map(c => { const v = rvbValue(r, c, st.ctx); return RVX.isEmpty(v) ? '' : '<div class="rvb-card-prop"><span class="rvb-card-k">' + besc(rvbLabel(st.data, c)) + '</span><span class="rvb-card-v">' + rvbCell(v, c) + '</span></div>'; }).join('') + '</div></div>';
      }).join('') + '</div>';
    });
    body.innerHTML = html;
  }
  function rvbList(st, body, rows) {
    const cols = rvbColumns(st).filter(c => c !== 'file.name' && c !== 'file.basename');
    let html = '';
    rvbGroups(st, rows).forEach(g => {
      if (g.key !== null) html += '<div class="rvb-group-head">' + besc(rvbLabel(st.data, g.prop)) + ': ' + (g.key === '' ? '<em>None</em>' : rvbCell(g.value, g.prop)) + '<span class="rvb-count">' + g.rows.length + '</span></div>';
      html += '<ul class="rvb-list">' + g.rows.map(r => '<li data-path="' + besc(r.path) + '"><a class="rvb-link rvb-note" data-open="' + besc(r.path) + '">' + besc(r.path.split('/').pop().replace(/\.md$/, '')) + '</a>' +
        cols.map(c => { const v = rvbValue(r, c, st.ctx); return RVX.isEmpty(v) ? '' : '<span class="rvb-list-prop">' + rvbCell(v, c) + '</span>'; }).join('') + '</li>').join('') + '</ul>';
    });
    body.innerHTML = html;
  }

  // ---------- Map view (Leaflet, loaded on first use) ----------
  // Notes become pins from a coordinates property: [lat, lng], "lat, lng", or {lat, lng}.
  var rvMapLib = null;
  function rvLoadMapLib() {
    if (rvMapLib) return rvMapLib;
    rvMapLib = new Promise((resolve, reject) => {
      if (window.RVMap) { resolve(window.RVMap); return; }
      const s = document.createElement('script'); s.src = '/assets/rv-map.js';
      s.onload = () => window.RVMap ? resolve(window.RVMap) : reject(new Error('Map library did not load'));
      s.onerror = () => { rvMapLib = null; reject(new Error('Map library could not be loaded')); };
      document.head.appendChild(s);
    });
    return rvMapLib;
  }
  function rvbCoords(v) {
    if (v == null) return null;
    let lat, lng;
    if (Array.isArray(v) && v.length >= 2) { lat = v[0]; lng = v[1]; }
    else if (typeof v === 'object' && !(v instanceof RVX.Link) && !RVX.isDate(v)) { lat = v.lat ?? v.latitude; lng = v.lng ?? v.lon ?? v.longitude; }
    else if (typeof v === 'string') { const m = /^\s*\[?\s*(-?\d+(?:\.\d+)?)\s*[,; ]\s*(-?\d+(?:\.\d+)?)\s*\]?\s*$/.exec(v); if (m) { lat = m[1]; lng = m[2]; } }
    lat = parseFloat(lat); lng = parseFloat(lng);
    if (!isFinite(lat) || !isFinite(lng) || Math.abs(lat) > 90 || Math.abs(lng) > 180) return null;
    return [lat, lng];
  }
  const RVB_PIN_COLORS = { red: '#c0392b', orange: '#e67e22', yellow: '#d4ac0d', green: '#27ae60', cyan: '#16a085', blue: '#2e86de', purple: '#8e44ad', pink: '#e84393', gray: '#7f8c8d', grey: '#7f8c8d' };
  async function rvbMap(st, body, rows) {
    const view = rvbView(st), coordId = rvbNorm(view.coordinates || 'coordinates');
    const colorId = view.markerColor ? rvbNorm(view.markerColor) : null;
    const pins = [], missing = [];
    rows.forEach(r => { const c = rvbCoords(rvbValue(r, coordId, st.ctx)); if (c) pins.push({ r, c }); else missing.push(r); });
    body.innerHTML = '<div class="rvb-map-wrap"><div class="rvb-map"></div><div class="rvb-map-note"></div></div>';
    const el = body.querySelector('.rvb-map'), note = body.querySelector('.rvb-map-note');
    const setNote = html => { note.innerHTML = html; note.hidden = !html; };
    setNote(pins.length ? (missing.length ? missing.length + ' note' + (missing.length === 1 ? '' : 's') + ' without “' + besc(rvbLabel(st.data, coordId)) + '” not shown' : '')
      : 'No notes here have a <code>' + besc(rvbLabel(st.data, coordId)) + '</code> property. Add one like <code>' + besc(coordId) + ': [51.5072, -0.1276]</code> to put a note on the map.');
    let lib;
    try { lib = await rvLoadMapLib(); } catch (e) { el.innerHTML = '<div class="rvb-empty">' + besc(e.message) + '</div>'; return; }
    if (!el.isConnected) return;
    lib.ensureStyle();
    const L = lib.L;
    if (st.map) { try { st.mapState = { center: st.map.getCenter(), zoom: st.map.getZoom() }; st.map.remove(); } catch (_) {} st.map = null; }
    const map = L.map(el, { zoomControl: true, attributionControl: true, worldCopyJump: true });
    st.map = map;
    let tileErr = false;
    L.tileLayer('https://tile.openstreetmap.org/{z}/{x}/{y}.png', { maxZoom: 19, attribution: '&copy; <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noopener">OpenStreetMap</a> contributors' })
      .on('tileerror', () => { if (tileErr) return; tileErr = true; setNote((note.innerHTML ? note.innerHTML + ' · ' : '') + 'Map tiles could not load (offline?). Pins still work.'); })
      .addTo(map);
    const cols = rvbColumns(st).filter(c => c !== 'file.name' && c !== 'file.basename' && c !== coordId);
    const layer = L.featureGroup().addTo(map);
    pins.forEach(({ r, c }) => {
      let color = 'var(--rv-accent,#7b0015)';
      if (colorId) { const v = RVX.str(rvbValue(r, colorId, st.ctx)).trim().toLowerCase(); if (RVB_PIN_COLORS[v]) color = RVB_PIN_COLORS[v]; else if (/^#[0-9a-f]{3,8}$/i.test(v)) color = v; }
      const icon = L.divIcon({ className: 'rvb-pin', html: '<span style="--pin:' + besc(color) + '"></span>', iconSize: [22, 30], iconAnchor: [11, 29], popupAnchor: [0, -26] });
      const name = r.path.split('/').pop().replace(/\.md$/, '');
      const props = cols.map(cid => { const v = rvbValue(r, cid, st.ctx); return RVX.isEmpty(v) ? '' : '<div class="rvb-card-prop"><span class="rvb-card-k">' + besc(rvbLabel(st.data, cid)) + '</span><span class="rvb-card-v">' + rvbCell(v, cid) + '</span></div>'; }).join('');
      const m = L.marker(c, { icon, title: name, keyboard: true }).bindPopup('<div class="rvb rvb-popup"><a class="rvb-link rvb-note rvb-card-title" data-open="' + besc(r.path) + '">' + besc(name) + '</a>' + props + '</div>', { maxWidth: 280 });
      m.rvPath = r.path;
      layer.addLayer(m);
    });
    // Links inside popups (they live outside the base element).
    map.on('popupopen', e => { const pe = e.popup.getElement(); if (pe) pe.onclick = ev => { const a = ev.target.closest('[data-open]'); if (a) { ev.preventDefault(); rvbClick(st, { target: a, preventDefault() {}, metaKey: ev.metaKey, altKey: ev.altKey }); } }; });
    const sig = pins.map(p => p.r.path + '@' + p.c.join(',')).join('|');
    if (st.mapState && st.mapSig === sig) map.setView(st.mapState.center, st.mapState.zoom);
    else if (Array.isArray(view.center) && rvbCoords(view.center)) map.setView(rvbCoords(view.center), view.defaultZoom || 12);
    else if (pins.length === 1) map.setView(pins[0].c, view.defaultZoom || 13);
    else if (pins.length) map.fitBounds(layer.getBounds(), { padding: [30, 30], maxZoom: 15 });
    else map.setView([20, 0], 2);
    st.mapSig = sig;
    map.on('moveend', () => { st.mapState = { center: map.getCenter(), zoom: map.getZoom() }; });
    // The pane can change size (sidebars, split); keep the map filling it.
    if (window.ResizeObserver) { const ro = new ResizeObserver(() => { if (!el.isConnected) { ro.disconnect(); return; } map.invalidateSize(); }); ro.observe(el); }
    setTimeout(() => map.invalidateSize(), 0);
    st.mapPins = pins.length;
  }
  async function rvbMapSettings(st) {
    const view = rvbView(st), all = rvbAllProps(st, st.allRows || []);
    const opts = all.note.concat(all.formula).map(id => ({ label: rvbLabel(st.data, id), value: id }));
    const c = await rvPick('Coordinates property ([lat, lng])', opts, 'Property'); if (!c) return;
    rvbChange(st, () => { view.coordinates = c === 'coordinates' ? undefined : c; if (view.coordinates === undefined) delete view.coordinates; });
  }
  async function rvbMapColor(st) {
    const view = rvbView(st), all = rvbAllProps(st, st.allRows || []);
    const p = await rvPick('Pin colour from property (red, blue, #hex…)', [{ label: 'Same colour for all', value: '__none' }].concat(all.note.concat(all.formula).map(id => ({ label: rvbLabel(st.data, id), value: id }))), 'Property');
    if (p) rvbChange(st, () => { if (p === '__none') delete view.markerColor; else view.markerColor = p; });
  }

  // ---------- toolbar & menus ----------
  function rvbToolbar(st, total) {
    const bar = st.host.querySelector('.rvb-toolbar'), view = rvbView(st);
    const [icon] = RVB_LAYOUTS[view.type] || RVB_LAYOUTS.table;
    const nf = (view.filters ? 1 : 0) + (st.data.filters ? 1 : 0), ns = (view.sort || []).length;
    bar.innerHTML =
      '<button type="button" class="rvb-btn rvb-viewbtn" data-act="views"><span class="material-symbols-outlined">' + icon + '</span><span>' + besc(view.name || 'View') + '</span><span class="material-symbols-outlined rvb-caret">expand_more</span></button>' +
      '<span class="rvb-results">' + total + ' result' + (total === 1 ? '' : 's') + (view.limit > 0 && total > view.limit ? ' · showing ' + view.limit : '') + '</span>' +
      '<span class="rv-spacer"></span>' +
      (st.searchOpen ? '<input type="search" class="rvb-search" placeholder="Search…" value="' + besc(st.search) + '">' : '') +
      '<button type="button" class="rvb-btn' + (st.searchOpen ? ' on' : '') + '" data-act="search" title="Search"><span class="material-symbols-outlined">search</span></button>' +
      '<button type="button" class="rvb-btn' + (ns || view.groupBy ? ' on' : '') + '" data-act="sort" title="Sort and group"><span class="material-symbols-outlined">swap_vert</span><span>Sort</span></button>' +
      '<button type="button" class="rvb-btn' + (nf ? ' on' : '') + '" data-act="filter" title="Filter"><span class="material-symbols-outlined">filter_list</span><span>Filter</span></button>' +
      '<button type="button" class="rvb-btn" data-act="props" title="Properties"><span class="material-symbols-outlined">view_column</span><span>Properties</span></button>' +
      (st.path ? '<button type="button" class="rvb-btn" data-act="split" title="' + (st.inPaneB ? 'Open in main area' : 'Open in right pane') + '"><span class="material-symbols-outlined">' + (st.inPaneB ? 'left_panel_open' : 'right_panel_open') + '</span></button>' : '') +
      '<button type="button" class="rvb-btn rvb-new" data-act="new" title="New note in this base"><span class="material-symbols-outlined">add</span><span>New</span></button>';
    const si = bar.querySelector('.rvb-search');
    if (si) { si.oninput = () => { st.search = si.value; clearTimeout(st.searchTimer); st.searchTimer = setTimeout(() => rvbRender(st).then(() => { const n = st.host.querySelector('.rvb-search'); if (n) { n.focus(); n.setSelectionRange(n.value.length, n.value.length); } }), 150); }; if (st.focusSearch) { st.focusSearch = false; si.focus(); } }
  }
  function rvbPopover(anchor, cls) {
    document.querySelectorAll('.rvb-pop').forEach(p => p.remove());
    const pop = h('div', 'rvb-pop ' + (cls || '')); (document.querySelector('.rv-classic') || document.body).appendChild(pop);
    const r = anchor.getBoundingClientRect();
    pop.style.top = (r.bottom + 6) + 'px';
    pop.style.left = Math.max(8, Math.min(innerWidth - 380, r.left)) + 'px';
    setTimeout(() => document.addEventListener('mousedown', function off(e) { if (!pop.contains(e.target) && !e.target.closest('.rv-modal,.rv-menu,.rvb-pop')) { pop.remove(); document.removeEventListener('mousedown', off); } }), 0);
    return pop;
  }
  function rvbMenu(anchor, items) {
    const pop = rvbPopover(anchor, 'rvb-menu');
    items.forEach(it => {
      if (it === '-') { pop.appendChild(h('div', 'rvb-sep')); return; }
      const b = h('button', 'rvb-menu-item' + (it.danger ? ' danger' : ''), '<span class="material-symbols-outlined">' + (it.icon || '') + '</span><span>' + besc(it.label) + '</span>' + (it.check ? '<span class="material-symbols-outlined rvb-check-ic">check</span>' : ''));
      b.type = 'button'; b.onclick = () => { pop.remove(); it.run(); }; pop.appendChild(b);
    });
    return pop;
  }
  function rvbPropSelect(st, value, extra) {
    const all = rvbAllProps(st, st.allRows || []);
    const opt = id => '<option value="' + besc(id) + '"' + (rvbNorm(value) === id ? ' selected' : '') + '>' + besc(rvbLabel(st.data, id)) + '</option>';
    return '<select class="rvb-sel rvb-prop">' + (extra || '') + '<optgroup label="Note properties">' + all.note.map(opt).join('') + '</optgroup><optgroup label="File">' + all.file.map(opt).join('') + '</optgroup>' +
      (all.formula.length ? '<optgroup label="Formulas">' + all.formula.map(opt).join('') + '</optgroup>' : '') + '</select>';
  }
  function rvbClick(st, e) {
    const t = e.target;
    const open = t.closest('[data-open]');
    if (open) { e.preventDefault(); const p = open.dataset.open; if (/\.md$/.test(p) && allFiles.includes(p)) { if (e.metaKey && e.altKey) rvSplitOpen({ type: 'note', path: p }); else openFile(p); } else rvOpenLinkTarget(p.replace(/\.md$/, ''), e.metaKey && e.altKey); return; }
    const url = t.closest('[data-url]'); if (url) { e.preventDefault(); window.open(url.dataset.url, '_blank', 'noopener'); return; }
    const act = t.closest('[data-act]');
    if (act) {
      const a = act.dataset.act;
      if (a === 'views') rvbViewsMenu(st, act);
      else if (a === 'search') { st.searchOpen = !st.searchOpen; if (!st.searchOpen) st.search = ''; st.focusSearch = st.searchOpen; rvbRender(st); }
      else if (a === 'sort') rvbSortPanel(st, act);
      else if (a === 'filter') rvbFilterPanel(st, act);
      else if (a === 'props') rvbPropsPanel(st, act);
      else if (a === 'new') rvbNewNote(st);
      else if (a === 'split') { if (st.inPaneB) rvOpenBaseFile(st.path); else rvSplitOpen({ type: 'base', path: st.path }); }
      return;
    }
    const th = t.closest('th[data-col]');
    if (th && !t.closest('.rvb-resize')) { rvbColumnMenu(st, th); return; }
    const sum = t.closest('td.rvb-sum'); if (sum) { rvbSummaryMenu(st, sum); return; }
    const chk = t.closest('td.rvb-editable .rvb-check');
    if (chk) { e.preventDefault(); const tr = chk.closest('tr'), col = chk.closest('td').dataset.col; const row = st.lastRows.find(r => r.path === tr.dataset.path); rvbWriteProp(st, row.path, col, !chk.hasAttribute('checked'), true); return; }
    const td = t.closest('td.rvb-editable');
    if (td && !td.querySelector('input.rvb-input')) rvbEditCell(st, td);
  }
  function rvbEditCell(st, td) {
    const tr = td.closest('tr'), col = td.dataset.col, row = st.lastRows.find(r => r.path === tr.dataset.path); if (!row) return;
    const original = (row.properties || {})[col];
    const input = h('input', 'rvb-input'); input.value = original == null ? '' : Array.isArray(original) ? original.join(', ') : String(original);
    td.innerHTML = ''; td.appendChild(input); input.focus(); input.select();
    let done = false;
    const finish = save => { if (done) return; done = true; if (save && input.value !== (original == null ? '' : Array.isArray(original) ? original.join(', ') : String(original))) rvbWriteProp(st, row.path, col, input.value, original); else rvbRender(st); };
    input.onkeydown = ev => { if (ev.key === 'Enter') { ev.preventDefault(); finish(true); } else if (ev.key === 'Escape') { ev.preventDefault(); finish(false); } else if (ev.key === 'Tab') { ev.preventDefault(); finish(true); } };
    input.onblur = () => finish(true);
  }
  function rvbColumnMenu(st, th) {
    const id = th.dataset.col, view = rvbView(st);
    const setSort = dir => rvbChange(st, () => { view.sort = [{ property: id, direction: dir }].concat((view.sort || []).filter(s => rvbNorm(s.property) !== id)); });
    rvbMenu(th, [
      { icon: 'arrow_upward', label: 'Sort ascending', run: () => setSort('ASC') },
      { icon: 'arrow_downward', label: 'Sort descending', run: () => setSort('DESC') },
      { icon: 'workspaces', label: 'Group by ' + rvbLabel(st.data, id), run: () => rvbChange(st, () => { view.groupBy = { property: id, direction: 'ASC' }; }) },
      '-',
      { icon: 'chevron_left', label: 'Move left', run: () => rvbChange(st, () => { const o = rvbColumns(st), i = o.indexOf(id); if (i > 0) { o.splice(i, 1); o.splice(i - 1, 0, id); } view.order = o; }) },
      { icon: 'chevron_right', label: 'Move right', run: () => rvbChange(st, () => { const o = rvbColumns(st), i = o.indexOf(id); if (i < o.length - 1) { o.splice(i, 1); o.splice(i + 1, 0, id); } view.order = o; }) },
      { icon: 'edit', label: 'Rename column', run: async () => { const v = await rvPrompt('Column name', rvbLabel(st.data, id), 'Display name'); if (v == null) return; rvbChange(st, () => { st.data.properties = st.data.properties || {}; st.data.properties[id] = Object.assign({}, st.data.properties[id], { displayName: v }); if (!v) delete st.data.properties[id].displayName; }); } },
      { icon: 'visibility_off', label: 'Hide column', run: () => rvbChange(st, () => { view.order = rvbColumns(st).filter(c => c !== id); }) },
    ]);
  }
  function rvbViewsMenu(st, anchor) {
    const views = st.data.views || [];
    const items = views.map((v, i) => ({ icon: (RVB_LAYOUTS[v.type] || RVB_LAYOUTS.table)[0], label: v.name || 'View ' + (i + 1), check: i === st.viewIdx, run: () => { st.viewIdx = i; rvbRender(st); } }));
    const view = rvbView(st);
    items.push('-');
    Object.entries(RVB_LAYOUTS).forEach(([type, [icon, label]]) => items.push({ icon, label: 'Add ' + label.toLowerCase() + ' view', run: () => rvbChange(st, () => { views.push({ type, name: label + (views.some(v => v.name === label) ? ' ' + (views.length + 1) : ''), order: rvbColumns(st).slice() }); st.viewIdx = views.length - 1; }) }));
    items.push('-');
    Object.entries(RVB_LAYOUTS).filter(([type]) => type !== (view.type || 'table')).forEach(([type, [icon, label]]) => items.push({ icon, label: 'Show as ' + label.toLowerCase(), run: () => rvbChange(st, () => { view.type = type; }) }));
    if ((view.type || 'table') === 'cards') items.push({ icon: 'image', label: 'Card image…', run: () => rvbImagePick(st) });
    if (view.type === 'map') { items.push({ icon: 'location_on', label: 'Coordinates property…', run: () => rvbMapSettings(st) }); items.push({ icon: 'palette', label: 'Pin colour…', run: () => rvbMapColor(st) }); }
    items.push({ icon: 'edit', label: 'Rename view', run: async () => { const v = await rvPrompt('View name', view.name || '', 'Name'); if (v) rvbChange(st, () => { view.name = v; }); } });
    items.push({ icon: 'content_copy', label: 'Duplicate view', run: () => rvbChange(st, () => { views.splice(st.viewIdx + 1, 0, Object.assign(JSON.parse(JSON.stringify(view)), { name: (view.name || 'View') + ' copy' })); st.viewIdx++; }) });
    items.push({ icon: 'format_list_numbered', label: 'Limit results…', run: async () => { const v = await rvPrompt('Show at most (empty = all)', view.limit ? String(view.limit) : '', 'Number of results'); if (v == null) return; rvbChange(st, () => { const n = parseInt(v, 10); if (n > 0) view.limit = n; else delete view.limit; }); } });
    if (views.length > 1) items.push({ icon: 'delete', label: 'Delete view', danger: true, run: () => rvbChange(st, () => { views.splice(st.viewIdx, 1); st.viewIdx = Math.max(0, st.viewIdx - 1); }) });
    rvbMenu(anchor, items);
  }
  async function rvbImagePick(st) {
    const view = rvbView(st), all = rvbAllProps(st, st.allRows || []);
    const p = await rvPick('Card image property', [{ label: 'No image', value: '__none' }].concat(all.note.concat(all.formula).map(id => ({ label: rvbLabel(st.data, id), value: id }))));
    if (p) rvbChange(st, () => { if (p === '__none') delete view.image; else view.image = p; });
  }

  // Sort & group panel.
  function rvbSortPanel(st, anchor) {
    const pop = rvbPopover(anchor, 'rvb-panel'), view = rvbView(st);
    const draw = () => {
      const sorts = view.sort || [];
      pop.innerHTML = '<div class="rvb-panel-title">Sort</div>' +
        (sorts.length ? '' : '<div class="rvb-panel-empty">No sort: notes appear in file order.</div>') +
        sorts.map((s, i) => '<div class="rvb-row" data-i="' + i + '">' + rvbPropSelect(st, s.property) +
          '<select class="rvb-sel rvb-dir"><option value="ASC"' + (String(s.direction).toUpperCase() !== 'DESC' ? ' selected' : '') + '>Ascending</option><option value="DESC"' + (String(s.direction).toUpperCase() === 'DESC' ? ' selected' : '') + '>Descending</option></select>' +
          '<button type="button" class="rvb-x" title="Remove"><span class="material-symbols-outlined">close</span></button></div>').join('') +
        '<button type="button" class="rvb-add" data-add="sort"><span class="material-symbols-outlined">add</span>Add sort</button>' +
        '<div class="rvb-panel-title">Group by</div><div class="rvb-row rvb-group">' + rvbPropSelect(st, view.groupBy && view.groupBy.property, '<option value="">None</option>') +
        '<select class="rvb-sel rvb-gdir"><option value="ASC">Ascending</option><option value="DESC"' + (view.groupBy && String(view.groupBy.direction).toUpperCase() === 'DESC' ? ' selected' : '') + '>Descending</option></select></div>';
      if (!view.groupBy) pop.querySelector('.rvb-group .rvb-prop').value = '';
      pop.querySelectorAll('.rvb-row[data-i]').forEach(row => {
        const i = +row.dataset.i;
        row.querySelector('.rvb-prop').onchange = ev => rvbChange(st, () => { view.sort[i].property = ev.target.value; });
        row.querySelector('.rvb-dir').onchange = ev => rvbChange(st, () => { view.sort[i].direction = ev.target.value; });
        row.querySelector('.rvb-x').onclick = () => { rvbChange(st, () => { view.sort.splice(i, 1); if (!view.sort.length) delete view.sort; }); draw(); };
      });
      pop.querySelector('[data-add=sort]').onclick = () => { rvbChange(st, () => { (view.sort = view.sort || []).push({ property: 'file.name', direction: 'ASC' }); }); draw(); };
      const g = pop.querySelector('.rvb-group');
      g.querySelector('.rvb-prop').onchange = ev => rvbChange(st, () => { if (ev.target.value) view.groupBy = { property: ev.target.value, direction: g.querySelector('.rvb-gdir').value }; else delete view.groupBy; });
      g.querySelector('.rvb-gdir').onchange = ev => rvbChange(st, () => { if (view.groupBy) view.groupBy.direction = ev.target.value; });
    };
    draw();
  }

  // Filters: simple rows (property · operator · value) that map to expressions; anything else
  // stays an editable expression.
  const RVB_OPS = [
    ['is', (p, v) => p + ' == ' + v], ['is not', (p, v) => p + ' != ' + v],
    ['contains', (p, v) => p + '.contains(' + v + ')'], ['does not contain', (p, v) => '!' + p + '.contains(' + v + ')'],
    ['starts with', (p, v) => p + '.startsWith(' + v + ')'], ['ends with', (p, v) => p + '.endsWith(' + v + ')'],
    ['is empty', p => p + '.isEmpty()'], ['is not empty', p => '!' + p + '.isEmpty()'],
    ['>', (p, v) => p + ' > ' + v], ['≥', (p, v) => p + ' >= ' + v], ['<', (p, v) => p + ' < ' + v], ['≤', (p, v) => p + ' <= ' + v],
    ['has tag', (p, v) => 'file.hasTag(' + v + ')'], ['in folder', (p, v) => 'file.inFolder(' + v + ')'], ['links to', (p, v) => 'file.hasLink(' + v + ')'],
  ];
  const RVB_NOVAL = ['is empty', 'is not empty'];
  const rvbLit = v => { const s = String(v).trim(); if (/^-?\d+(\.\d+)?$/.test(s)) return s; if (s === 'true' || s === 'false') return s; return JSON.stringify(s); };
  function rvbRowToExpr(r) {
    const op = RVB_OPS.find(o => o[0] === r.op); if (!op) return r.expr || '';
    return op[1](rvbExprFor(r.prop), rvbLit(r.value || ''));
  }
  function rvbExprToRow(expr) {
    const s = String(expr).trim(), P = '((?:file|formula|note)\\.[A-Za-z_$][\\w$]*|note\\["(?:[^"\\\\]|\\\\.)*"\\]|[A-Za-z_$][\\w$]*)';
    const V = '("(?:[^"\\\\]|\\\\.)*"|-?\\d+(?:\\.\\d+)?|true|false)';
    const val = v => v == null ? '' : v.startsWith('"') ? JSON.parse(v) : v;
    const prop = p => { const m = /^note\["(.*)"\]$/.exec(p); return m ? JSON.parse('"' + m[1] + '"') : rvbNorm(p); };
    let m;
    if ((m = new RegExp('^file\\.hasTag\\(' + V + '\\)$').exec(s))) return { prop: 'file.tags', op: 'has tag', value: val(m[1]) };
    if ((m = new RegExp('^file\\.inFolder\\(' + V + '\\)$').exec(s))) return { prop: 'file.folder', op: 'in folder', value: val(m[1]) };
    if ((m = new RegExp('^file\\.hasLink\\(' + V + '\\)$').exec(s))) return { prop: 'file.links', op: 'links to', value: val(m[1]) };
    if ((m = new RegExp('^(!)?' + P + '\\.(contains|startsWith|endsWith)\\(' + V + '\\)$').exec(s))) return { prop: prop(m[2]), op: m[1] ? (m[3] === 'contains' ? 'does not contain' : null) : ({ contains: 'contains', startsWith: 'starts with', endsWith: 'ends with' })[m[3]], value: val(m[4]) };
    if ((m = new RegExp('^(!)?' + P + '\\.isEmpty\\(\\)$').exec(s))) return { prop: prop(m[2]), op: m[1] ? 'is not empty' : 'is empty' };
    if ((m = new RegExp('^' + P + '\\s*(==|!=|>=|<=|>|<)\\s*' + V + '$').exec(s))) return { prop: prop(m[1]), op: ({ '==': 'is', '!=': 'is not', '>=': '≥', '<=': '≤', '>': '>', '<': '<' })[m[2]], value: val(m[3]) };
    return null;
  }
  function rvbFilterPanel(st, anchor) {
    const pop = rvbPopover(anchor, 'rvb-panel rvb-filter-panel'), view = rvbView(st);
    const section = (title, holder, key) => {
      const f = holder[key];
      const conj = !f ? 'and' : typeof f === 'string' ? 'and' : f.or ? 'or' : f.not ? 'not' : 'and';
      const list = !f ? [] : typeof f === 'string' ? [f] : (f.and || f.or || f.not || []);
      return '<div class="rvb-fsec" data-key="' + key + '" data-scope="' + (holder === st.data ? 'base' : 'view') + '"><div class="rvb-panel-title">' + title + '</div>' +
        '<select class="rvb-sel rvb-conj"><option value="and"' + (conj === 'and' ? ' selected' : '') + '>All of the following are true</option><option value="or"' + (conj === 'or' ? ' selected' : '') + '>Any of the following are true</option><option value="not"' + (conj === 'not' ? ' selected' : '') + '>None of the following are true</option></select>' +
        list.map((x, i) => {
          if (typeof x !== 'string') return '<div class="rvb-row rvb-nested" data-i="' + i + '"><code>' + besc(JSON.stringify(x)) + '</code><button type="button" class="rvb-x"><span class="material-symbols-outlined">close</span></button></div>';
          const r = rvbExprToRow(x);
          if (!r || !r.op) { const err = RVX.check(x); return '<div class="rvb-row" data-i="' + i + '"><input class="rvb-expr' + (err ? ' bad' : '') + '" value="' + besc(x) + '" title="' + besc(err || 'Formula') + '"><button type="button" class="rvb-x"><span class="material-symbols-outlined">close</span></button></div>'; }
          return '<div class="rvb-row" data-i="' + i + '">' + rvbPropSelect(st, r.prop) +
            '<select class="rvb-sel rvb-op">' + RVB_OPS.map(o => '<option' + (o[0] === r.op ? ' selected' : '') + '>' + besc(o[0]) + '</option>').join('') + '</select>' +
            '<input class="rvb-val" value="' + besc(r.value == null ? '' : r.value) + '"' + (RVB_NOVAL.includes(r.op) ? ' hidden' : '') + ' placeholder="value">' +
            '<button type="button" class="rvb-x"><span class="material-symbols-outlined">close</span></button></div>';
        }).join('') +
        '<div class="rvb-add-row"><button type="button" class="rvb-add" data-add="row"><span class="material-symbols-outlined">add</span>Add filter</button><button type="button" class="rvb-add" data-add="expr"><span class="material-symbols-outlined">function</span>Add formula filter</button></div></div>';
    };
    const draw = () => {
      pop.innerHTML = (st.embedded ? '' : section('All views', st.data, 'filters')) + section('This view', view, 'filters');
      pop.querySelectorAll('.rvb-fsec').forEach(sec => {
        const holder = sec.dataset.scope === 'base' ? st.data : view;
        const get = () => { const f = holder.filters; const conj = !f || typeof f === 'string' ? 'and' : f.or ? 'or' : f.not ? 'not' : 'and'; const list = !f ? [] : typeof f === 'string' ? [f] : (f[conj] || []).slice(); return { conj, list }; };
        const put = (conj, list) => { if (!list.length) delete holder.filters; else holder.filters = { [conj]: list }; };
        sec.querySelector('.rvb-conj').onchange = ev => rvbChange(st, () => { const { list } = get(); put(ev.target.value, list); });
        sec.querySelectorAll('.rvb-row').forEach(row => {
          const i = +row.dataset.i;
          const update = () => rvbChange(st, () => {
            const { conj, list } = get();
            if (row.querySelector('.rvb-expr')) list[i] = row.querySelector('.rvb-expr').value;
            else if (row.querySelector('.rvb-op')) { const r = { prop: row.querySelector('.rvb-prop').value, op: row.querySelector('.rvb-op').value, value: row.querySelector('.rvb-val').value }; list[i] = rvbRowToExpr(r); }
            put(conj, list);
          });
          row.querySelector('.rvb-x').onclick = () => { rvbChange(st, () => { const { conj, list } = get(); list.splice(i, 1); put(conj, list); }); draw(); };
          const op = row.querySelector('.rvb-op'); if (op) op.onchange = () => { row.querySelector('.rvb-val').hidden = RVB_NOVAL.includes(op.value); update(); };
          const pr = row.querySelector('.rvb-prop'); if (pr) pr.onchange = update;
          const v = row.querySelector('.rvb-val'); if (v) v.oninput = () => { clearTimeout(v._t); v._t = setTimeout(update, 350); };
          const ex = row.querySelector('.rvb-expr'); if (ex) ex.oninput = () => { const err = RVX.check(ex.value); ex.classList.toggle('bad', !!err); ex.title = err || 'Formula'; clearTimeout(ex._t); ex._t = setTimeout(update, 500); };
        });
        sec.querySelector('[data-add=row]').onclick = () => { rvbChange(st, () => { const { conj, list } = get(); list.push('file.name.contains("")'); put(conj, list); }); draw(); };
        sec.querySelector('[data-add=expr]').onclick = () => { rvbChange(st, () => { const { conj, list } = get(); list.push('file.mtime > now() - "7d"'); put(conj, list); }); draw(); };
      });
    };
    draw();
  }
  // Properties panel: choose and order columns, add formulas.
  function rvbPropsPanel(st, anchor) {
    const pop = rvbPopover(anchor, 'rvb-panel rvb-props-panel'), view = rvbView(st);
    let filter = '';
    const draw = () => {
      const all = rvbAllProps(st, st.allRows || []), shown = rvbColumns(st);
      const ids = shown.concat([...all.note, ...all.formula, ...all.file].filter(id => !shown.includes(id)));
      const vis = ids.filter(id => !filter || rvbLabel(st.data, id).toLowerCase().includes(filter) || id.toLowerCase().includes(filter));
      pop.innerHTML = '<input type="search" class="rvb-search rvb-props-search" placeholder="Search properties…" value="' + besc(filter) + '">' +
        '<div class="rvb-props-list">' + vis.map(id => '<label class="rvb-prop-row" draggable="' + shown.includes(id) + '" data-id="' + besc(id) + '"><input type="checkbox"' + (shown.includes(id) ? ' checked' : '') + '>' +
          '<span class="material-symbols-outlined rvb-prop-ic">' + (id.startsWith('file.') ? 'description' : id.startsWith('formula.') ? 'function' : 'notes') + '</span><span class="rvb-prop-name">' + besc(rvbLabel(st.data, id)) + '</span>' +
          (id.startsWith('formula.') ? '<button type="button" class="rvb-x rvb-fedit" title="Edit formula"><span class="material-symbols-outlined">edit</span></button>' : '') +
          (shown.includes(id) ? '<span class="material-symbols-outlined rvb-drag" title="Drag to reorder">drag_indicator</span>' : '') + '</label>').join('') + '</div>' +
        '<button type="button" class="rvb-add" data-add="formula"><span class="material-symbols-outlined">function</span>Add formula</button>';
      const search = pop.querySelector('.rvb-props-search');
      search.oninput = () => { filter = search.value.toLowerCase(); const pos = search.selectionStart; draw(); const n = pop.querySelector('.rvb-props-search'); n.focus(); n.setSelectionRange(pos, pos); };
      let dragId = null;
      pop.querySelectorAll('.rvb-prop-row').forEach(row => {
        const id = row.dataset.id;
        row.querySelector('input').onchange = ev => { rvbChange(st, () => { const o = rvbColumns(st); view.order = ev.target.checked ? o.concat(id) : o.filter(c => c !== id); }); draw(); };
        const fe = row.querySelector('.rvb-fedit'); if (fe) fe.onclick = ev => { ev.preventDefault(); rvbFormulaEdit(st, id.slice(8)).then(draw); };
        row.ondragstart = () => { dragId = id; };
        row.ondragover = ev => { if (dragId && dragId !== id && view.order) ev.preventDefault(); };
        row.ondrop = ev => { ev.preventDefault(); rvbChange(st, () => { const o = rvbColumns(st), from = o.indexOf(dragId), to = o.indexOf(id); if (from < 0 || to < 0) return; o.splice(from, 1); o.splice(to, 0, dragId); view.order = o; }); dragId = null; draw(); };
      });
      pop.querySelector('[data-add=formula]').onclick = () => rvbFormulaEdit(st, null).then(draw);
    };
    draw();
  }
  async function rvbFormulaEdit(st, name) {
    const formulas = st.data.formulas || {};
    const newName = await rvPrompt(name ? 'Formula name' : 'New formula name', name || '', 'e.g. price_per_page'); if (!newName) return;
    const key = newName.trim().replace(/[^\w$]/g, '_');
    let expr = await rvPrompt('Formula for “' + key + '”', name ? formulas[name] || '' : '', 'e.g. price / pages'); if (expr == null) return;
    const err = RVX.check(expr); if (err && expr) { rvToast('Formula has an error: ' + err, true); }
    rvbChange(st, () => {
      st.data.formulas = st.data.formulas || {};
      if (name && name !== key) { delete st.data.formulas[name]; (st.data.views || []).forEach(v => { if (v.order) v.order = v.order.map(c => c === 'formula.' + name ? 'formula.' + key : c); }); }
      st.data.formulas[key] = expr;
      const view = rvbView(st), o = rvbColumns(st); if (!o.includes('formula.' + key)) view.order = o.concat('formula.' + key);
    });
  }
  // New note that matches the view: same folder and tags, simple "prop == value" filters prefilled.
  async function rvbNewNote(st) {
    const view = rvbView(st), exprs = [];
    const collect = f => { if (!f) return; if (typeof f === 'string') exprs.push(f); else if (f.and) f.and.forEach(collect); };
    collect(st.data.filters); collect(view.filters);
    let folder = st.path && st.path.includes('/') ? st.path.split('/').slice(0, -1).join('/') : '';
    const props = {}, tags = [];
    exprs.forEach(x => { const r = rvbExprToRow(x); if (!r) return; if (r.op === 'in folder') folder = String(r.value).replace(/^\/+|\/+$/g, ''); else if (r.op === 'has tag') tags.push(String(r.value).replace(/^#/, '')); else if (r.op === 'is' && rvbEditable(r.prop)) props[r.prop] = r.value; });
    if (tags.length) props.tags = tags;
    const name = await rvPrompt('New note', 'Untitled', 'Note name'); if (!name) return;
    const path = (folder ? folder + '/' : '') + (name.endsWith('.md') ? name : name + '.md');
    try {
      const r = await rvJson('/api/file?path=' + encodeURIComponent(path), { method: 'POST', body: '', headers: { 'Content-Type': 'text/plain' } });
      for (const [k, v] of Object.entries(props)) await rvJson('/api/property?path=' + encodeURIComponent(r.path), { method: 'POST', body: JSON.stringify({ key: k, value: /^-?\d+(\.\d+)?$/.test(String(v)) ? +v : v }), headers: { 'Content-Type': 'application/json' } });
      await loadFiles(); await rvGetNotesMeta(true); rvbRender(st);
      rvToast('Created ' + r.path);
    } catch (e) { rvToast(e.message, true); }
  }
  // Column resizing.
  document.addEventListener('pointerdown', e => {
    const hnd = e.target.closest && e.target.closest('.rvb-resize'); if (!hnd) return;
    const host = hnd.closest('.rvb'), st = host && rvbState.get(host); if (!st) return;
    e.preventDefault(); e.stopPropagation();
    const th = hnd.closest('th'), table = th.closest('table'), idx = [...th.parentNode.children].indexOf(th), col = table.querySelectorAll('col')[idx];
    const x0 = e.clientX, w0 = th.getBoundingClientRect().width || parseInt(col.style.width, 10) || 160;
    const move = ev => { col.style.width = Math.max(60, Math.round(w0 + ev.clientX - x0)) + 'px'; };
    const up = () => { document.removeEventListener('pointermove', move); document.removeEventListener('pointerup', up); const view = rvbView(st); view.columnSize = Object.assign({}, view.columnSize, { [hnd.dataset.resize]: parseInt(col.style.width, 10) }); rvbSave(st); };
    document.addEventListener('pointermove', move); document.addEventListener('pointerup', up);
  }, true);

  // ---------- base files in tabs ----------
  var rvBaseHost = null, rvBaseOpenPath = null;
  function rvBaseBuild() {
    const host = $('base-view'); if (!host || rvBaseHost) return;
    const parked = h('div'); parked.hidden = true; while (host.firstChild) parked.appendChild(host.firstChild);
    host.className = 'rvb-host'; host.appendChild(parked);
    rvBaseHost = h('div', 'rvb-page'); host.appendChild(rvBaseHost);
  }
  async function rvBaseShow(path) {
    rvBaseBuild();
    if (rvBaseOpenPath === path && rvBaseHost.firstChild) { const st = rvbState.get(rvBaseHost.firstChild); if (st) { rvGetNotesMeta(true).then(() => rvbRender(st)); return; } }
    rvBaseOpenPath = path; rvBaseHost.innerHTML = '';
    const mount = h('div'); rvBaseHost.appendChild(mount);
    let d;
    try { d = await rvJson('/api/base?path=' + encodeURIComponent(path)); } catch (e) { mount.innerHTML = '<p class="rvb-empty">' + besc(e.message) + '</p>'; return; }
    if (rvBaseOpenPath !== path) return;
    if (!d.data) { mount.innerHTML = '<div class="rvb-empty">This base file is not valid YAML: ' + besc(d.error || '') + '</div>'; return; }
    await rvGetNotesMeta(true);
    rvbMount(mount, { path, data: d.data, thisRow: { path, properties: {} } });
  }
  async function rvNewBase(intoTab, pane) {
    let folder = '';
    if (currentFile && currentFile.includes('/') && rvSettings.newNoteLocation === 'current') folder = currentFile.split('/').slice(0, -1).join('/') + '/';
    try {
      const r = await rvJson('/api/base?path=' + encodeURIComponent(folder + 'Untitled.base'), { method: 'POST', body: JSON.stringify({ views: [{ type: 'table', name: 'Table', order: ['file.name', 'file.mtime'] }] }), headers: { 'Content-Type': 'application/json' } });
      await rvLoadBases(); renderSidebar(files);
      if (pane === 'b') { const t = rvBTab(); if (t && t.type === 'new') { Object.assign(t, { type: 'base', path: r.path }); rvBSave(); rvBRender(); } else rvSplitOpen({ type: 'base', path: r.path }); }
      else rvOpenBaseFile(r.path, intoTab);
    } catch (e) { rvToast('Could not create base: ' + e.message, true); }
  }
  // A base in the right-hand pane.
  async function rvBBase(t, body) {
    body.classList.add('rvb-in-b');
    if (!rvBases.includes(t.path)) await rvLoadBases();
    if (!rvBases.includes(t.path)) { body.innerHTML = '<p class="rv-empty-note rv-b-pad">This base no longer exists.</p>'; return; }
    const mount = h('div', 'rvb-b-mount'); body.appendChild(mount);
    let d; try { d = await rvJson('/api/base?path=' + encodeURIComponent(t.path)); } catch (e) { mount.innerHTML = '<p class="rvb-empty">' + besc(e.message) + '</p>'; return; }
    if (!mount.isConnected) return;
    if (!d.data) { mount.innerHTML = '<div class="rvb-empty">This base file is not valid YAML: ' + besc(d.error || '') + '</div>'; return; }
    await rvGetNotesMeta(true);
    const st = rvbMount(mount, { path: t.path, data: d.data, thisRow: { path: t.path, properties: {} } });
    st.inPaneB = true;
  }
  // Two views of one base (left and right) stay in step: a save re-reads the other one.
  function rvbSiblings(st) {
    document.querySelectorAll('.rvb').forEach(el => { const o = rvbState.get(el); if (o && o !== st && o.path && o.path === st.path) { o.data = JSON.parse(JSON.stringify(st.data)); if (o.viewIdx >= (o.data.views || []).length) o.viewIdx = 0; rvbRender(o); } });
  }
  function rvOpenBaseFile(path, intoTab) {
    let t = tabs.find(x => x.type === 'base' && x.file === path);
    if (!t) {
      const cur = intoTab || rvActiveTab();
      if (cur && (cur.type === 'new' || (cur.type === 'base' && !cur.file))) t = cur;
      else { tabCounter++; t = { id: 'tab-' + tabCounter }; tabs.push(t); }
      Object.assign(t, { type: 'base', file: path, title: baseName(path).replace(/\.base$/, ''), icon: 'table_view' });
    }
    activateTab(t.id);
  }
  renderBaseView = function () { const t = rvActiveTab(); if (t && t.type === 'base' && t.file) rvBaseShow(t.file); };
  // "New base" anywhere (new-tab pages, commands) creates a real .base file.
  document.addEventListener('click', e => {
    const b = e.target.closest && e.target.closest('[data-newtab-action="base"]'); if (!b) return;
    e.stopImmediatePropagation(); e.preventDefault(); rvNewBase();
  }, true);
  cmdCommands.push({ id: 'new-base', label: 'Create new base', icon: 'table_view', hotkey: '', action: () => rvNewBase() });
  // Explorer lists bases; clicking a file (note, base, canvas) replaces a New tab / canvas / base tab.
  const _rvbSidebar = renderSidebar;
  renderSidebar = function (list) {
    const r = _rvbSidebar((list || []).concat(rvBases.filter(b => !(list || []).includes(b))));
    document.querySelectorAll('#sidebar .sidebar-file[data-file$=".base"]').forEach(b => {
      if (!b.querySelector('.rv-file-badge')) b.insertAdjacentHTML('beforeend', '<span class="rv-file-badge">BASE</span>');
      const t = rvActiveTab(); b.classList.toggle('rv-canvas-active', !!(t && t.type === 'base' && t.file === b.dataset.file));
    });
    return r;
  };
  const _rvbOpen = openFile;
  openFile = async function (path) {
    if (/\.base$/i.test(path || '')) { rvOpenBaseFile(path); return; }
    const t = rvActiveTab();
    if (t && /\.md$/i.test(path || '') && (t.type === 'new' || t.type === 'canvas' || t.type === 'base')) {
      Object.assign(t, { type: 'workspace', file: path, title: baseName(path), icon: 'description' });
      activateTab(t.id); // shows the note view, which opens the file
      return;
    }
    return _rvbOpen.apply(this, arguments);
  };
  window._openFile = openFile;
  const _rvbLoad = loadFiles;
  loadFiles = async function () { rvNotesMeta = null; await rvLoadBases(); return _rvbLoad.apply(this, arguments); };
  const _rvbSaveFile = saveFile;
  saveFile = async function () { const r = await _rvbSaveFile.apply(this, arguments); rvNotesMeta = null; return r; };
  // Coming back to a base tab shows fresh results.
  const _rvbActivate = activateTab;
  activateTab = function (id) {
    const r = _rvbActivate(id);
    const t = tabs.find(x => x.id === id);
    if (t && t.type === 'base') { $('status-file').textContent = t.file || 'Base'; $('status-view').textContent = 'Base'; }
    return r;
  };

  // ---------- ```base blocks inside notes ----------
  async function rvRenderBaseBlock(el, yamlText) {
    let data;
    try { data = await rvJson('/api/parse-yaml', { method: 'POST', body: yamlText, headers: { 'Content-Type': 'text/plain' } }); }
    catch (e) { el.innerHTML = '<div class="rvb-empty">Base: ' + besc(e.message) + '</div>'; return; }
    if (!data || typeof data !== 'object' || Array.isArray(data)) data = {};
    await rvGetNotesMeta().catch(() => {});
    const row = (rvNotesMeta || []).find(r => r.path === currentFile) || (currentFile ? { path: currentFile, properties: {} } : null);
    rvbMount(el, { data, embedded: true, thisRow: row });
  }
  const _rvbPrev = updatePreview;
  updatePreview = async function () {
    const r = await _rvbPrev.apply(this, arguments);
    const pv = $('preview-content');
    if (pv) pv.querySelectorAll('pre > code.language-base').forEach(code => { const box = h('div', 'rvb-embed'); code.parentElement.replaceWith(box); rvRenderBaseBlock(box, code.textContent); });
    return r;
  };
  window.rvRenderBaseBlock = rvRenderBaseBlock;
  rvLoadBases().then(() => renderSidebar(files));

  // ================= FILE EXPLORER CONTEXT MENU =================
  // Right-click any file (note, base, canvas) or folder in the explorer.
  const rvKind = p => /\.base$/i.test(p) ? 'base' : /\.canvas$/i.test(p) ? 'canvas' : 'note';
  const rvExt = p => (p.match(/\.[^./]+$/) || [''])[0];
  function rvCtxMenu(x, y, items) {
    document.querySelectorAll('.rv-ctx').forEach(m => m.remove());
    const m = h('div', 'rv-menu rv-ctx');
    items.forEach(it => {
      if (it === '-') { m.appendChild(h('div', 'rv-menu-sep')); return; }
      const b = h('button', 'rv-menu-item' + (it.danger ? ' danger' : ''), '<span class="material-symbols-outlined">' + it.icon + '</span><span>' + esc(it.label) + '</span>');
      b.type = 'button'; b.onclick = e => { e.stopPropagation(); m.remove(); it.run(); }; m.appendChild(b);
    });
    document.body.appendChild(m);
    const r = m.getBoundingClientRect();
    m.style.left = Math.max(4, Math.min(x, innerWidth - (r.width || 240) - 4)) + 'px';
    m.style.top = Math.max(4, Math.min(y, innerHeight - (r.height || 300) - 4)) + 'px';
    const off = e => { if (!m.contains(e.target)) { m.remove(); document.removeEventListener('mousedown', off, true); document.removeEventListener('keydown', esc_, true); } };
    const esc_ = e => { if (e.key === 'Escape') { m.remove(); document.removeEventListener('mousedown', off, true); document.removeEventListener('keydown', esc_, true); } };
    setTimeout(() => { document.addEventListener('mousedown', off, true); document.addEventListener('keydown', esc_, true); }, 0);
    return m;
  }
  // Open a file of any kind in a new main-area tab.
  function rvOpenInNewTab(path) {
    tabCounter++; const t = { id: 'tab-' + tabCounter, type: 'new', title: 'New tab', icon: 'tab' }; tabs.push(t);
    activateTab(t.id); openFile(path);
  }
  function rvOpenRight(path) {
    const k = rvKind(path);
    if (k === 'canvas') { rvToast('Canvases open in the main area'); rvOpenCanvasFile(path); return; }
    rvSplitOpen(k === 'base' ? { type: 'base', path } : { type: 'note', path });
  }
  // Rename or move any file; every open tab (both panes) follows it.
  async function rvRenamePath(from, to) {
    if (!to || to === from) return null;
    if (from === currentFile && dirty) await saveFile();
    if (rvKind(from) === 'canvas' && rvc.path === from && typeof rvcFlush === 'function') rvcFlush();
    let r;
    try { r = await rvJson('/api/rename?from=' + encodeURIComponent(from) + '&to=' + encodeURIComponent(to), { method: 'POST' }); }
    catch (e) { rvToast(e.message, true); return null; }
    const np = r.path;
    tabs.forEach(t => { if (t.file === from) { t.file = np; t.title = baseName(np).replace(/\.(base|canvas)$/, ''); } });
    (rvB.tabs || []).forEach(t => { if (t.path === from) t.path = np; });
    if (rvc.path === from) rvc.path = np;
    if (rvBaseOpenPath === from) rvBaseOpenPath = null;
    navBack.forEach((p, i) => { if (p === from) navBack[i] = np; });
    rvEmbedCache.clear(); rvNotesMeta = null;
    const wasCurrent = currentFile === from;
    if (wasCurrent) currentFile = null;
    await rvLoadCanvases(); await loadFiles();
    if (wasCurrent) await openFile(np);
    else if (currentFile) { try { const c = (await rvJson('/api/file?path=' + encodeURIComponent(currentFile))).content; const ta = $('editor-textarea'); if (!dirty && ta.value !== c) { ta.value = c; updatePreview(); } } catch (_) {} }
    renderTabs(); rvBSave(); rvBRender();
    const at = rvActiveTab(); if (at && (at.type === 'base' || at.type === 'canvas') && at.file === np) activateTab(at.id);
    rvToast((dirName(from) === dirName(np) ? 'Renamed to ' : 'Moved to ') + np + (r.linksUpdated ? ' · ' + r.linksUpdated + ' note' + (r.linksUpdated === 1 ? '' : 's') + ' updated' : ''));
    return np;
  }
  async function rvRenameAsk(path) {
    const ext = rvExt(path);
    const input = await rvPrompt('Rename ' + rvKind(path), path.slice(0, path.length - ext.length), 'folder/new name');
    if (!input) return;
    rvRenamePath(path, input.toLowerCase().endsWith(ext.toLowerCase()) ? input : input + ext);
  }
  async function rvMoveAsk(path) {
    const folders = [...new Set(allFiles.concat(rvBases, rvCanvases).map(dirName))].filter(Boolean).sort();
    const choice = await rvPick('Move file to...', [{ label: '/ (vault root)', value: '\u0000root' }].concat(folders.map(f => ({ label: f, value: f }))), 'Folder');
    if (choice === null || choice === undefined) return;
    const folder = choice === '\u0000root' ? '' : choice;
    rvRenamePath(path, (folder ? folder + '/' : '') + path.split('/').pop());
  }
  async function rvDeletePath(path) {
    if (path === currentFile) { deleteCurrent(); return; }
    if (rvSettings.confirmDelete && !await rvConfirm('Delete file', 'Move "' + path.split('/').pop() + '" to the vault .trash folder?', 'Delete')) return;
    if (rvc.path === path && rvc.saveTimer) { clearTimeout(rvc.saveTimer); rvc.saveTimer = null; }
    try { await rvJson('/api/file?path=' + encodeURIComponent(path), { method: 'DELETE' }); } catch (e) { rvToast(e.message, true); return; }
    // Tabs showing the file become New tabs.
    tabs.forEach(t => { if (t.file === path) Object.assign(t, { type: 'new', file: null, title: 'New tab', icon: 'tab' }); });
    rvB.tabs = (rvB.tabs || []).map(t => t.path === path ? Object.assign(t, { type: 'new', path: null }) : t);
    if (rvc.path === path) rvc.path = null;
    if (rvBaseOpenPath === path) rvBaseOpenPath = null;
    rvNotesMeta = null; rvEmbedCache.clear();
    await rvLoadCanvases(); await loadFiles();
    renderTabs(); rvBSave(); rvBRender();
    const at = rvActiveTab(); if (at) activateTab(at.id);
    rvToast('Moved to .trash');
  }
  async function rvCopyPath(path) {
    const k = rvKind(path), ext = rvExt(path), stem = path.slice(0, path.length - ext.length);
    try {
      let np;
      if (k === 'note') {
        const content = (await rvJson('/api/file?path=' + encodeURIComponent(path))).content;
        let n = 1; while (allFiles.includes(stem + ' ' + n + ext)) n++;
        np = (await rvJson('/api/file?path=' + encodeURIComponent(stem + ' ' + n + ext), { method: 'POST', body: content, headers: { 'Content-Type': 'text/plain' } })).path;
      } else {
        const api = k === 'base' ? '/api/base' : '/api/canvas';
        const d = await rvJson(api + '?path=' + encodeURIComponent(path));
        const data = k === 'base' ? d.data : d;
        if (!data) throw new Error('The file could not be read');
        np = (await rvJson(api + '?path=' + encodeURIComponent(stem + ' 1' + ext), { method: 'POST', body: JSON.stringify(data), headers: { 'Content-Type': 'application/json' } })).path;
      }
      await rvLoadCanvases(); await loadFiles();
      rvToast('Copied to ' + np);
    } catch (e) { rvToast('Copy failed: ' + e.message, true); }
  }
  async function rvToggleBookmark(path) {
    await loadBookmarks();
    const on = flatBookmarks(bookmarkItems, []).some(b => b.type === 'file' && b.path === path);
    try {
      bookmarkItems = await rvJson('/api/bookmarks?path=' + encodeURIComponent(path), { method: on ? 'DELETE' : 'POST' });
      rvToast(on ? 'Bookmark removed' : 'Bookmarked');
      if (activeRightPanel === 'bookmarks') updateRightPanel('bookmarks');
    } catch (e) { rvToast(e.message, true); }
  }
  function rvFileMenu(path, x, y) {
    const k = rvKind(path), name = path.split('/').pop(), link = k === 'note' ? name.replace(/\.md$/, '') : name;
    rvCtxMenu(x, y, [
      { icon: 'tab', label: 'Open in new tab', run: () => rvOpenInNewTab(path) },
      { icon: 'vertical_split', label: 'Open to the right', run: () => rvOpenRight(path) },
      '-',
      { icon: 'content_copy', label: 'Make a copy', run: () => rvCopyPath(path) },
      { icon: 'drive_file_move', label: 'Move file to...', run: () => rvMoveAsk(path) },
      { icon: 'bookmark', label: 'Bookmark...', run: () => rvToggleBookmark(path) },
      '-',
      { icon: 'link', label: 'Copy link', run: () => copyText((k === 'note' ? '[[' : '![[') + link + ']]', 'Link') },
      { icon: 'folder_open', label: 'Copy path', run: () => copyText(path, 'Path') },
      '-',
      { icon: 'edit', label: 'Rename...', run: () => rvRenameAsk(path) },
      { icon: 'delete', label: 'Delete', danger: true, run: () => rvDeletePath(path) },
    ]);
  }
  function rvFolderMenu(folder, x, y) {
    const inFolder = async (kind) => {
      const name = await rvPrompt(kind === 'note' ? 'New note in ' + folder : kind === 'base' ? 'New base in ' + folder : 'New canvas in ' + folder, 'Untitled', 'Name'); if (!name) return;
      const ext = kind === 'note' ? '.md' : '.' + kind, p = folder + '/' + (name.endsWith(ext) ? name : name + ext);
      try {
        if (kind === 'note') { const r = await rvJson('/api/file?path=' + encodeURIComponent(p), { method: 'POST', body: '', headers: { 'Content-Type': 'text/plain' } }); await loadFiles(); openFile(r.path); }
        else if (kind === 'base') { const r = await rvJson('/api/base?path=' + encodeURIComponent(p), { method: 'POST', body: JSON.stringify({ filters: { and: ['file.inFolder(' + JSON.stringify(folder) + ')'] }, views: [{ type: 'table', name: 'Table', order: ['file.name', 'file.mtime'] }] }), headers: { 'Content-Type': 'application/json' } }); await loadFiles(); rvOpenBaseFile(r.path); }
        else { const r = await rvJson('/api/canvas?path=' + encodeURIComponent(p), { method: 'POST', body: JSON.stringify({ nodes: [], edges: [] }), headers: { 'Content-Type': 'application/json' } }); await rvLoadCanvases(); await loadFiles(); rvOpenCanvasFile(r.path); }
      } catch (e) { rvToast(e.message, true); }
    };
    rvCtxMenu(x, y, [
      { icon: 'edit_note', label: 'New note', run: () => inFolder('note') },
      { icon: 'dashboard', label: 'New canvas', run: () => inFolder('canvas') },
      { icon: 'table_view', label: 'New base', run: () => inFolder('base') },
      '-',
      { icon: 'folder_open', label: 'Copy path', run: () => copyText(folder, 'Path') },
    ]);
  }
  if ($('sidebar')) $('sidebar').addEventListener('contextmenu', e => {
    const f = e.target.closest('.sidebar-file[data-file]'), d = !f && e.target.closest('[data-folder]');
    if (!f && !d) return;
    e.preventDefault(); e.stopPropagation();
    if (f) rvFileMenu(f.dataset.file, e.clientX, e.clientY); else rvFolderMenu(d.dataset.folder, e.clientX, e.clientY);
  });
  // F2 / "Rename file" on a base or canvas tab renames that file.
  const _rvFmRename = renameCurrent;
  renameCurrent = function () { const t = rvActiveTab(); if (t && (t.type === 'base' || t.type === 'canvas') && t.file) return rvRenameAsk(t.file); return _rvFmRename.apply(this, arguments); };

  // ---------- Go to file: bases and canvases too ----------
  const _rvFmQS = renderQSResults;
  renderQSResults = function (q) {
    const saved = files;
    files = files.concat(rvBases, rvCanvases).filter((f, i, a) => a.indexOf(f) === i);
    try { return _rvFmQS.apply(this, arguments); } finally { files = saved; }
  };

  // ---------- ![[X.base]] and ![[X.canvas]] embeds ----------
  const _rvFmEmbed = rvEmbedHtml;
  rvEmbedHtml = async function (target, section, depth) {
    const t = String(target || '').trim();
    if (/\.(base|canvas)$/i.test(t)) {
      const all = /\.base$/i.test(t) ? rvBases : rvCanvases, tl = t.toLowerCase();
      const path = all.find(p => p.toLowerCase() === tl) || all.find(p => p.split('/').pop().toLowerCase() === tl.split('/').pop());
      if (!path) return null;
      if (/\.base$/i.test(path)) return '<div class="rvb-embed rvb-embed-slot" data-base="' + esc(path) + '" data-view="' + esc(section || '') + '"></div>';
      return '<div class="rv-canvas-embed"><span class="material-symbols-outlined">dashboard</span><span>' + esc(path.split('/').pop().replace(/\.canvas$/, '')) + '</span><a class="rvb-link" data-open-canvas="' + esc(path) + '">Open canvas</a></div>';
    }
    return _rvFmEmbed.apply(this, arguments);
  };
  async function rvMountBaseSlot(slot) {
    if (slot.dataset.mounted) return; slot.dataset.mounted = '1';
    const path = slot.dataset.base;
    let d; try { d = await rvJson('/api/base?path=' + encodeURIComponent(path)); } catch (e) { slot.textContent = e.message; return; }
    if (!d.data) { slot.innerHTML = '<div class="rvb-empty">' + esc(path) + ' is not valid YAML</div>'; return; }
    await rvGetNotesMeta().catch(() => {});
    const row = (rvNotesMeta || []).find(r => r.path === currentFile) || (currentFile ? { path: currentFile, properties: {} } : null);
    rvbMount(slot, { path, data: d.data, viewName: slot.dataset.view || null, thisRow: row });
  }
  new MutationObserver(muts => {
    for (const m of muts) for (const n of m.addedNodes) {
      if (n.nodeType !== 1) continue;
      if (n.matches && n.matches('.rvb-embed-slot')) rvMountBaseSlot(n);
      if (n.querySelectorAll) n.querySelectorAll('.rvb-embed-slot').forEach(rvMountBaseSlot);
    }
  }).observe(document.body, { childList: true, subtree: true });
  document.addEventListener('click', e => { const a = e.target.closest && e.target.closest('[data-open-canvas]'); if (a) { e.preventDefault(); e.stopPropagation(); rvOpenCanvasFile(a.dataset.openCanvas); } }, true);

  // ================= VIEW "..." MENU (both panes) =================
  // The More-options menu on a note, base or canvas, in the left or right pane.
  const rvReading = () => !!document.querySelector('.view-mode-btn[aria-pressed="true"][data-view-mode="preview"]');
  var RV_IS_MAC = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent || '');
  function rvMenuAt(anchor, build, cls) {
    document.querySelectorAll('#rv-vh-menu,.rv-submenu').forEach(x => x.remove());
    const m = h('div', 'rv-menu ' + (cls || '')); m.id = 'rv-vh-menu';
    const closeAll = () => document.querySelectorAll('#rv-vh-menu,.rv-submenu').forEach(x => x.remove());
    const add = (box, it) => {
      if (it === '-') { if (box.lastChild && !box.lastChild.classList.contains('rv-menu-sep')) box.appendChild(h('div', 'rv-menu-sep')); return; }
      const b = h('button', 'rv-menu-item' + (it.danger ? ' danger' : ''), '<span class="material-symbols-outlined">' + it.icon + '</span><span>' + esc(it.label) + '</span>' +
        (it.sub ? '<span class="material-symbols-outlined rv-menu-chev">chevron_right</span>' : it.checked ? '<span class="material-symbols-outlined rv-menu-chev">check</span>' : ''));
      b.type = 'button';
      if (it.sub) {
        const open = () => {
          document.querySelectorAll('.rv-submenu').forEach(x => x.remove());
          const sm = h('div', 'rv-menu rv-submenu'); it.sub.forEach(x => add(sm, x)); document.body.appendChild(sm);
          const r = b.getBoundingClientRect(), w = sm.getBoundingClientRect().width || 220;
          sm.style.top = r.top - 5 + 'px';
          sm.style.left = (r.right + w + 4 > innerWidth ? r.left - w - 4 : r.right + 4) + 'px';
        };
        b.onmouseenter = open; b.onclick = e => { e.stopPropagation(); open(); };
      } else {
        b.onmouseenter = () => { if (box === m) document.querySelectorAll('.rv-submenu').forEach(x => x.remove()); };
        b.onclick = e => { e.stopPropagation(); closeAll(); it.run(); };
      }
      box.appendChild(b);
    };
    build().forEach(it => add(m, it));
    while (m.lastChild && m.lastChild.classList.contains('rv-menu-sep')) m.lastChild.remove();
    document.body.appendChild(m);
    const r = anchor.getBoundingClientRect();
    m.style.top = (r.bottom + 4) + 'px'; m.style.right = Math.max(4, innerWidth - r.right) + 'px';
    const mh = m.getBoundingClientRect().height; if (mh && r.bottom + 4 + mh > innerHeight) m.style.top = Math.max(4, innerHeight - mh - 8) + 'px';
    setTimeout(() => document.addEventListener('mousedown', function off(e) { if (!e.target.closest('#rv-vh-menu,.rv-submenu')) { closeAll(); document.removeEventListener('mousedown', off, true); } }, true), 0);
    return m;
  }
  async function rvSystemOpen(path, reveal) {
    try { await rvJson('/api/reveal?path=' + encodeURIComponent(path) + (reveal ? '&reveal=1' : ''), { method: 'POST' }); }
    catch (e) { rvToast(e.message, true); }
  }
  var rvVaultAbs = null;
  async function rvSystemPath(path) {
    if (!rvVaultAbs) { try { rvVaultAbs = (await rvJson('/api/vault-info')).path; } catch (_) { rvVaultAbs = ''; } }
    return (rvVaultAbs ? rvVaultAbs.replace(/\/+$/, '') + '/' : '') + path;
  }
  function rvOpenInWindow(path) {
    const url = location.origin + location.pathname + '#open=' + encodeURIComponent(path) + '&popout=1';
    const wnd = window.open(url, '_blank', 'popup,width=980,height=820');
    if (!wnd) rvToast('The browser blocked the new window', true);
  }
  // A pop-out window shows just the file: no sidebars or split.
  (function rvPopoutBoot() {
    const m = /^#open=([^&]+)(&popout=1)?/.exec(location.hash || ''); if (!m) return;
    const path = decodeURIComponent(m[1]);
    if (m[2]) { document.documentElement.classList.add('rv-popout'); rvB.open = false; }
    const _load = loadFiles; let done = false;
    loadFiles = async function () {
      const r = await _load.apply(this, arguments);
      if (!done) { done = true; history.replaceState(null, '', location.pathname); setTimeout(() => openFile(path), 0); if (m[2]) document.title = path.split('/').pop().replace(/\.md$/, ''); }
      return r;
    };
  })();
  function rvShowSidePanel(p) {
    const right = $('rv-right'); if (right && right.hidden) rvToggleSide('right');
    const b = document.querySelector('.right-panel-btn[data-right-panel="' + p + '"]'); if (b && activeRightPanel !== p) b.click();
  }
  async function rvAddFileProperty(path) {
    const key = await rvPrompt('Add file property', '', 'Property name'); if (!key) return;
    if (path === currentFile && dirty) await saveFile();
    try {
      await rvJson('/api/property?path=' + encodeURIComponent(path), { method: 'POST', body: JSON.stringify({ key: key.trim(), value: null }), headers: { 'Content-Type': 'application/json' } });
      const c = (await rvJson('/api/file?path=' + encodeURIComponent(path))).content;
      if (path === currentFile) {
        const ta = $('editor-textarea'); ta.value = c; dirty = false; updatePreview();
        // Put the cursor after "key:" so a value can be typed straight away.
        const at = c.search(new RegExp('^' + key.trim().replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + ':', 'm'));
        if (at >= 0 && rvLive) { const end = c.indexOf('\n', at); rvLive.setSelection(end < 0 ? c.length : end, end < 0 ? c.length : end); rvLive.focus && rvLive.focus(); }
      } else rvBRender();
      rvNotesMeta = null;
      rvToast('Added property “' + key.trim() + '”');
    } catch (e) { rvToast(e.message, true); }
  }
  function rvFindIn(pane, replace) {
    const ed = pane === 'b' ? rvBEditor : rvLive;
    if (pane === 'a' && !$('workspace-view').hidden && rvReading()) toggleEditPreview();
    if (pane === 'b') { const t = rvBTab(); if (t && t.mode !== 'edit') { t.mode = 'edit'; rvBSave(); rvBRender(); setTimeout(() => rvBEditor && rvBEditor.find(replace), 120); return; } }
    if (ed && ed.find) ed.find(replace); else rvToast('Switch to editing view to search this note');
  }
  function rvViewMenuItems(pane, kind, path) {
    const isNote = kind === 'note', isA = pane === 'a', t = isA ? null : rvBTab();
    const reading = isA ? rvReading() : (t && t.mode !== 'edit');
    const items = [];
    if (isNote) {
      items.push({ icon: 'link', label: 'Backlinks in document', checked: !!rvSettings.backlinksInDoc, run: () => { rvSet('backlinksInDoc', !rvSettings.backlinksInDoc); if (currentFile) updatePreview(); if (!isA) rvBRender(); } });
      items.push({ icon: reading ? 'edit_note' : 'chrome_reader_mode', label: reading ? 'Editing view' : 'Reading view', run: () => { if (isA) toggleEditPreview(); else { t.mode = reading ? 'edit' : 'read'; rvBSave(); rvBRender(); } } });
      items.push({ icon: 'code', label: rvSettings.editingMode === 'source' ? 'Live Preview' : 'Source mode', run: () => rvSet('editingMode', rvSettings.editingMode === 'source' ? 'live' : 'source') });
      items.push('-');
    }
    const spec = kind === 'base' ? { type: 'base', path } : { type: 'note', path };
    if (kind !== 'canvas') {
      items.push({ icon: 'vertical_split', label: 'Split right', run: () => { rvSplitDir('right'); rvSplitOpen(Object.assign({}, spec)); } });
      items.push({ icon: 'horizontal_split', label: 'Split down', run: () => { rvSplitDir('down'); rvSplitOpen(Object.assign({}, spec)); } });
    }
    items.push({ icon: 'open_in_new', label: 'Open in new window', run: () => rvOpenInWindow(path) });
    items.push('-');
    items.push({ icon: 'edit', label: 'Rename...', run: () => rvRenameAsk(path) });
    items.push({ icon: 'drive_file_move', label: 'Move file to...', run: () => rvMoveAsk(path) });
    items.push({ icon: 'bookmark', label: 'Bookmark...', run: () => rvToggleBookmark(path) });
    if (isNote) {
      if (isA) items.push({ icon: 'call_merge', label: 'Merge entire file with...', run: mergeCurrentInto });
      items.push({ icon: 'playlist_add', label: 'Add file property', run: () => rvAddFileProperty(path) });
      if (isA) items.push({ icon: 'picture_as_pdf', label: 'Export to PDF...', run: exportPdf });
      items.push('-');
      items.push({ icon: 'search', label: 'Find...', run: () => rvFindIn(pane, false) });
      items.push({ icon: 'find_replace', label: 'Replace...', run: () => rvFindIn(pane, true) });
    }
    items.push('-');
    items.push({ icon: 'content_copy', label: 'Copy path', sub: [
      { icon: 'link', label: 'Copy Rust Vault URL', run: () => copyText(location.origin + '/#open=' + encodeURIComponent(path), 'URL') },
      { icon: 'description', label: 'Copy file path', run: () => copyText(path, 'Path') },
      { icon: 'computer', label: 'Copy system path', run: async () => copyText(await rvSystemPath(path), 'System path') },
    ] });
    if (isNote && isA) items.push({ icon: 'history', label: 'Open version history', run: rvOpenRecovery });
    if (isNote) items.push({ icon: 'view_sidebar', label: 'Open linked view', sub: [
      { icon: 'link', label: 'Open backlinks', run: () => { if (path !== currentFile) openFile(path); rvShowSidePanel('backlinks'); } },
      { icon: 'call_made', label: 'Open outgoing links', run: () => { if (path !== currentFile) openFile(path); rvShowSidePanel('outgoing'); } },
      { icon: 'format_list_bulleted', label: 'Open outline', run: () => { if (path !== currentFile) openFile(path); rvShowSidePanel('outline'); } },
      { icon: 'tune', label: 'Open file properties', run: () => { if (path !== currentFile) openFile(path); rvShowSidePanel('properties'); } },
      { icon: 'hub', label: 'Open graph', run: () => rvSplitOpen({ type: 'graph' }) },
    ] });
    items.push('-');
    items.push({ icon: 'open_in_new', label: 'Open in default app', run: () => rvSystemOpen(path, false) });
    items.push({ icon: 'folder_open', label: RV_IS_MAC ? 'Reveal in Finder' : 'Show in system explorer', run: () => rvSystemOpen(path, true) });
    items.push({ icon: 'my_location', label: 'Reveal file in navigation', run: () => rvRevealPath(path) });
    items.push('-');
    items.push({ icon: 'delete', label: 'Delete file', danger: true, run: () => rvDeletePath(path) });
    return items;
  }
  function rvRevealPath(path) {
    rvLeftShow('files');
    const saved = currentFile; currentFile = path;
    try { rvRevealCurrent(); } finally { currentFile = saved; }
    const el = document.querySelector('#sidebar .sidebar-file[data-file="' + CSS.escape(path) + '"]');
    if (el) { el.scrollIntoView({ block: 'center' }); el.classList.add('rv-flash'); setTimeout(() => el.classList.remove('rv-flash'), 1200); }
  }
  // Split direction: right (side by side) or down (stacked).
  function rvSplitDir(dir) {
    rvB.dir = dir === 'down' ? 'down' : 'right';
    const c = $('rv-center'); if (c) c.classList.toggle('rv-split-down', rvB.dir === 'down');
    rvBSave();
  }
  var _rvBSaveVm = rvBSave;
  rvBSave = function () {
    _rvBSaveVm();
    try { const o = JSON.parse(localStorage.getItem(RVB_KEY) || '{}'); o.dir = rvB.dir || 'right'; localStorage.setItem(RVB_KEY, JSON.stringify(o)); } catch (_) {}
  };
  if (rvB.dir === 'down') { const c = $('rv-center'); if (c) c.classList.add('rv-split-down'); }
  // Left pane "..." menu.
  rvVhMenu = function (anchor) {
    if ($('rv-vh-menu')) { document.querySelectorAll('#rv-vh-menu,.rv-submenu').forEach(x => x.remove()); return; }
    const t = rvActiveTab();
    const path = t && (t.type === 'base' || t.type === 'canvas') ? t.file : currentFile;
    if (!path) { rvMenuAt(anchor, () => [{ icon: 'close', label: 'Close tab', run: () => t && closeTab(t.id) }]); return; }
    rvMenuAt(anchor, () => rvViewMenuItems('a', rvKind(path), path).concat(['-', { icon: 'close', label: 'Close tab', run: () => t && closeTab(t.id) }]));
  };
  // Right pane "..." menu.
  rvBMenu = function (anchor) {
    if ($('rv-vh-menu')) { document.querySelectorAll('#rv-vh-menu,.rv-submenu').forEach(x => x.remove()); return; }
    const t = rvBTab();
    const tail = ['-', { icon: 'west', label: 'Open in left pane', run: () => t && t.path && openFile(t.path) }, { icon: 'close', label: 'Close tab', run: () => rvBCloseTab(rvB.active) }, { icon: 'close_fullscreen', label: 'Close split pane', run: rvSplitClose }];
    if (t && (t.type === 'note' || t.type === 'base') && t.path) rvMenuAt(anchor, () => rvViewMenuItems('b', t.type === 'base' ? 'base' : 'note', t.path).concat(tail));
    else rvMenuAt(anchor, () => tail.slice(2));
  };
  cmdCommands.push(
    { id: 'split-down', label: 'Split down', icon: 'horizontal_split', hotkey: '', action: () => { rvSplitDir('down'); if (currentFile) rvSplitOpen({ type: 'note', path: currentFile }); else rvSplitOpen({ type: 'new' }); } },
    { id: 'open-in-new-window', label: 'Open current file in new window', icon: 'open_in_new', hotkey: '', action: () => { const t = rvActiveTab(), p = t && t.file || currentFile; if (p) rvOpenInWindow(p); } },
    { id: 'reveal-in-finder', label: RV_IS_MAC ? 'Reveal current file in Finder' : 'Show current file in system explorer', icon: 'folder_open', hotkey: '', action: () => { const t = rvActiveTab(), p = t && t.file || currentFile; if (p) rvSystemOpen(p, true); } },
    { id: 'add-file-property', label: 'Add file property', icon: 'playlist_add', hotkey: '', action: () => currentFile && rvAddFileProperty(currentFile) },
  );
  var _rvSplitCmd = cmdCommands.find(c => c.id === 'split-right');
  if (_rvSplitCmd) { const a = _rvSplitCmd.action; _rvSplitCmd.action = () => { rvSplitDir('right'); a(); }; }

  // ================= FOLDERS + DRAG AND DROP (file explorer) =================
  var rvFolders = [];
  async function rvLoadFolders() { try { rvFolders = await rvJson('/api/folders'); } catch (_) { rvFolders = []; } }
  var RV_DIR_MARK = '\u0001rvdir';
  // Empty folders have no files to hang off, so a hidden marker entry keeps them in the tree.
  var _rvFoSidebar = renderSidebar;
  renderSidebar = function (list) {
    list = list || [];
    const hasContent = new Set();
    list.forEach(f => { const parts = f.split('/'); parts.pop(); parts.forEach((_, i) => hasContent.add(parts.slice(0, i + 1).join('/'))); });
    const marks = rvFolders.filter(d => !hasContent.has(d)).map(d => d + '/' + RV_DIR_MARK);
    const r = _rvFoSidebar(list.concat(marks));
    document.querySelectorAll('#sidebar .sidebar-file[data-file$="' + RV_DIR_MARK + '"]').forEach(b => {
      // Undo the marker's +1 in every ancestor folder's count.
      const parts = b.dataset.file.split('/'); parts.pop();
      parts.forEach((_, i) => {
        const fb = document.querySelector('#sidebar [data-folder="' + CSS.escape(parts.slice(0, i + 1).join('/')) + '"]');
        const c = fb && fb.lastElementChild; if (c && /^\d+$/.test(c.textContent)) c.textContent = String(Math.max(0, +c.textContent - 1));
      });
      b.remove();
    });
    rvExplorerDnD();
    return r;
  };
  var _rvFoLoad = loadFiles;
  loadFiles = async function () { await rvLoadFolders(); return _rvFoLoad.apply(this, arguments); };

  // New folder: a real (empty) folder, named straight away.
  async function rvNewFolder(parent) {
    const base = parent ? parent + '/' : '';
    let name = 'Untitled', n = 1; while (rvFolders.includes(base + name)) name = 'Untitled ' + (n++);
    const input = await rvPrompt(parent ? 'New folder in ' + parent : 'New folder', name, 'Folder name'); if (!input) return;
    try {
      const r = await rvJson('/api/folder?path=' + encodeURIComponent(base + input.replace(/^\/+|\/+$/g, '')), { method: 'POST' });
      folderState[r.path] = true; if (parent) folderState[parent] = true;
      await loadFiles(); rvRevealFolder(r.path);
      rvToast('Created folder ' + r.path);
    } catch (e) { rvToast(e.message, true); }
  }
  newFolderNote = () => rvNewFolder('');
  { const c = cmdCommands.find(x => x.id === 'new-folder'); if (c) c.action = () => rvNewFolder(''); }
  function rvRevealFolder(path) {
    const el = document.querySelector('#sidebar [data-folder="' + CSS.escape(path) + '"]');
    if (el) { el.scrollIntoView({ block: 'center' }); el.classList.add('rv-flash'); setTimeout(() => el.classList.remove('rv-flash'), 1200); }
  }
  // Rename / move a folder: every open tab inside it follows.
  async function rvMoveFolder(from, to) {
    if (!to || to === from) return null;
    if (to === from || to.startsWith(from + '/')) { rvToast('A folder cannot be moved into itself', true); return null; }
    if (currentFile && currentFile.startsWith(from + '/') && dirty) await saveFile();
    if (rvc.path && rvc.path.startsWith(from + '/') && typeof rvcFlush === 'function') rvcFlush();
    let r;
    try { r = await rvJson('/api/rename-folder?from=' + encodeURIComponent(from) + '&to=' + encodeURIComponent(to), { method: 'POST' }); }
    catch (e) { rvToast(e.message, true); return null; }
    const np = r.path, re = p => p && (p === from || p.startsWith(from + '/')) ? np + p.slice(from.length) : p;
    tabs.forEach(t => { if (t.file) t.file = re(t.file); });
    (rvB.tabs || []).forEach(t => { if (t.path) t.path = re(t.path); });
    rvc.path = re(rvc.path); navBack.forEach((p, i) => { navBack[i] = re(p); });
    if (rvBaseOpenPath) rvBaseOpenPath = null;
    Object.keys(folderState).forEach(k => { const nk = re(k); if (nk !== k) { folderState[nk] = folderState[k]; delete folderState[k]; } });
    rvEmbedCache.clear(); rvNotesMeta = null;
    const cur = currentFile, moved = re(cur) !== cur;
    if (moved) currentFile = null;
    await rvLoadCanvases(); await rvLoadBases(); await loadFiles();
    if (moved) await openFile(re(cur));
    renderTabs(); rvBSave(); rvBRender();
    rvRevealFolder(np);
    rvToast((dirName(from) === dirName(np) ? 'Renamed to ' : 'Moved to ') + np + ' · ' + r.moved + ' file' + (r.moved === 1 ? '' : 's'));
    return np;
  }
  async function rvRenameFolderAsk(path) {
    const input = await rvPrompt('Rename folder', path, 'folder/new name'); if (!input) return;
    rvMoveFolder(path, input.replace(/^\/+|\/+$/g, ''));
  }
  async function rvMoveFolderAsk(path) {
    const choices = rvFolders.filter(f => f !== path && !f.startsWith(path + '/') && f !== dirName(path));
    const pick = await rvPick('Move folder to...', (dirName(path) ? [{ label: '/ (vault root)', value: '\u0000root' }] : []).concat(choices.map(f => ({ label: f, value: f }))), 'Folder');
    if (pick == null) return;
    const dest = pick === '\u0000root' ? '' : pick;
    rvMoveFolder(path, (dest ? dest + '/' : '') + path.split('/').pop());
  }
  async function rvDeleteFolder(path) {
    const inside = allFiles.concat(rvBases, rvCanvases).filter(f => f.startsWith(path + '/')).length;
    if (!await rvConfirm('Delete folder', 'Move "' + path + '"' + (inside ? ' and the ' + inside + ' file' + (inside === 1 ? '' : 's') + ' in it' : '') + ' to the vault .trash folder?', 'Delete')) return;
    try { await rvJson('/api/folder?path=' + encodeURIComponent(path), { method: 'DELETE' }); } catch (e) { rvToast(e.message, true); return; }
    const gone = p => p && (p === path || p.startsWith(path + '/'));
    tabs.forEach(t => { if (gone(t.file)) Object.assign(t, { type: 'new', file: null, title: 'New tab', icon: 'tab' }); });
    rvB.tabs = (rvB.tabs || []).map(t => gone(t.path) ? Object.assign(t, { type: 'new', path: null }) : t);
    if (gone(rvc.path)) rvc.path = null;
    if (gone(currentFile)) { currentFile = null; dirty = false; $('editor-textarea').value = ''; }
    rvNotesMeta = null; rvEmbedCache.clear();
    await rvLoadCanvases(); await rvLoadBases(); await loadFiles();
    renderTabs(); rvBSave(); rvBRender();
    const at = rvActiveTab(); if (at) activateTab(at.id);
    rvToast('Moved folder to .trash');
  }
  // Fuller folder menu (replaces the one from the explorer menu module).
  rvFolderMenu = function (folder, x, y) {
    const make = async kind => {
      const name = await rvPrompt('New ' + kind + ' in ' + folder, 'Untitled', 'Name'); if (!name) return;
      const ext = kind === 'note' ? '.md' : '.' + kind, p = folder + '/' + (name.endsWith(ext) ? name : name + ext);
      try {
        if (kind === 'note') { const r = await rvJson('/api/file?path=' + encodeURIComponent(p), { method: 'POST', body: '', headers: { 'Content-Type': 'text/plain' } }); await loadFiles(); openFile(r.path); }
        else if (kind === 'base') { const r = await rvJson('/api/base?path=' + encodeURIComponent(p), { method: 'POST', body: JSON.stringify({ filters: { and: ['file.inFolder(' + JSON.stringify(folder) + ')'] }, views: [{ type: 'table', name: 'Table', order: ['file.name', 'file.mtime'] }] }), headers: { 'Content-Type': 'application/json' } }); await rvLoadBases(); await loadFiles(); rvOpenBaseFile(r.path); }
        else { const r = await rvJson('/api/canvas?path=' + encodeURIComponent(p), { method: 'POST', body: JSON.stringify({ nodes: [], edges: [] }), headers: { 'Content-Type': 'application/json' } }); await rvLoadCanvases(); await loadFiles(); rvOpenCanvasFile(r.path); }
        folderState[folder] = true;
      } catch (e) { rvToast(e.message, true); }
    };
    rvCtxMenu(x, y, [
      { icon: 'edit_note', label: 'New note', run: () => make('note') },
      { icon: 'create_new_folder', label: 'New folder', run: () => rvNewFolder(folder) },
      { icon: 'dashboard', label: 'New canvas', run: () => make('canvas') },
      { icon: 'table_view', label: 'New base', run: () => make('base') },
      '-',
      { icon: 'drive_file_move', label: 'Move folder to...', run: () => rvMoveFolderAsk(folder) },
      { icon: 'folder_open', label: 'Copy path', run: () => copyText(folder, 'Path') },
      { icon: 'folder_open', label: RV_IS_MAC ? 'Reveal in Finder' : 'Show in system explorer', run: () => rvSystemOpen(folder, true) },
      '-',
      { icon: 'edit', label: 'Rename...', run: () => rvRenameFolderAsk(folder) },
      { icon: 'delete', label: 'Delete', danger: true, run: () => rvDeleteFolder(folder) },
    ]);
  };
  // Explorer blank space: right-click for New note / New folder.
  if ($('sidebar')) $('sidebar').addEventListener('contextmenu', e => {
    if (e.target.closest('.sidebar-file,[data-folder]')) return;
    e.preventDefault();
    rvCtxMenu(e.clientX, e.clientY, [
      { icon: 'edit_note', label: 'New note', run: () => newNote() },
      { icon: 'create_new_folder', label: 'New folder', run: () => rvNewFolder('') },
    ]);
  });

  // ---- Drag and drop: files and folders onto folders (or the explorer's blank space = vault root);
  // a file dropped into the editor inserts a link to it. ----
  var rvDrag = null;
  function rvExplorerDnD() {
    document.querySelectorAll('#sidebar .sidebar-file[data-file],#sidebar [data-folder]').forEach(el => { el.draggable = true; });
  }
  function rvDropTarget(e) {
    const sb = $('sidebar'); if (!sb || !sb.contains(e.target)) return null;
    const f = e.target.closest('[data-folder]'); if (f) return { el: f, folder: f.dataset.folder };
    const file = e.target.closest('.sidebar-file[data-file]'); if (file) { const d = dirName(file.dataset.file); const fe = d && document.querySelector('#sidebar [data-folder="' + CSS.escape(d) + '"]'); return { el: fe || sb, folder: d }; }
    return { el: sb, folder: '' };
  }
  const rvDropOk = (drag, folder) => drag && (drag.kind === 'file' ? dirName(drag.path) !== folder : (folder !== drag.path && !folder.startsWith(drag.path + '/') && dirName(drag.path) !== folder));
  const rvClearDrop = () => document.querySelectorAll('.rv-drop-target').forEach(x => x.classList.remove('rv-drop-target'));
  document.addEventListener('dragstart', e => {
    const el = e.target.closest && e.target.closest('#sidebar .sidebar-file[data-file],#sidebar [data-folder]'); if (!el) return;
    rvDrag = el.dataset.file ? { kind: 'file', path: el.dataset.file } : { kind: 'folder', path: el.dataset.folder };
    e.dataTransfer.effectAllowed = 'copyMove';
    if (rvDrag.kind === 'file') {
      const p = rvDrag.path, k = rvKind(p), name = p.split('/').pop();
      e.dataTransfer.setData('text/plain', k === 'note' ? '[[' + name.replace(/\.md$/, '') + ']]' : (k === 'base' || k === 'canvas' ? '![[' + name + ']]' : '[[' + name + ']]'));
    } else e.dataTransfer.setData('text/plain', rvDrag.path);
    e.dataTransfer.setData('application/x-rv-path', rvDrag.path);
    el.classList.add('rv-dragging');
  });
  document.addEventListener('dragend', () => { document.querySelectorAll('.rv-dragging').forEach(x => x.classList.remove('rv-dragging')); rvClearDrop(); rvDrag = null; });
  document.addEventListener('dragover', e => {
    if (!rvDrag) return;
    const t = rvDropTarget(e); rvClearDrop();
    if (!t || !rvDropOk(rvDrag, t.folder)) return;
    e.preventDefault(); e.dataTransfer.dropEffect = 'move'; t.el.classList.add('rv-drop-target');
  });
  document.addEventListener('drop', e => {
    if (!rvDrag) return;
    const t = rvDropTarget(e); rvClearDrop();
    if (!t) return; // outside the explorer: let the editor insert the link
    e.preventDefault();
    const drag = rvDrag; rvDrag = null;
    if (!rvDropOk(drag, t.folder)) return;
    const dest = (t.folder ? t.folder + '/' : '') + drag.path.split('/').pop();
    if (t.folder) folderState[t.folder] = true;
    if (drag.kind === 'file') rvRenamePath(drag.path, dest); else rvMoveFolder(drag.path, dest);
  });

  // ---- "..." on a New tab: Split right / Split down ----
  var _rvFoVh = rvVhMenu;
  rvVhMenu = function (anchor) {
    const t = rvActiveTab();
    if (t && t.type === 'new') {
      if ($('rv-vh-menu')) { document.querySelectorAll('#rv-vh-menu,.rv-submenu').forEach(x => x.remove()); return; }
      rvMenuAt(anchor, () => [
        { icon: 'vertical_split', label: 'Split right', run: () => { rvSplitDir('right'); rvSplitOpen({ type: 'new' }); } },
        { icon: 'horizontal_split', label: 'Split down', run: () => { rvSplitDir('down'); rvSplitOpen({ type: 'new' }); } },
      ]);
      return;
    }
    return _rvFoVh(anchor);
  };
  var _rvFoB = rvBMenu;
  rvBMenu = function (anchor) {
    const t = rvBTab();
    if (t && t.type === 'new') {
      if ($('rv-vh-menu')) { document.querySelectorAll('#rv-vh-menu,.rv-submenu').forEach(x => x.remove()); return; }
      rvMenuAt(anchor, () => [
        { icon: 'vertical_split', label: 'Split right', run: () => rvSplitDir('right') },
        { icon: 'horizontal_split', label: 'Split down', run: () => rvSplitDir('down') },
      ]);
      return;
    }
    return _rvFoB(anchor);
  };

  // ================= TAB DRAG AND DROP + SLASH COMMANDS =================
  // Drag tabs to reorder them, or onto the other pane's tab bar to move them there.
  // Files dragged from the explorer onto a tab bar open in that pane.
  var rvTabDrag = null;
  function rvTabOrder() { return [...tabs].sort((a, b) => (b.pinned ? 1 : 0) - (a.pinned ? 1 : 0)); }
  var _rvTdRender = renderTabs;
  renderTabs = function () {
    const r = _rvTdRender.apply(this, arguments);
    const list = $('tab-list'); if (!list) return r;
    const order = rvTabOrder();
    [...list.children].forEach((el, i) => { const t = order[i]; if (!t) return; el.dataset.tabId = t.id; el.draggable = true; el.classList.add('rv-tab-draggable'); });
    return r;
  };
  var _rvTdBRender = rvBRender;
  rvBRender = function () {
    const r = _rvTdBRender.apply(this, arguments);
    const list = $('rv-b-tabs'); if (!list) return r;
    [...list.children].forEach((el, i) => { const t = rvB.tabs[i]; if (!t) return; el.dataset.tabId = t.id; el.draggable = true; });
    return r;
  };
  // Where a drop lands: which pane, and before which tab (null = at the end).
  function rvTabDropAt(e) {
    const a = $('tab-list'), bBar = $('rv-b-tabbar');
    const inA = a && (a.contains(e.target) || (a.parentElement && a.parentElement.contains(e.target) && !e.target.closest('#rv-view-header')));
    const inB = bBar && bBar.contains(e.target);
    if (!inA && !inB) return null;
    const list = inA ? a : $('rv-b-tabs');
    const tabEls = [...list.children].filter(el => el.dataset.tabId);
    let before = null;
    for (const el of tabEls) { const r = el.getBoundingClientRect(); if (e.clientX < r.left + r.width / 2) { before = el; break; } }
    return { pane: inA ? 'a' : 'b', list, before, beforeId: before ? before.dataset.tabId : null };
  }
  function rvTabMarker(at) {
    document.querySelectorAll('.rv-tab-drop-before,.rv-tab-drop-end').forEach(x => x.classList.remove('rv-tab-drop-before', 'rv-tab-drop-end'));
    if (!at) return;
    if (at.before) at.before.classList.add('rv-tab-drop-before'); else at.list.classList.add('rv-tab-drop-end');
  }
  document.addEventListener('dragstart', e => {
    const el = e.target.closest && e.target.closest('#tab-list > [data-tab-id], #rv-b-tabs > [data-tab-id]'); if (!el) return;
    rvTabDrag = { pane: el.closest('#rv-b-tabs') ? 'b' : 'a', id: el.dataset.tabId };
    e.dataTransfer.effectAllowed = 'move';
    e.dataTransfer.setData('application/x-rv-tab', rvTabDrag.id);
    // Dropping a note tab into a note inserts a link, as with explorer files.
    const t = rvTabDrag.pane === 'a' ? tabs.find(x => x.id === rvTabDrag.id) : rvB.tabs.find(x => x.id === rvTabDrag.id);
    const p = t && (t.file || t.path);
    if (p) e.dataTransfer.setData('text/plain', /\.md$/.test(p) ? '[[' + p.split('/').pop().replace(/\.md$/, '') + ']]' : '![[' + p.split('/').pop() + ']]');
    el.classList.add('rv-tab-dragging');
  });
  document.addEventListener('dragend', () => { document.querySelectorAll('.rv-tab-dragging').forEach(x => x.classList.remove('rv-tab-dragging')); rvTabMarker(null); rvTabDrag = null; });
  document.addEventListener('dragover', e => {
    if (!rvTabDrag && !rvDrag) return;
    const at = rvTabDropAt(e);
    if (!at || (rvDrag && rvDrag.kind !== 'file')) { if (!rvDrag) rvTabMarker(null); return; }
    e.preventDefault(); e.dataTransfer.dropEffect = 'move'; rvTabMarker(at);
  });
  document.addEventListener('drop', e => {
    if (!rvTabDrag && !rvDrag) return;
    const at = rvTabDropAt(e); rvTabMarker(null);
    if (!at) return;
    e.preventDefault(); e.stopPropagation();
    if (rvDrag) { // explorer file onto a tab bar
      const p = rvDrag.path, k = rvKind(p); rvDrag = null;
      if (at.pane === 'a') rvOpenInNewTab(p); else rvOpenRight(p);
      return;
    }
    const drag = rvTabDrag; rvTabDrag = null;
    rvMoveTab(drag.pane, drag.id, at.pane, at.beforeId);
  }, true);
  function rvMoveTab(fromPane, id, toPane, beforeId) {
    if (id === beforeId) return;
    if (fromPane === toPane) {
      const arr = fromPane === 'a' ? tabs : rvB.tabs;
      const i = arr.findIndex(t => t.id === id); if (i < 0) return;
      const [t] = arr.splice(i, 1);
      const j = beforeId ? arr.findIndex(x => x.id === beforeId) : -1;
      arr.splice(j < 0 ? arr.length : j, 0, t);
      if (fromPane === 'a') renderTabs(); else { rvBSave(); rvBRender(); }
      return;
    }
    if (fromPane === 'a') {
      const t = tabs.find(x => x.id === id); if (!t) return;
      if (t.type === 'canvas') { rvToast('Canvases can only be open in the left pane'); return; }
      const spec = t.type === 'base' ? { type: 'base', path: t.file } : t.type === 'new' || !t.file ? { type: 'new' } : { type: 'note', path: t.file };
      if (t.file === currentFile && dirty) saveFile();
      // A fresh tab in the right pane, placed where it was dropped.
      const nt = Object.assign({ id: 'b' + (rvBSeq++), mode: 'read', back: [], fwd: [] }, spec);
      const j = beforeId ? rvB.tabs.findIndex(x => x.id === beforeId) : -1;
      rvB.tabs.splice(j < 0 ? rvB.tabs.length : j, 0, nt);
      rvB.active = nt.id; rvB.open = true; rvBSave(); rvBRender();
      if (tabs.length > 1) closeTab(id); else { Object.assign(t, { type: 'new', file: null, title: 'New tab', icon: 'tab' }); currentFile = null; activateTab(t.id); }
    } else {
      const t = rvB.tabs.find(x => x.id === id); if (!t) return;
      if (t.type === 'graph') { rvToast('The graph stays in the right pane'); return; }
      tabCounter++;
      const nt = { id: 'tab-' + tabCounter, type: 'new', title: 'New tab', icon: 'tab' };
      const j = beforeId ? tabs.findIndex(x => x.id === beforeId) : -1;
      tabs.splice(j < 0 ? tabs.length : j, 0, nt);
      activateTab(nt.id);
      if (t.path) openFile(t.path);
      rvBCloseTab(id);
    }
  }

  // Slash commands: the command palette's commands, in the main editor, when the plugin is on.
  function rvSlashCommands() {
    if (!rvPluginOn('slash-commands')) return null;
    const ae = document.activeElement; if (ae && ae.closest && ae.closest('#rv-pane-b')) return null;
    const seen = new Set();
    return cmdCommands.filter(c => c && c.label && typeof c.action === 'function' && !seen.has(c.label) && seen.add(c.label))
      .map(c => ({ label: c.label, hotkey: c.hotkey || '', run: () => c.action() }));
  }

  // ================= STITCH STYLE, FONTS, SANDBOX VAULT, SYNC STATUS, STACKED TABS =================
  // The "Crimson (Stitch)" interface style restyles the classic three-column layout with the
  // Stitch design tokens and adds its top bar, labelled sidebar tabs and full status bar.
  var RV_FONT_FACES = [['Space Grotesk', 'normal', '400 700', 'space-grotesk'], ['Newsreader', 'normal', '400 600', 'newsreader'],
    ['Newsreader', 'italic', '400', 'newsreader-italic'], ['Space Mono', 'normal', '400', 'space-mono'],
    ['Space Mono', 'italic', '400', 'space-mono-italic'], ['Space Mono', 'normal', '700', 'space-mono-bold']]
    .map(([f, s, w, file]) => '@font-face{font-family:"' + f + '";font-style:' + s + ';font-weight:' + w + ';font-display:swap;src:url(/assets/fonts/' + file + '.woff2) format("woff2")}').join('\n');
  var RV_GOOGLE_FONTS = 'https://fonts.googleapis.com/css2?family=Newsreader:ital,opsz,wght@0,6..72,400..600;1,6..72,400&family=Space+Grotesk:wght@400..700&family=Space+Mono:ital,wght@0,400;0,700;1,400&display=swap';
  var RV_LOGO_SVG = '<svg class="rv-logo" viewBox="0 0 100 100" xmlns="http://www.w3.org/2000/svg" aria-hidden="true"><path d="M50.00,50.00 L50.00,4.00 L69.92,15.50 Z" fill="#8E1C22"/><path d="M50.00,50.00 L69.92,15.50 L89.84,27.00 Z" fill="#C4665C"/><path d="M50.00,50.00 L89.84,27.00 L89.84,50.00 Z" fill="#7A161C"/><path d="M50.00,50.00 L89.84,50.00 L89.84,73.00 Z" fill="#5C0F14"/><path d="M50.00,50.00 L89.84,73.00 L69.92,84.50 Z" fill="#6A1218"/><path d="M50.00,50.00 L69.92,84.50 L50.00,96.00 Z" fill="#4A0A0F"/><path d="M50.00,50.00 L50.00,96.00 L30.08,84.50 Z" fill="#5E1015"/><path d="M50.00,50.00 L30.08,84.50 L10.16,73.00 Z" fill="#8A2A2C"/><path d="M50.00,50.00 L10.16,73.00 L10.16,50.00 Z" fill="#A8443F"/><path d="M50.00,50.00 L10.16,50.00 L10.16,27.00 Z" fill="#C25F57"/><path d="M50.00,50.00 L10.16,27.00 L30.08,15.50 Z" fill="#E2A094"/><path d="M50.00,50.00 L30.08,15.50 L50.00,4.00 Z" fill="#EDB3A8"/><path d="M50.00,31.50 L66.02,40.75 L50.00,50.00 L33.98,40.75 Z" fill="#DE9488"/><path d="M33.98,40.75 L50.00,50.00 L50.00,68.50 L33.98,59.25 Z" fill="#B4504A"/><path d="M66.02,40.75 L66.02,59.25 L50.00,68.50 L50.00,50.00 Z" fill="#6E1218"/><mask id="rvlm"><rect width="100" height="100" fill="#fff"/><g fill="#000"><circle cx="50.52" cy="20.00" r="4.8"/><circle cx="49.25" cy="28.51" r="4.8"/><circle cx="49.48" cy="80.00" r="4.8"/><circle cx="50.75" cy="71.49" r="4.8"/></g></mask><g mask="url(#rvlm)" fill="none" stroke="#19191B" stroke-width="3.8" stroke-linejoin="miter"><path d="M50.00,20.00 L75.98,35.00 L75.98,65.00 L50.00,80.00 L24.02,65.00 L24.02,35.00 Z"/><path d="M50.00,28.50 L68.62,39.25 L68.62,60.75 L50.00,71.50 L31.38,60.75 L31.38,39.25 Z"/></g><path d="M42.36,19.34 L54.81,30.69" stroke="#19191B" stroke-width="3.8"/><path d="M57.64,80.66 L45.19,69.31" stroke="#19191B" stroke-width="3.8"/></svg>';
  var RV_HEX_ICON = RV_LOGO_SVG.replace('class="rv-logo"', 'class="rv-hex rv-logo"');
  var rvStInfo = null;
  function rvIsStitch() { return (rvSettings.uiStyle || 'stitch') === 'stitch'; }
  function rvApplyStyle() {
    const root = document.documentElement;
    root.classList.toggle('rv-st', rvIsStitch());
    const src = rvSettings.fontSource || 'bundled';
    root.dataset.rvFonts = src;
    let st = $('rv-font-faces');
    if (!st) { st = document.createElement('style'); st.id = 'rv-font-faces'; document.head.appendChild(st); }
    const css = src === 'bundled' ? RV_FONT_FACES : '';
    if (st.textContent !== css) st.textContent = css;
    let gl = $('rv-font-google');
    if (src === 'google' && !gl) { gl = document.createElement('link'); gl.id = 'rv-font-google'; gl.rel = 'stylesheet'; gl.href = RV_GOOGLE_FONTS; document.head.appendChild(gl); }
    if (src !== 'google' && gl) gl.remove();
    const sb = $('rv-sync-btn'); if (sb) sb.hidden = !rvPluginOn('sync');
    rvStTheme();
  }
  var _rvStApply = rvApplySettings;
  rvApplySettings = function () { const r = _rvStApply.apply(this, arguments); rvApplyStyle(); return r; };

  // Places a menu made by rvMenuAt next to an anchor near the bottom or left edge.
  function rvMenuPlace(anchor, above, alignLeft) {
    const m = $('rv-vh-menu'); if (!m) return;
    const r = anchor.getBoundingClientRect(), mh = m.getBoundingClientRect().height;
    if (above) m.style.top = Math.max(4, r.top - mh - 6) + 'px';
    if (alignLeft) { m.style.right = ''; m.style.left = Math.max(4, r.left) + 'px'; }
  }

  // ---- Top bar ----
  (function rvBuildTopBar() {
    const app = $('rv-app'); if (!app || $('rv-st-top')) return;
    const bar = h('div', 'rv-st-top'); bar.id = 'rv-st-top';
    const left = h('div', 'rv-st-group');
    const go = h('button', 'rv-st-goto', '<span class="material-symbols-outlined">search</span><span>Go to file</span><kbd>' + (RV_IS_MAC ? '⌘O' : 'Ctrl+O') + '</kbd>');
    go.type = 'button'; go.title = 'Quick switcher'; go.onclick = () => { const q = $('open-quick-switcher'); if (q) q.click(); };
    left.append(rvIconBtn('left_panel_open', 'Toggle left sidebar', () => rvToggleSide('left')), h('div', 'rv-st-divider'), go);
    const mid = h('div', 'rv-st-group');
    const badge = h('button', 'rv-st-badge', RV_HEX_ICON + '<span id="rv-st-vault">Vault</span>');
    badge.type = 'button'; badge.id = 'rv-st-badge'; badge.title = 'Switch vault';
    badge.onclick = e => { e.stopPropagation(); rvVaultMenu(badge, false); };
    mid.appendChild(badge);
    const right = h('div', 'rv-st-group');
    const th = h('button', 'rv-st-theme', '<span class="material-symbols-outlined"></span><span></span>');
    th.type = 'button'; th.id = 'rv-st-theme'; th.title = 'Toggle light / dark theme';
    th.onclick = () => rvSet('theme', document.documentElement.classList.contains('dark') ? 'light' : 'dark');
    right.append(th, h('div', 'rv-st-divider'), rvIconBtn('right_panel_open', 'Toggle right sidebar', () => rvToggleSide('right')));
    bar.append(left, mid, right);
    app.before(bar);
  })();
  function rvStTheme() {
    const th = $('rv-st-theme'); if (!th) return;
    const dark = document.documentElement.classList.contains('dark');
    th.children[0].textContent = dark ? 'light_mode' : 'dark_mode';
    th.children[1].textContent = dark ? 'Light' : 'Dark';
  }

  // ---- Sidebar tab labels and inspector title ----
  document.querySelectorAll('.rv-left [data-left-tab]').forEach(b => {
    if (!b.querySelector('.rv-tab-label')) b.appendChild(h('span', 'rv-tab-label', { files: 'Files', search: 'Search', bookmarks: 'Saved' }[b.dataset.leftTab] || ''));
  });
  (function () { const t = $('rv-right-tabs'); if (!t || $('rv-right-title')) return; const s = h('span', 'rv-right-title'); s.id = 'rv-right-title'; t.after(s); })();
  var RV_RIGHT_TITLES = { backlinks: 'Backlinks', outgoing: 'Outgoing links', tags: 'Tags', properties: 'Properties', outline: 'Outline' };
  var _rvStMark = rvRightMark;
  rvRightMark = function () {
    const r = _rvStMark.apply(this, arguments);
    const t = $('rv-right-title'), p = activeRightPanel || '';
    if (t) t.textContent = RV_RIGHT_TITLES[p] || p.replace(/^./, c => c.toUpperCase());
    return r;
  };

  // ---- Status bar: vault state, split indicator, sync status ----
  (function () {
    const ft = document.querySelector('#desktop-shell > footer'); if (!ft || $('rv-st-foot-left')) return;
    const l = h('div', 'rv-st-foot-left'); l.id = 'rv-st-foot-left';
    l.innerHTML = '<span class="rv-st-ready" id="rv-st-ready"><span class="rv-st-dot"></span><span id="rv-st-ready-text">Local vault ready</span></span><span class="rv-st-chip" id="rv-st-split" hidden>Split view</span>';
    const right = ft.lastElementChild;
    ft.prepend(l);
    const sb = h('button', 'rv-sync-btn', '<span class="material-symbols-outlined">sync</span>');
    sb.type = 'button'; sb.id = 'rv-sync-btn'; sb.title = 'Sync status';
    sb.onclick = e => { e.stopPropagation(); rvSyncPopover(sb); };
    if (right) right.appendChild(sb);
    const bl = $('status-backlinks');
    if (bl) { bl.classList.add('rv-st-link'); bl.title = 'Show backlinks'; bl.onclick = () => { if ($('rv-right') && $('rv-right').hidden) rvToggleSide('right'); rvRightActivate('backlinks'); }; }
  })();
  var _rvStBRender = rvBRender;
  rvBRender = function () { const r = _rvStBRender.apply(this, arguments); const s = $('rv-st-split'); if (s) s.hidden = !(rvB && rvB.open); return r; };

  var rvSyncInfo = null;
  function rvSyncLabel() {
    const s = rvSyncInfo;
    if (!s) return 'Sync: status unavailable';
    if (!s.git) return 'Sync: not set up';
    if (s.changes) return 'Sync: ' + s.changes + ' change' + (s.changes === 1 ? '' : 's') + ' not snapshotted';
    return 'Sync: up to date';
  }
  async function rvSyncRefresh() {
    try { rvSyncInfo = await rvJson('/api/sync-status'); } catch (_) { rvSyncInfo = null; }
    const b = $('rv-sync-btn');
    if (b) { const ok = !!(rvSyncInfo && rvSyncInfo.git && !rvSyncInfo.changes); b.classList.toggle('ok', ok); b.classList.toggle('warn', !ok); b.title = rvSyncLabel(); }
    return rvSyncInfo;
  }
  async function rvSyncPopover(anchor) {
    await rvSyncRefresh();
    const s = rvSyncInfo || {}, noop = () => {};
    rvMenuAt(anchor, () => [
      { icon: s.git && !s.changes ? 'cloud_done' : 'cloud_off', label: rvSyncLabel(), run: noop },
      ...(s.git ? [{ icon: 'account_tree', label: (s.branch || 'no branch') + (s.remote ? ' · has a remote' : ' · no remote'), run: noop }] : []),
      '-',
      ...(s.git && s.remote ? [{ icon: 'cloud_sync', label: 'Sync with GitHub now', run: () => rvGitSyncNow(false) }] : []),
      { icon: 'sync', label: 'Open GitHub sync', run: () => switchDesktopView('sync') },
      { icon: 'settings', label: 'Settings', run: () => rvsOpen('sync') },
    ], 'rv-sync-menu');
    rvMenuPlace(anchor, true, false);
  }

  // ---- Vaults: the vault the server started with, and a throwaway sandbox ----
  var RV_VAULT_STATE_KEYS = ['rv-last-file', RVB_KEY, 'rv-canvas-view'];
  // Vaults this browser has opened, besides the one the server started with.
  function rvVaultListRaw() { try { return JSON.parse(localStorage.getItem('rv-vaults') || '[]') || []; } catch (_) { return []; } }
  function rvKnownVaults() {
    const info = rvStInfo || {}, all = [];
    const add = (path, name) => { if (path && !all.some(v => v.path === path)) all.push({ path, name: name || path.split('/').filter(Boolean).pop() || path }); };
    add(info.mainPath, info.mainName);
    rvVaultListRaw().forEach(v => add(v.path, v.name));
    if (!info.sandbox) add(info.path, info.name);
    return all;
  }
  function rvRememberVault(path, name) { const l = rvVaultListRaw(); if (!l.some(v => v.path === path)) { l.push({ path, name }); localStorage.setItem('rv-vaults', JSON.stringify(l)); } }
  // Renames how this vault is shown; its folder on disk is not renamed.
  async function rvRenameVault() {
    const info = rvStInfo || {};
    const name = await rvPrompt('Vault name (the folder on disk keeps its name; leave empty to use it)', info.name || '', 'Rust Vault');
    if (name == null) return;
    let res = null, ok = false;
    try { const r = await fetch('/api/vault-name?name=' + encodeURIComponent(name.trim()), { method: 'POST' }); ok = r.ok; res = await r.json().catch(() => null); } catch (_) {}
    if (!ok || !res) { rvToast((res && res.error) || 'Could not rename the vault', true); return; }
    rvStInfo = Object.assign({}, info, { name: res.name }, info.path === info.mainPath ? { mainName: res.name } : {});
    const l = rvVaultListRaw(); l.forEach(v => { if (v.path === info.path) v.name = res.name; }); localStorage.setItem('rv-vaults', JSON.stringify(l));
    ['vault-name-label', 'vault-popup-name', 'vault-list-name', 'rv-st-vault'].forEach(id => { if ($(id)) $(id).textContent = res.name; });
    document.title = document.title.replace(info.name, res.name);
    rvToast('Vault renamed to ' + res.name);
  }
  function rvForgetVault(path) { localStorage.setItem('rv-vaults', JSON.stringify(rvVaultListRaw().filter(v => v.path !== path))); }
  function rvVaultMenu(anchor, fromBottom) {
    const info = rvStInfo || {};
    rvMenuAt(anchor, () => [
      ...rvKnownVaults().map(v => ({ icon: !info.sandbox && v.path === info.path ? 'check' : '', label: v.name, run: () => rvSwitchVault({ path: v.path }) })),
      { icon: info.sandbox ? 'check' : '', label: 'Rust Vault Sandbox', run: () => rvSwitchVault('sandbox') },
      '-',
      ...(info.sandbox ? [] : [{ icon: 'edit', label: 'Rename vault…', run: () => rvRenameVault() }]),
      { icon: 'folder_managed', label: 'Manage vaults…', run: () => rvManageVaults() },
    ], 'rv-vault-menu');
    rvMenuPlace(anchor, fromBottom, fromBottom);
    if (!fromBottom) { const m = $('rv-vh-menu'), r = anchor.getBoundingClientRect(); if (m) { m.style.right = ''; m.style.left = Math.max(4, r.left + r.width / 2 - m.offsetWidth / 2) + 'px'; } }
  }
  // Each vault keeps its own open-file state in this browser, under 'rv-state:<path>'.
  function rvCurrentOwner() { const i = rvStInfo || {}; return i.sandbox ? 'sandbox' : i.path; }
  function rvStateSave(owner) {
    if (!owner || owner === 'sandbox') return;
    const st = {}; RV_VAULT_STATE_KEYS.forEach(k => { st[k] = localStorage.getItem(k); });
    localStorage.setItem('rv-state:' + owner, JSON.stringify(st));
  }
  function rvStateLoad(owner) {
    let st = null;
    if (owner !== 'sandbox') { try { st = JSON.parse(localStorage.getItem('rv-state:' + owner) || 'null'); } catch (_) {} }
    RV_VAULT_STATE_KEYS.forEach(k => (st && st[k] != null) ? localStorage.setItem(k, st[k]) : localStorage.removeItem(k));
    localStorage.setItem('rv-state-owner', owner);
  }
  // to: 'main' | 'sandbox' | { path } | { create: name, parent }. Resolves false when the server refused.
  async function rvSwitchVault(to) {
    const info = rvStInfo || {};
    let qs;
    if (to === 'sandbox') { if (info.sandbox) return; qs = 'to=sandbox'; }
    else if (to === 'main') { if (!info.sandbox && info.path === info.mainPath) return; qs = 'to=main'; }
    else if (to.create) qs = 'to=new&dir=' + encodeURIComponent(to.parent) + '&name=' + encodeURIComponent(to.create);
    else { if (!info.sandbox && to.path === info.path) return; qs = to.path === info.mainPath ? 'to=main' : 'to=folder&dir=' + encodeURIComponent(to.path); }
    try { if (dirty && currentFile) await saveFile(); } catch (_) {}
    let res = null, ok = false;
    try { const r = await fetch('/api/switch-vault?' + qs, { method: 'POST' }); ok = r.ok; res = await r.json().catch(() => null); } catch (_) {}
    if (!ok || !res) { rvToast((res && res.error) || 'Could not open that vault', true); return false; }
    rvStateSave(rvCurrentOwner());
    if (res.sandbox) { if (!info.sandbox) localStorage.setItem('rv-sandbox-from', info.path || ''); rvStateLoad('sandbox'); }
    else { rvStateLoad(res.path); if (res.path !== info.mainPath) rvRememberVault(res.path, res.name); }
    location.reload();
    return true;
  }
  function rvExitSandbox() {
    const from = localStorage.getItem('rv-sandbox-from'), info = rvStInfo || {};
    localStorage.removeItem('rv-sandbox-from');
    return rvSwitchVault(from ? { path: from } : 'main');
  }
  // Older builds kept the main vault's state under 'rv-main-stash' while in the sandbox.
  function rvRestoreStash() {
    let stash = null;
    try { stash = JSON.parse(localStorage.getItem('rv-main-stash') || 'null'); } catch (_) {}
    localStorage.removeItem('rv-main-stash');
    if (!stash) return;
    RV_VAULT_STATE_KEYS.forEach(k => stash[k] == null ? localStorage.removeItem(k) : localStorage.setItem(k, stash[k]));
  }
  function rvManageVaults() {
    const info = rvStInfo || {}, list = $('vault-list');
    if (list) {
      list.innerHTML = '';
      rvKnownVaults().map(v => ['path', v]).concat([['sandbox', { name: 'Rust Vault Sandbox', path: 'Temporary: deleted when you leave it' }]]).forEach(([kind, v]) => {
        const cur = kind === 'sandbox' ? !!info.sandbox : (!info.sandbox && v.path === info.path);
        const row = h('div', 'rv-vault-entry' + (cur ? ' current' : ''), '<div class="rv-ve-text"><div class="rv-ve-name">' + esc(v.name) + '</div><div class="rv-ve-path">' + esc(v.path) + '</div></div>');
        row.tabIndex = 0; row.setAttribute('role', 'button');
        row.onclick = () => { $('vault-manager-modal').hidden = true; rvSwitchVault(kind === 'sandbox' ? 'sandbox' : { path: v.path }); };
        row.onkeydown = e => { if (e.key === 'Enter') row.click(); };
        if (kind === 'path' && !cur && v.path !== info.mainPath) {
          const x = h('button', 'rv-ve-x', '<span class="material-symbols-outlined">close</span>');
          x.type = 'button'; x.title = 'Remove from this list (the folder is not deleted)';
          x.onclick = e => { e.stopPropagation(); rvForgetVault(v.path); rvManageVaults(); };
          row.appendChild(x);
        }
        list.appendChild(row);
      });
    }
    const m = $('vault-manager-modal'); if (m) m.hidden = false;
  }
  function rvSandboxBanner(show) {
    let b = $('rv-sandbox-banner');
    if (!show) { if (b) b.remove(); return; }
    if (b) return;
    b = h('div', 'rv-sandbox-banner'); b.id = 'rv-sandbox-banner'; b.setAttribute('role', 'status');
    b.innerHTML = '<span class="rv-st-dot warn"></span><span>This is a sandbox vault. Changes you make in this vault will be lost.</span>';
    const ex = h('button', 'rv-sb-exit', 'Exit sandbox'); ex.type = 'button'; ex.onclick = () => rvExitSandbox();
    const x = h('button', 'rv-sb-close', '<span class="material-symbols-outlined">close</span>'); x.type = 'button'; x.title = 'Dismiss'; x.onclick = () => b.remove();
    b.append(ex, x); document.body.appendChild(b);
  }
  // The vault button in the sidebar opens the new menu (its old popup listener goes with the clone).
  (function () {
    const vsb = $('vault-switcher-btn'); if (!vsb) return;
    const nb = vsb.cloneNode(true); vsb.replaceWith(nb);
    const ic = nb.querySelector('.material-symbols-outlined');
    if (ic) { ic.insertAdjacentHTML('beforebegin', RV_HEX_ICON); }
    nb.addEventListener('click', e => { e.stopPropagation(); rvVaultMenu(nb, true); });
    // Help dialog: the Sandbox card's button, and the vault icon in its header and the vault manager.
    const cards = document.querySelectorAll('#about-modal .flex-col.gap-gutter-xs > div');
    const sbCard = [...cards].find(c => /Sandbox vault/.test(c.textContent));
    if (sbCard) { const btn = sbCard.querySelector('button'); if (btn) { btn.id = 'rv-help-sandbox'; btn.onclick = () => { $('about-modal').hidden = true; if (rvStInfo && rvStInfo.sandbox) rvExitSandbox(); else rvSwitchVault('sandbox'); }; } }
    const logo = document.querySelector('#about-modal svg'); if (logo) logo.outerHTML = RV_LOGO_SVG.replace('class="rv-logo"', 'class="rv-logo rv-logo-about"');
    const vmLogo = document.querySelector('#vault-manager-modal .w-20.h-20'); if (vmLogo) { vmLogo.className = 'rv-logo-box'; vmLogo.innerHTML = RV_LOGO_SVG; }
  })();
  rvJson('/api/vault-info').then(info => {
    rvStInfo = info;
    if ($('rv-st-vault')) $('rv-st-vault').textContent = info.name;
    rvSandboxBanner(!!info.sandbox);
    document.documentElement.classList.toggle('rv-in-sandbox', !!info.sandbox);
    if ($('rv-st-ready-text')) $('rv-st-ready-text').textContent = info.sandbox ? 'Sandbox vault' : 'Local vault ready';
    const hb = $('rv-help-sandbox'); if (hb) hb.textContent = info.sandbox ? 'Exit' : 'Open';
    if (!info.sandbox && localStorage.getItem('rv-main-stash')) rvRestoreStash();
    // The server changed vault without this page (for example it restarted on its start-up vault):
    // swap in that vault's own page state and reload once.
    const owner = rvCurrentOwner(), prev = localStorage.getItem('rv-state-owner');
    if (prev && prev !== owner) {
      rvStateSave(prev); rvStateLoad(owner);
      if (!sessionStorage.getItem('rv-state-reloaded')) { sessionStorage.setItem('rv-state-reloaded', '1'); location.reload(); return; }
    } else if (!prev) localStorage.setItem('rv-state-owner', owner);
    sessionStorage.removeItem('rv-state-reloaded');
  }).catch(() => {});
  rvSyncRefresh();

  // ---- Stacked tabs: inactive tabs become spines beside the active one ----
  var rvStacked = localStorage.getItem('rv-stacked') === '1';
  function rvSetStacked(on) { rvStacked = !!on; localStorage.setItem('rv-stacked', rvStacked ? '1' : '0'); rvRenderSpines(); }
  function rvRenderSpines() {
    const pane = $('rv-pane-a'); if (!pane) return;
    let sp = $('rv-spines');
    const others = rvStacked ? rvTabOrder().filter(t => t.id !== activeTabId) : [];
    pane.classList.toggle('rv-stacked', others.length > 0);
    if (!others.length) { if (sp) sp.remove(); pane.style.removeProperty('--rv-spines'); return; }
    if (!sp) { sp = h('div', 'rv-spines'); sp.id = 'rv-spines'; pane.appendChild(sp); }
    sp.innerHTML = '';
    others.forEach(t => {
      const b = h('button', 'rv-spine', '<span class="rv-spine-dot"></span><span class="rv-spine-title">' + esc(t.title || 'New tab') + '</span><span class="rv-spine-x material-symbols-outlined" title="Close">close</span>');
      b.type = 'button'; b.title = t.title || 'New tab'; b.dataset.tabId = t.id;
      b.onclick = e => { if (e.target.closest('.rv-spine-x')) closeTab(t.id); else activateTab(t.id); };
      sp.appendChild(b);
    });
    pane.style.setProperty('--rv-spines', (others.length * 36) + 'px');
  }
  var _rvStRenderTabs = renderTabs;
  renderTabs = function () { const r = _rvStRenderTabs.apply(this, arguments); rvRenderSpines(); return r; };
  var _rvStActivate = activateTab;
  activateTab = function (id) {
    const prev = activeTabId;
    const r = _rvStActivate.apply(this, arguments);
    if (rvStacked && prev !== id) { const p = $('rv-pane-a'); if (p) { p.classList.remove('rv-sliding'); void p.offsetWidth; p.classList.add('rv-sliding'); } }
    rvRenderSpines();
    return r;
  };
  var _rvStTabMenu = rvTabMenu;
  rvTabMenu = function () {
    const r = _rvStTabMenu.apply(this, arguments);
    const m = $('rv-tab-menu');
    if (m) {
      const b = h('button', 'rv-menu-item', '<span class="material-symbols-outlined">' + (rvStacked ? 'check' : '') + '</span><span>Stack tabs</span>');
      b.type = 'button'; b.onclick = () => { m.remove(); rvSetStacked(!rvStacked); };
      m.prepend(b, h('div', 'rv-menu-sep'));
    }
    return r;
  };
  cmdCommands.push({ id: 'toggle-stacked-tabs', label: 'Toggle stacked tabs', action: () => rvSetStacked(!rvStacked) });
  cmdCommands.push({ id: 'open-sandbox-vault', label: 'Open sandbox vault', action: () => rvSwitchVault('sandbox') });
  rvApplyStyle();
  rvRenderSpines();

  // ================= GRAPH LOADING, HELP LINKS, VAULT MANAGER BUTTONS =================
  // The main graph view loads its data on first use, however it was opened; drawing never
  // runs before the data has arrived.
  var rvGraphLoading = null;
  function rvEnsureGraph() {
    if (graphData || rvGraphLoading) return rvGraphLoading;
    rvGraphLoading = api('/api/graph').then(g => {
      graphData = g; rvGraphLoading = null;
      if (typeof renderClusterFilters === 'function') renderClusterFilters();
      if (currentView === 'graph') drawGraph();
    }).catch(() => { rvGraphLoading = null; });
    return rvGraphLoading;
  }
  var _rvDrawGraph = drawGraph;
  drawGraph = function () { if (!graphData) { rvEnsureGraph(); return; } return _rvDrawGraph.apply(this, arguments); };
  var _rvSwitchView = switchDesktopView;
  switchDesktopView = function (view) { const r = _rvSwitchView.apply(this, arguments); if (view === 'graph') rvEnsureGraph(); return r; };
  window.switchDesktopView = switchDesktopView;
  // Opens the graph the same way the Graph button does (stats panel included).
  window.rvOpenGraph = () => { if (currentView !== 'graph') { const b = $('btn-toggle-graph'); if (b) b.click(); } };

  var rvHelpLinkUpdaters = [];
  // Help dialog: Docs opens the built-in help page; GitHub uses Cargo.toml's repository and
  // Community uses COMMUNITY_URL. Each is disabled while its link is empty.
  (function () {
    const cards = [...document.querySelectorAll('#about-modal .flex-col.gap-gutter-xs > div')];
    const btnOf = re => { const c = cards.find(x => re.test(x.textContent)); return c && c.querySelector('button'); };
    const docs = btnOf(/Docs/), gh = btnOf(/GitHub repository/), comm = btnOf(/Community/);
    if (docs) { docs.id = 'rv-help-docs'; docs.onclick = () => window.open('/help', '_blank', 'noopener'); }
    const link = (b, id, key, field) => {
      if (!b) return; b.id = id;
      b.onclick = () => { const u = (rvStInfo || {})[key]; if (u) window.open(u, '_blank', 'noopener'); };
      const set = () => {
        const u = (rvStInfo || {})[key];
        b.disabled = !u;
        b.title = u ? u : 'No link yet: set ' + field + ' in Cargo.toml and rebuild';
      };
      set(); rvHelpLinkUpdaters.push(set);
    };
    link(gh, 'rv-help-github', 'repository', 'repository');
    link(comm, 'rv-help-community', 'community', 'COMMUNITY_URL in src/web.rs');
  })();

  // Vault manager: create a vault, open a folder as a vault, or go to Sync.
  (function () {
    const m = $('vault-manager-modal'); if (!m) return;
    const btn = label => [...m.querySelectorAll('button')].find(b => b.textContent.trim() === label);
    const parentOf = p => (p || '').replace(/\/[^\/]*\/?$/, '') || '/';
    const create = btn('Create'), open = btn('Open'), sync = btn('Sign in');
    if (create) {
      create.id = 'rv-vault-create';
      create.onclick = async () => {
        m.hidden = true;
        const name = await rvPrompt('New vault name', '', 'My vault');
        if (!name || !name.trim()) { m.hidden = false; return; }
        const parent = await rvPrompt('Create it inside this folder (full path)', parentOf((rvStInfo || {}).mainPath), '/Users/you/Documents');
        if (!parent || !parent.trim()) { m.hidden = false; return; }
        if (await rvSwitchVault({ create: name.trim(), parent: parent.trim() }) === false) m.hidden = false;
      };
    }
    if (open) {
      open.id = 'rv-vault-open';
      open.onclick = async () => {
        m.hidden = true;
        const dir = await rvPrompt('Folder to open as a vault (full path)', '', '/Users/you/Documents/Notes');
        if (!dir || !dir.trim()) { m.hidden = false; return; }
        if (await rvSwitchVault({ path: dir.trim() }) === false) m.hidden = false;
      };
    }
    if (sync) { sync.id = 'rv-vault-sync'; sync.onclick = () => { m.hidden = true; switchDesktopView('sync'); }; }
  })();
  rvJson('/api/vault-info').then(info => { rvStInfo = Object.assign({}, rvStInfo || {}, info); rvHelpLinkUpdaters.forEach(f => f()); }).catch(() => {});

  // ================= SKETCHPAD (.sketch files) =================
  // Hand-drawn diagrams: rectangles, diamonds, ellipses, arrows, lines, freehand pen and text.
  // A sketch is JSON in the vault ({ type, version, elements }); "Export SVG" saves a picture
  // beside it that notes can embed. The wobble comes from a per-shape seed, so it is stable.
  var rvSketches = [];
  async function rvLoadSketches() { try { rvSketches = await rvJson('/api/sketches'); } catch (_) { rvSketches = []; } }
  var RVSK_STROKES = ['ink', '#9E1C28', '#2563A8', '#2E7D4F', '#C26A00', '#6A4BB5'];
  var RVSK_FILLS = ['transparent', '#F6C9C7', '#C9DDF2', '#CDEBCF', '#F7E3A6', '#DED3F3'];
  var RVSK_FONTS = { hand: "'Chalkboard SE','Comic Neue','Segoe Print','Bradley Hand',cursive", sans: "'Space Grotesk',system-ui,sans-serif", mono: "'Space Mono',ui-monospace,monospace" };
  var RVSK_TOOLS = [
    ['select', 'arrow_selector_tool', 'Select', 'V'], ['hand', 'pan_tool', 'Move the board', 'H'],
    ['rect', 'crop_square', 'Rectangle', 'R'], ['diamond', 'diamond', 'Diamond', 'D'], ['ellipse', 'circle', 'Ellipse', 'O'],
    ['arrow', 'arrow_right_alt', 'Arrow', 'A'], ['line', 'horizontal_rule', 'Line', 'L'], ['pen', 'draw', 'Pen', 'P'],
    ['text', 'title', 'Text', 'T'], ['eraser', 'ink_eraser', 'Eraser', 'E'],
  ];
  var rvsk = {
    path: null, els: [], sel: new Set(), tool: 'select', lock: false, view: { x: 0, y: 0, z: 1 },
    undo: [], redo: [], saveT: null, drag: null, clip: null, editing: null, space: false, built: false, loadedFor: null,
    style: { stroke: 'ink', fill: 'transparent', fs: 'hachure', sw: 2, ss: 'solid', r: 1, o: 100, font: 'hand', size: 20, sh: 'none', eh: 'arrow' },
  };
  var SVGNS = 'http://www.w3.org/2000/svg';
  function skIsDark() { return document.documentElement.classList.contains('dark'); }
  function skInk(c, forExport) { return c === 'ink' ? (forExport || !skIsDark() ? '#1F1B1B' : '#E8E2E1') : c; }
  function skRng(seed) { let a = seed >>> 0; return () => { a = (a + 0x6D2B79F5) >>> 0; let t = a; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; }; }
  function skId() { return 's' + Date.now().toString(36) + Math.random().toString(36).slice(2, 7); }
  var f1 = n => Math.round(n * 10) / 10;

  // ---- geometry ----
  function skIsBox(el) { return el.t === 'rect' || el.t === 'diamond' || el.t === 'ellipse' || el.t === 'text'; }
  function skNorm(el) { if (el.w < 0) { el.x += el.w; el.w = -el.w; } if (el.h < 0) { el.y += el.h; el.h = -el.h; } }
  function skBox(el) {
    if (el.pts) {
      let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
      el.pts.forEach(([x, y]) => { x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y); });
      return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
    }
    return { x: Math.min(el.x, el.x + el.w), y: Math.min(el.y, el.y + el.h), w: Math.abs(el.w), h: Math.abs(el.h) };
  }
  function skSegDist(px, py, ax, ay, bx, by) {
    const dx = bx - ax, dy = by - ay, l2 = dx * dx + dy * dy;
    const t = l2 ? Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / l2)) : 0;
    return Math.hypot(px - (ax + t * dx), py - (ay + t * dy));
  }
  function skPoly(el) {
    const b = skBox(el), { x, y, w, h } = b;
    return el.t === 'diamond' ? [[x + w / 2, y], [x + w, y + h / 2], [x + w / 2, y + h], [x, y + h / 2]] : [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
  }
  function skHit(el, p, tol) {
    const b = skBox(el), pad = tol + (el.sw || 2);
    if (p[0] < b.x - pad || p[0] > b.x + b.w + pad || p[1] < b.y - pad || p[1] > b.y + b.h + pad) return false;
    if (el.t === 'text') return true;
    if (el.pts) { for (let i = 1; i < el.pts.length; i++) if (skSegDist(p[0], p[1], ...el.pts[i - 1], ...el.pts[i]) <= pad) return true; return el.pts.length === 1; }
    const filled = el.fill && el.fill !== 'transparent';
    if (el.t === 'ellipse') {
      const rx = b.w / 2 || 1, ry = b.h / 2 || 1, d = Math.hypot((p[0] - b.x - rx) / rx, (p[1] - b.y - ry) / ry);
      return filled ? d <= 1 + pad / Math.min(rx, ry) : Math.abs(d - 1) * Math.min(rx, ry) <= pad;
    }
    const poly = skPoly(el);
    let near = false; for (let i = 0; i < 4; i++) if (skSegDist(p[0], p[1], ...poly[i], ...poly[(i + 1) % 4]) <= pad) near = true;
    if (near || !filled) return near;
    if (el.t === 'rect') return true;
    const cx = b.x + b.w / 2, cy = b.y + b.h / 2; return Math.abs(p[0] - cx) / (b.w / 2 || 1) + Math.abs(p[1] - cy) / (b.h / 2 || 1) <= 1;
  }

  // ---- hand-drawn paths ----
  function skLine(x1, y1, x2, y2, rnd, r) {
    if (!r) return 'M' + f1(x1) + ' ' + f1(y1) + 'L' + f1(x2) + ' ' + f1(y2);
    const len = Math.hypot(x2 - x1, y2 - y1) || 1, off = Math.min(r * (0.6 + len * 0.012), r * 3.5), j = () => (rnd() - 0.5) * 2 * off;
    const nx = -(y2 - y1) / len, ny = (x2 - x1) / len, b1 = 0.25 + rnd() * 0.15, b2 = 0.6 + rnd() * 0.15;
    return 'M' + f1(x1 + j() * 0.25) + ' ' + f1(y1 + j() * 0.25) +
      'C' + f1(x1 + (x2 - x1) * b1 + nx * j()) + ' ' + f1(y1 + (y2 - y1) * b1 + ny * j()) + ' ' +
      f1(x1 + (x2 - x1) * b2 + nx * j()) + ' ' + f1(y1 + (y2 - y1) * b2 + ny * j()) + ' ' + f1(x2 + j() * 0.25) + ' ' + f1(y2 + j() * 0.25);
  }
  function skCurve(pts, closed) { // Catmull-Rom through points, as cubic Béziers
    const n = pts.length; if (n < 2) return '';
    const P = i => pts[closed ? (i + n) % n : Math.max(0, Math.min(n - 1, i))];
    let d = 'M' + f1(pts[0][0]) + ' ' + f1(pts[0][1]);
    for (let i = 0; i < (closed ? n : n - 1); i++) {
      const p0 = P(i - 1), p1 = P(i), p2 = P(i + 1), p3 = P(i + 2);
      d += 'C' + f1(p1[0] + (p2[0] - p0[0]) / 6) + ' ' + f1(p1[1] + (p2[1] - p0[1]) / 6) + ' ' + f1(p2[0] - (p3[0] - p1[0]) / 6) + ' ' + f1(p2[1] - (p3[1] - p1[1]) / 6) + ' ' + f1(p2[0]) + ' ' + f1(p2[1]);
    }
    return d + (closed ? 'Z' : '');
  }
  function skEllipsePath(b, rnd, r) {
    const cx = b.x + b.w / 2, cy = b.y + b.h / 2, rx = b.w / 2, ry = b.h / 2;
    if (!r) return 'M' + f1(cx - rx) + ' ' + f1(cy) + 'a' + f1(rx) + ' ' + f1(ry) + ' 0 1 0 ' + f1(rx * 2) + ' 0a' + f1(rx) + ' ' + f1(ry) + ' 0 1 0 ' + f1(-rx * 2) + ' 0Z';
    const n = 14, a0 = rnd() * Math.PI * 2, pts = [];
    for (let i = 0; i <= n + 1; i++) {
      const a = a0 + (i / n) * Math.PI * 2 + (i > n ? 0.25 : 0), k = 1 + (rnd() - 0.5) * 0.05 * r;
      pts.push([cx + Math.cos(a) * rx * k, cy + Math.sin(a) * ry * k]);
    }
    return skCurve(pts, false);
  }
  function skPenPath(pts) {
    if (pts.length < 2) { const [x, y] = pts[0] || [0, 0]; return 'M' + f1(x) + ' ' + f1(y) + 'l0.01 0'; }
    let d = 'M' + f1(pts[0][0]) + ' ' + f1(pts[0][1]);
    for (let i = 1; i < pts.length - 1; i++) { const m = [(pts[i][0] + pts[i + 1][0]) / 2, (pts[i][1] + pts[i + 1][1]) / 2]; d += 'Q' + f1(pts[i][0]) + ' ' + f1(pts[i][1]) + ' ' + f1(m[0]) + ' ' + f1(m[1]); }
    const l = pts[pts.length - 1]; return d + 'L' + f1(l[0]) + ' ' + f1(l[1]);
  }
  function skOutline(el) { // the stroke path (two passes when sketchy)
    const rnd = skRng(el.seed || 1), r = el.r || 0, passes = r ? 2 : 1, b = skBox(el);
    let d = '';
    for (let p = 0; p < passes; p++) {
      if (el.t === 'ellipse') d += skEllipsePath(b, rnd, r);
      else if (el.t === 'rect' || el.t === 'diamond') { const poly = skPoly(el); for (let i = 0; i < 4; i++) d += skLine(...poly[i], ...poly[(i + 1) % 4], rnd, r); }
      else if (el.t === 'line' || el.t === 'arrow') {
        for (let i = 1; i < el.pts.length; i++) d += skLine(...el.pts[i - 1], ...el.pts[i], rnd, r);
        if (el.t === 'arrow' && el.pts.length > 1) {
          const n = el.pts.length, hl = 12 + (el.sw || 2) * 2.5;
          const head = (tip, from) => { const a = Math.atan2(tip[1] - from[1], tip[0] - from[0]); return [0.45, -0.45].map(s => skLine(tip[0], tip[1], tip[0] - Math.cos(a + s) * hl, tip[1] - Math.sin(a + s) * hl, rnd, r * 0.5)).join(''); };
          if ((el.eh || 'arrow') === 'arrow') d += head(el.pts[n - 1], el.pts[n - 2]);
          if (el.sh === 'arrow') d += head(el.pts[0], el.pts[1]);
        }
      }
    }
    return d;
  }
  function skFillPath(el) {
    const b = skBox(el);
    if (el.t === 'ellipse') return skEllipsePath(b, skRng(1), 0);
    return 'M' + skPoly(el).map(p => f1(p[0]) + ' ' + f1(p[1])).join('L') + 'Z';
  }
  function skDash(el) { const w = el.sw || 2; return el.ss === 'dashed' ? (8 + w * 2) + ' ' + (6 + w * 2) : el.ss === 'dotted' ? '0.5 ' + (4 + w * 2.5) : ''; }
  function skPatternId(c) { return 'skh' + c.replace(/[^a-z0-9]/gi, ''); }
  function skPattern(defs, c) {
    const id = skPatternId(c); if (defs.querySelector('#' + id)) return id;
    const p = document.createElementNS(SVGNS, 'pattern');
    p.setAttribute('id', id); p.setAttribute('patternUnits', 'userSpaceOnUse'); p.setAttribute('width', '9'); p.setAttribute('height', '9'); p.setAttribute('patternTransform', 'rotate(-40)');
    p.innerHTML = '<line x1="0" y1="0" x2="0" y2="9" stroke="' + c + '" stroke-width="2.2"/>';
    defs.appendChild(p); return id;
  }
  function skTextLines(el) { return String(el.text || '').split('\n'); }
  var skMeasureCtx = null;
  function skMeasure(el) {
    skMeasureCtx = skMeasureCtx || document.createElement('canvas').getContext('2d');
    skMeasureCtx.font = el.size + 'px ' + RVSK_FONTS[el.font || 'hand'];
    const lines = skTextLines(el);
    el.w = Math.max(8, ...lines.map(l => skMeasureCtx.measureText(l || ' ').width));
    el.h = lines.length * el.size * 1.25;
  }
  function skElNode(el, defs, forExport) {
    const g = document.createElementNS(SVGNS, 'g');
    g.setAttribute('opacity', String((el.o == null ? 100 : el.o) / 100));
    const stroke = skInk(el.stroke || 'ink', forExport);
    if (el.t === 'text') {
      const t = document.createElementNS(SVGNS, 'text');
      t.setAttribute('font-family', RVSK_FONTS[el.font || 'hand']); t.setAttribute('font-size', el.size); t.setAttribute('fill', stroke);
      skTextLines(el).forEach((line, i) => {
        const s = document.createElementNS(SVGNS, 'tspan'); s.setAttribute('x', f1(el.x)); s.setAttribute('y', f1(el.y + el.size * (0.95 + i * 1.25))); s.textContent = line || ' '; t.appendChild(s);
      });
      g.appendChild(t); return g;
    }
    if ((el.t === 'rect' || el.t === 'diamond' || el.t === 'ellipse') && el.fill && el.fill !== 'transparent') {
      const fp = document.createElementNS(SVGNS, 'path'); fp.setAttribute('d', skFillPath(el));
      fp.setAttribute('fill', el.fs === 'solid' ? el.fill : 'url(#' + skPattern(defs, el.fill) + ')'); fp.setAttribute('stroke', 'none');
      g.appendChild(fp);
    }
    const p = document.createElementNS(SVGNS, 'path');
    p.setAttribute('d', el.t === 'pen' ? skPenPath(el.pts) : skOutline(el));
    p.setAttribute('fill', 'none'); p.setAttribute('stroke', stroke); p.setAttribute('stroke-width', el.t === 'pen' ? (el.sw || 2) * 1.3 : (el.sw || 2));
    p.setAttribute('stroke-linecap', 'round'); p.setAttribute('stroke-linejoin', 'round');
    const dash = el.t === 'pen' ? '' : skDash(el); if (dash) p.setAttribute('stroke-dasharray', dash);
    g.appendChild(p); return g;
  }

  // ---- view ----
  function skBuild() {
    const host = $('sketch-view'); if (!host || rvsk.built) return;
    rvsk.built = true;
    host.innerHTML = '';
    const svg = document.createElementNS(SVGNS, 'svg'); svg.setAttribute('class', 'rvsk-svg');
    svg.innerHTML = '<defs></defs><g class="rvsk-world"><g class="rvsk-els"></g><g class="rvsk-ui"></g></g>';
    host.appendChild(svg);
    const bar = h('div', 'rvsk-bar');
    RVSK_TOOLS.forEach(([id, icon, label, key], i) => {
      const b = h('button', 'rvsk-tool', '<span class="material-symbols-outlined">' + icon + '</span><kbd>' + (i < 9 ? i + 1 : 0) + '</kbd>');
      b.type = 'button'; b.dataset.tool = id; b.title = label + ' — ' + key + ' or ' + (i < 9 ? i + 1 : 0); b.onclick = () => skSetTool(id); bar.appendChild(b);
    });
    const lock = h('button', 'rvsk-tool rvsk-lock', '<span class="material-symbols-outlined">lock_open</span>'); lock.type = 'button'; lock.title = 'Keep the tool after drawing (Q)';
    lock.onclick = () => { rvsk.lock = !rvsk.lock; skChrome(); }; bar.prepend(lock);
    host.appendChild(bar);
    host.appendChild(h('div', 'rvsk-props'));
    const foot = h('div', 'rvsk-foot');
    foot.innerHTML = '<div class="rvsk-group"><button type="button" data-z="-" title="Zoom out"><span class="material-symbols-outlined">remove</span></button><button type="button" data-z="0" class="rvsk-zoom" title="Reset zoom">100%</button><button type="button" data-z="+" title="Zoom in"><span class="material-symbols-outlined">add</span></button></div>' +
      '<div class="rvsk-group"><button type="button" data-a="undo" title="Undo (⌘Z)"><span class="material-symbols-outlined">undo</span></button><button type="button" data-a="redo" title="Redo (⇧⌘Z)"><span class="material-symbols-outlined">redo</span></button></div>' +
      '<div class="rvsk-group"><button type="button" data-a="fit" title="Zoom to fit the drawing"><span class="material-symbols-outlined">fit_screen</span></button></div>';
    foot.onclick = e => {
      const b = e.target.closest('button'); if (!b) return;
      if (b.dataset.z === '+') skZoomAt(1.2); else if (b.dataset.z === '-') skZoomAt(1 / 1.2); else if (b.dataset.z === '0') { rvsk.view.z = 1; skApplyView(); }
      else if (b.dataset.a === 'undo') skUndo(); else if (b.dataset.a === 'redo') skRedo(); else if (b.dataset.a === 'fit') skFit();
    };
    host.appendChild(foot);
    const acts = h('div', 'rvsk-acts');
    acts.innerHTML = '<button type="button" data-a="export" title="Save the drawing as an SVG picture next to this sketch"><span class="material-symbols-outlined">image</span>Export SVG</button>';
    acts.onclick = e => { if (e.target.closest('[data-a="export"]')) skExport(); };
    host.appendChild(acts);
    host.appendChild(h('div', 'rvsk-empty', 'Pick a tool above, or press R, O, A, P or T, then drag on the board.'));
    svg.addEventListener('pointerdown', skDown);
    svg.addEventListener('pointermove', skMove);
    svg.addEventListener('pointerup', skUp);
    svg.addEventListener('pointercancel', skUp);
    svg.addEventListener('dblclick', skDbl);
    svg.addEventListener('wheel', skWheel, { passive: false });
    new ResizeObserver(() => skApplyView()).observe(host);
  }
  function skSvg() { return document.querySelector('#sketch-view .rvsk-svg'); }
  function skToWorld(e) { const r = skSvg().getBoundingClientRect(), v = rvsk.view; return [(e.clientX - r.left - v.x) / v.z, (e.clientY - r.top - v.y) / v.z]; }
  function skApplyView() {
    const svg = skSvg(); if (!svg) return;
    const v = rvsk.view; svg.querySelector('.rvsk-world').setAttribute('transform', 'translate(' + f1(v.x) + ' ' + f1(v.y) + ') scale(' + v.z + ')');
    svg.style.backgroundPosition = f1(v.x) + 'px ' + f1(v.y) + 'px'; svg.style.backgroundSize = (22 * v.z) + 'px ' + (22 * v.z) + 'px';
    const z = document.querySelector('#sketch-view .rvsk-zoom'); if (z) z.textContent = Math.round(v.z * 100) + '%';
    if (rvsk.path) try { localStorage.setItem('rv-sketch-view:' + rvsk.path, JSON.stringify(v)); } catch (_) {}
    skRenderUI();
  }
  function skZoomAt(k, cx, cy) {
    const svg = skSvg(); if (!svg) return; const r = svg.getBoundingClientRect(), v = rvsk.view;
    if (cx == null) { cx = r.width / 2; cy = r.height / 2; }
    const z = Math.max(0.1, Math.min(8, v.z * k)); v.x = cx - (cx - v.x) * (z / v.z); v.y = cy - (cy - v.y) * (z / v.z); v.z = z; skApplyView();
  }
  function skFit() {
    if (!rvsk.els.length) { rvsk.view = { x: 0, y: 0, z: 1 }; skApplyView(); return; }
    const bb = skAllBox(rvsk.els), r = skSvg().getBoundingClientRect();
    const z = Math.max(0.1, Math.min(2, Math.min((r.width - 160) / (bb.w || 1), (r.height - 200) / (bb.h || 1))));
    rvsk.view = { z, x: r.width / 2 - (bb.x + bb.w / 2) * z, y: r.height / 2 - (bb.y + bb.h / 2) * z }; skApplyView();
  }
  function skAllBox(list) {
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    list.forEach(el => { const b = skBox(el), p = (el.sw || 2) + 2; x0 = Math.min(x0, b.x - p); y0 = Math.min(y0, b.y - p); x1 = Math.max(x1, b.x + b.w + p); y1 = Math.max(y1, b.y + b.h + p); });
    return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
  }
  function skRender() {
    const svg = skSvg(); if (!svg) return;
    const defs = svg.querySelector('defs'), g = svg.querySelector('.rvsk-els');
    defs.innerHTML = ''; g.innerHTML = '';
    rvsk.els.forEach(el => { if (rvsk.editing && rvsk.editing.id === el.id) return; g.appendChild(skElNode(el, defs)); });
    const empty = document.querySelector('#sketch-view .rvsk-empty'); if (empty) empty.hidden = rvsk.els.length > 0;
    skRenderUI();
  }
  var skHandleSize = 9;
  function skHandles() { // [name, x, y] in world coords for the single selected element
    if (rvsk.sel.size !== 1) return [];
    const el = rvsk.els.find(e => rvsk.sel.has(e.id)); if (!el) return [];
    if (el.t === 'line' || el.t === 'arrow') return el.pts.map((p, i) => ['p' + i, p[0], p[1]]);
    if (el.t === 'text') return [];
    const b = skBox(el), pad = 6 / rvsk.view.z;
    return [['nw', b.x - pad, b.y - pad], ['ne', b.x + b.w + pad, b.y - pad], ['se', b.x + b.w + pad, b.y + b.h + pad], ['sw', b.x - pad, b.y + b.h + pad]];
  }
  function skRenderUI() {
    const svg = skSvg(); if (!svg) return;
    const ui = svg.querySelector('.rvsk-ui'), z = rvsk.view.z; ui.innerHTML = '';
    const add = (tag, attrs) => { const n = document.createElementNS(SVGNS, tag); for (const k in attrs) n.setAttribute(k, attrs[k]); ui.appendChild(n); return n; };
    const sel = rvsk.els.filter(e => rvsk.sel.has(e.id));
    sel.forEach(el => { const b = skBox(el), p = 6 / z; add('rect', { x: b.x - p, y: b.y - p, width: b.w + 2 * p, height: b.h + 2 * p, class: 'rvsk-selbox', 'stroke-width': 1 / z, 'stroke-dasharray': (4 / z) + ' ' + (3 / z) }); });
    if (sel.length > 1) { const b = skAllBox(sel), p = 10 / z; add('rect', { x: b.x - p, y: b.y - p, width: b.w + 2 * p, height: b.h + 2 * p, class: 'rvsk-selbox', 'stroke-width': 1 / z }); }
    const hs = skHandleSize / z;
    skHandles().forEach(([, x, y]) => add('rect', { x: x - hs / 2, y: y - hs / 2, width: hs, height: hs, rx: 2 / z, class: 'rvsk-handle', 'stroke-width': 1.2 / z }));
    const d = rvsk.drag; if (d && d.kind === 'marquee') {
      const x = Math.min(d.start[0], d.cur[0]), y = Math.min(d.start[1], d.cur[1]);
      add('rect', { x, y, width: Math.abs(d.cur[0] - d.start[0]), height: Math.abs(d.cur[1] - d.start[1]), class: 'rvsk-marquee', 'stroke-width': 1 / z });
    }
  }
  function skChrome() { // toolbar state and the properties panel
    document.querySelectorAll('#sketch-view .rvsk-tool[data-tool]').forEach(b => b.classList.toggle('on', b.dataset.tool === rvsk.tool));
    const lock = document.querySelector('#sketch-view .rvsk-lock'); if (lock) { lock.classList.toggle('on', rvsk.lock); lock.querySelector('span').textContent = rvsk.lock ? 'lock' : 'lock_open'; }
    const svg = skSvg(); if (svg) svg.dataset.tool = rvsk.space ? 'hand' : rvsk.tool;
    skProps();
  }
  function skSetTool(t) { if (rvsk.editing) skEndText(); rvsk.tool = t; if (t !== 'select') rvsk.sel.clear(); skChrome(); skRenderUI(); }

  // ---- properties ----
  function skProps() {
    const box = document.querySelector('#sketch-view .rvsk-props'); if (!box) return;
    const sel = rvsk.els.filter(e => rvsk.sel.has(e.id));
    const drawing = ['rect', 'diamond', 'ellipse', 'arrow', 'line', 'pen', 'text'].includes(rvsk.tool);
    if (!sel.length && !drawing) { box.hidden = true; return; }
    box.hidden = false;
    const kinds = new Set(sel.length ? sel.map(e => e.t) : [rvsk.tool]);
    const cur = k => sel.length ? sel[0][k] : rvsk.style[k];
    const has = list => [...kinds].some(k => list.includes(k));
    const row = (label, inner) => '<div class="rvsk-prop"><div class="rvsk-plabel">' + label + '</div><div class="rvsk-pbtns">' + inner + '</div></div>';
    const opt = (k, v, inner, title) => '<button type="button" data-k="' + k + '" data-v="' + v + '" title="' + (title || '') + '" class="' + (String(cur(k)) === String(v) ? 'on' : '') + '">' + inner + '</button>';
    const sw = (k, c) => opt(k, c, '<i style="background:' + (c === 'transparent' ? 'transparent' : skInk(c)) + '"' + (c === 'transparent' ? ' class="none"' : '') + '></i>', c === 'ink' ? 'Ink' : c === 'transparent' ? 'None' : c);
    let html = row('Stroke', RVSK_STROKES.map(c => sw('stroke', c)).join(''));
    if (has(['rect', 'diamond', 'ellipse'])) {
      html += row('Background', RVSK_FILLS.map(c => sw('fill', c)).join(''));
      html += row('Fill', opt('fs', 'hachure', '<span class="material-symbols-outlined">texture</span>', 'Hatched') + opt('fs', 'solid', '<span class="material-symbols-outlined">square</span>', 'Solid'));
    }
    if (has(['rect', 'diamond', 'ellipse', 'arrow', 'line', 'pen'])) html += row('Stroke width', [1, 2, 4].map(w => opt('sw', w, '<b style="height:' + w + 'px"></b>', ['Thin', 'Bold', 'Extra bold'][[1, 2, 4].indexOf(w)])).join(''));
    if (has(['rect', 'diamond', 'ellipse', 'arrow', 'line'])) {
      html += row('Stroke style', opt('ss', 'solid', '<b class="ln"></b>', 'Solid') + opt('ss', 'dashed', '<b class="ln dashed"></b>', 'Dashed') + opt('ss', 'dotted', '<b class="ln dotted"></b>', 'Dotted'));
      html += row('Sloppiness', opt('r', 0, 'Neat', 'Straight lines') + opt('r', 1, 'Sketchy', 'Hand-drawn') + opt('r', 2, 'Loose', 'Very hand-drawn'));
    }
    if (has(['arrow'])) {
      const shOn = cur('sh') === 'arrow', ehOn = (cur('eh') || 'arrow') === 'arrow';
      const tog = (k, on, icon, title) => '<button type="button" data-k="' + k + '" data-v="' + (on ? 'none' : 'arrow') + '" title="' + title + '" class="' + (on ? 'on' : '') + '"><span class="material-symbols-outlined">' + icon + '</span></button>';
      html += row('Arrowheads', tog('sh', shOn, 'west', 'Head at the start') + tog('eh', ehOn, 'east', 'Head at the end'));
    }
    if (has(['text'])) {
      html += row('Font', opt('font', 'hand', '<span style="font-family:' + RVSK_FONTS.hand.replace(/"/g, '') + '">Hand</span>', 'Handwritten') + opt('font', 'sans', 'Sans', 'Space Grotesk') + opt('font', 'mono', '<span style="font-family:Space Mono">Code</span>', 'Space Mono'));
      html += row('Size', opt('size', 16, 'S') + opt('size', 20, 'M') + opt('size', 28, 'L') + opt('size', 40, 'XL'));
    }
    html += '<div class="rvsk-prop"><div class="rvsk-plabel">Opacity <span>' + (cur('o') == null ? 100 : cur('o')) + '</span></div><input type="range" min="10" max="100" step="10" value="' + (cur('o') == null ? 100 : cur('o')) + '" data-k="o"></div>';
    if (sel.length) html += row('Layers', '<button type="button" data-a="back" title="Send to back"><span class="material-symbols-outlined">flip_to_back</span></button><button type="button" data-a="front" title="Bring to front"><span class="material-symbols-outlined">flip_to_front</span></button>') +
      row('Actions', '<button type="button" data-a="dup" title="Duplicate (⌘D)"><span class="material-symbols-outlined">content_copy</span></button><button type="button" data-a="del" title="Delete (Delete)"><span class="material-symbols-outlined">delete</span></button>');
    box.innerHTML = html;
    box.onclick = e => {
      const b = e.target.closest('button'); if (!b) return;
      if (b.dataset.a) { skAction(b.dataset.a); return; }
      let v = b.dataset.v; if (['sw', 'r', 'size'].includes(b.dataset.k)) v = +v;
      skApply(b.dataset.k, v);
    };
    box.oninput = e => { if (e.target.dataset.k === 'o') { skApply('o', +e.target.value, true); e.target.previousElementSibling.querySelector('span').textContent = e.target.value; } };
    box.onchange = e => { if (e.target.dataset.k === 'o') skEnd(); };
  }
  function skApply(k, v, live) {
    rvsk.style[k] = v;
    const sel = rvsk.els.filter(e => rvsk.sel.has(e.id));
    if (sel.length) {
      if (!rvsk.before) skBegin();
      sel.forEach(el => { if (k === 'fill' || k === 'fs') { if (!['rect', 'diamond', 'ellipse'].includes(el.t)) return; } el[k] = v; if (el.t === 'text' && (k === 'font' || k === 'size')) skMeasure(el); });
      skRender(); if (!live) skEnd();
    }
    if (!live) skProps();
  }
  function skAction(a) {
    const sel = rvsk.els.filter(e => rvsk.sel.has(e.id)); if (!sel.length) return;
    skBegin();
    if (a === 'del') { rvsk.els = rvsk.els.filter(e => !rvsk.sel.has(e.id)); rvsk.sel.clear(); }
    else if (a === 'front') rvsk.els = rvsk.els.filter(e => !rvsk.sel.has(e.id)).concat(sel);
    else if (a === 'back') rvsk.els = sel.concat(rvsk.els.filter(e => !rvsk.sel.has(e.id)));
    else if (a === 'dup') skPaste(sel, 16);
    skEnd(); skRender(); skProps();
  }
  function skPaste(list, off) {
    const copies = JSON.parse(JSON.stringify(list)).map(el => {
      el.id = skId(); el.seed = Math.floor(Math.random() * 2 ** 31);
      if (el.pts) el.pts = el.pts.map(([x, y]) => [x + off, y + off]); else { el.x += off; el.y += off; }
      return el;
    });
    rvsk.els = rvsk.els.concat(copies); rvsk.sel = new Set(copies.map(e => e.id));
  }

  // ---- undo and saving ----
  function skBegin() { rvsk.before = JSON.stringify(rvsk.els); }
  function skEnd() {
    if (rvsk.before == null) return;
    const now = JSON.stringify(rvsk.els);
    if (now !== rvsk.before) { rvsk.undo.push(rvsk.before); if (rvsk.undo.length > 200) rvsk.undo.shift(); rvsk.redo = []; skSaveSoon(); }
    rvsk.before = null;
  }
  function skUndo() { if (!rvsk.undo.length) return; rvsk.redo.push(JSON.stringify(rvsk.els)); rvsk.els = JSON.parse(rvsk.undo.pop()); rvsk.sel.clear(); skRender(); skProps(); skSaveSoon(); }
  function skRedo() { if (!rvsk.redo.length) return; rvsk.undo.push(JSON.stringify(rvsk.els)); rvsk.els = JSON.parse(rvsk.redo.pop()); rvsk.sel.clear(); skRender(); skProps(); skSaveSoon(); }
  function skDoc() { return { type: 'rust-vault-sketch', version: 1, elements: rvsk.els }; }
  function skSaveSoon() { clearTimeout(rvsk.saveT); rvsk.saveT = setTimeout(skSaveNow, 500); }
  async function skSaveNow(keepalive) {
    clearTimeout(rvsk.saveT); rvsk.saveT = null;
    if (!rvsk.path || !rvsk.dirtyFor) return;
    const path = rvsk.path, body = JSON.stringify(skDoc());
    rvsk.dirtyFor = null;
    try { await rvJson('/api/sketch?path=' + encodeURIComponent(path), { method: 'PUT', body, keepalive: !!keepalive, headers: { 'Content-Type': 'application/json' } }); }
    catch (e) { rvToast('Could not save the sketch: ' + e.message, true); }
  }
  var _skSaveSoon = skSaveSoon;
  skSaveSoon = function () { rvsk.dirtyFor = rvsk.path; _skSaveSoon(); };
  function skFlush() { if (rvsk.editing) skEndText(); if (rvsk.saveT) skSaveNow(true); }
  window.addEventListener('pagehide', skFlush);
  document.addEventListener('visibilitychange', () => { if (document.hidden) skFlush(); });

  async function rvskShow(path) {
    skBuild();
    if (rvsk.loadedFor === path) { skApplyView(); skRender(); skChrome(); return; }
    skFlush();
    rvsk.path = path; rvsk.loadedFor = path; rvsk.els = []; rvsk.sel.clear(); rvsk.undo = []; rvsk.redo = [];
    try { rvsk.view = JSON.parse(localStorage.getItem('rv-sketch-view:' + path) || 'null') || { x: 80, y: 80, z: 1 }; } catch (_) { rvsk.view = { x: 80, y: 80, z: 1 }; }
    skApplyView(); skRender(); skChrome();
    try {
      const r = await rvJson('/api/sketch?path=' + encodeURIComponent(path));
      if (rvsk.path !== path) return;
      if (!r.data) { rvsk.loadedFor = null; rvsk.path = null; rvToast('This sketch file is not valid JSON, so it was left untouched.', true); return; }
      rvsk.els = Array.isArray(r.data.elements) ? r.data.elements.filter(e => e && typeof e === 'object' && e.t) : [];
      skRender(); skChrome();
    } catch (e) { rvToast('Could not open the sketch: ' + e.message, true); }
  }

  // ---- pointer ----
  function skTopHit(p) { const tol = 5 / rvsk.view.z; for (let i = rvsk.els.length - 1; i >= 0; i--) if (skHit(rvsk.els[i], p, tol)) return rvsk.els[i]; return null; }
  function skDown(e) {
    if (rvsk.editing) { skEndText(); return; }
    const svg = skSvg(); svg.setPointerCapture(e.pointerId);
    const p = skToWorld(e);
    if (rvsk.space || rvsk.tool === 'hand' || e.button === 1) { rvsk.drag = { kind: 'pan', sx: e.clientX, sy: e.clientY, vx: rvsk.view.x, vy: rvsk.view.y }; svg.classList.add('panning'); return; }
    if (e.button !== 0) return;
    const t = rvsk.tool;
    if (t === 'select') {
      const hs = (skHandleSize + 4) / rvsk.view.z, hit = skHandles().find(([, x, y]) => Math.abs(p[0] - x) <= hs / 2 && Math.abs(p[1] - y) <= hs / 2);
      if (hit) { const el = rvsk.els.find(x => rvsk.sel.has(x.id)); skBegin(); rvsk.drag = { kind: 'handle', h: hit[0], el, orig: JSON.parse(JSON.stringify(el)), box: skBox(el) }; return; }
      // Inside an already selected shape counts as a hit, so unfilled shapes can be dragged from the middle.
      const inSel = !e.shiftKey && rvsk.els.slice().reverse().find(x => rvsk.sel.has(x.id) && (b => p[0] >= b.x && p[0] <= b.x + b.w && p[1] >= b.y && p[1] <= b.y + b.h)(skBox(x)));
      const el = inSel || skTopHit(p);
      if (el) {
        if (e.shiftKey) { if (rvsk.sel.has(el.id)) rvsk.sel.delete(el.id); else rvsk.sel.add(el.id); }
        else if (!rvsk.sel.has(el.id)) rvsk.sel = new Set([el.id]);
        if (e.altKey) { skBegin(); skPaste(rvsk.els.filter(x => rvsk.sel.has(x.id)), 0); }
        else skBegin();
        rvsk.drag = { kind: 'move', last: p, moved: false };
      } else {
        if (!e.shiftKey) rvsk.sel.clear();
        rvsk.drag = { kind: 'marquee', start: p, cur: p, base: new Set(rvsk.sel) };
      }
      skRenderUI(); skProps(); return;
    }
    if (t === 'eraser') { skBegin(); rvsk.drag = { kind: 'erase' }; skErase(p); return; }
    if (t === 'text') { e.preventDefault(); skNewText(p); return; }
    skBegin();
    const s = rvsk.style, el = { id: skId(), t, seed: Math.floor(Math.random() * 2 ** 31), stroke: s.stroke, sw: s.sw, ss: s.ss, r: s.r, o: s.o };
    if (t === 'pen') el.pts = [p];
    else if (t === 'line' || t === 'arrow') { el.pts = [p, p]; if (t === 'arrow') { el.sh = s.sh; el.eh = s.eh; } }
    else Object.assign(el, { x: p[0], y: p[1], w: 0, h: 0, fill: s.fill, fs: s.fs });
    rvsk.els.push(el); rvsk.drag = { kind: 'create', el, start: p };
    skRender();
  }
  function skMove(e) {
    const d = rvsk.drag; if (!d) return;
    if (d.kind === 'pan') { rvsk.view.x = d.vx + e.clientX - d.sx; rvsk.view.y = d.vy + e.clientY - d.sy; skApplyView(); return; }
    const p = skToWorld(e);
    if (d.kind === 'move') {
      const dx = p[0] - d.last[0], dy = p[1] - d.last[1]; if (!dx && !dy) return;
      rvsk.els.forEach(el => { if (!rvsk.sel.has(el.id)) return; if (el.pts) el.pts = el.pts.map(([x, y]) => [x + dx, y + dy]); else { el.x += dx; el.y += dy; } });
      d.last = p; d.moved = true; skRender(); return;
    }
    if (d.kind === 'marquee') {
      d.cur = p; const x0 = Math.min(d.start[0], p[0]), x1 = Math.max(d.start[0], p[0]), y0 = Math.min(d.start[1], p[1]), y1 = Math.max(d.start[1], p[1]);
      rvsk.sel = new Set(d.base); rvsk.els.forEach(el => { const b = skBox(el); if (b.x >= x0 && b.y >= y0 && b.x + b.w <= x1 && b.y + b.h <= y1) rvsk.sel.add(el.id); });
      skRenderUI(); return;
    }
    if (d.kind === 'erase') { skErase(p); return; }
    if (d.kind === 'create') {
      const el = d.el;
      if (el.t === 'pen') { const l = el.pts[el.pts.length - 1]; if (Math.hypot(p[0] - l[0], p[1] - l[1]) * rvsk.view.z > 1.5) el.pts.push(p); }
      else if (el.pts) el.pts[1] = e.shiftKey ? skSnap45(d.start, p) : p;
      else { let w = p[0] - d.start[0], hgt = p[1] - d.start[1]; if (e.shiftKey) { const m = Math.max(Math.abs(w), Math.abs(hgt)); w = Math.sign(w || 1) * m; hgt = Math.sign(hgt || 1) * m; } el.x = d.start[0]; el.y = d.start[1]; el.w = w; el.h = hgt; }
      skRender(); return;
    }
    if (d.kind === 'handle') {
      const el = d.el, o = d.orig;
      if (d.h[0] === 'p') { el.pts[+d.h.slice(1)] = e.shiftKey ? skSnap45(el.pts[+d.h.slice(1) === 0 ? 1 : 0], p) : p; skRender(); return; }
      const b = d.box, ax = d.h.includes('w') ? b.x + b.w : b.x, ay = d.h.includes('n') ? b.y + b.h : b.y;
      let nx = Math.min(ax, p[0]), ny = Math.min(ay, p[1]), nw = Math.abs(p[0] - ax), nh = Math.abs(p[1] - ay);
      if (e.shiftKey && b.w && b.h) { const k = Math.max(nw / b.w, nh / b.h); nw = b.w * k; nh = b.h * k; nx = p[0] < ax ? ax - nw : ax; ny = p[1] < ay ? ay - nh : ay; }
      if (el.pts) { const sx = b.w ? nw / b.w : 1, sy = b.h ? nh / b.h : 1; el.pts = o.pts.map(([x, y]) => [nx + (x - b.x) * sx, ny + (y - b.y) * sy]); }
      else Object.assign(el, { x: nx, y: ny, w: Math.max(nw, 2), h: Math.max(nh, 2) });
      skRender();
    }
  }
  function skSnap45(a, p) { const dx = p[0] - a[0], dy = p[1] - a[1], ang = Math.round(Math.atan2(dy, dx) / (Math.PI / 4)) * (Math.PI / 4), len = Math.hypot(dx, dy); return [a[0] + Math.cos(ang) * len, a[1] + Math.sin(ang) * len]; }
  function skErase(p) { const el = skTopHit(p); if (el) { rvsk.els = rvsk.els.filter(x => x !== el); rvsk.sel.delete(el.id); skRender(); } }
  function skUp(e) {
    const d = rvsk.drag; rvsk.drag = null;
    const svg = skSvg(); if (svg) svg.classList.remove('panning');
    if (!d) return;
    if (d.kind === 'create') {
      const el = d.el, b = skBox(el), tiny = el.t === 'pen' ? false : Math.max(b.w, b.h) * rvsk.view.z < 4;
      if (tiny) { rvsk.els = rvsk.els.filter(x => x !== el); rvsk.before = null; skRender(); return; }
      if (!el.pts) skNorm(el);
      skEnd(); rvsk.sel = new Set([el.id]);
      if (!rvsk.lock && el.t !== 'pen') rvsk.tool = 'select';
      skRender(); skChrome(); return;
    }
    if (d.kind === 'move' || d.kind === 'handle' || d.kind === 'erase') { skEnd(); skRender(); skProps(); }
    if (d.kind === 'marquee') { skRenderUI(); skProps(); }
  }
  function skWheel(e) {
    e.preventDefault();
    const r = skSvg().getBoundingClientRect();
    if (e.ctrlKey || e.metaKey) skZoomAt(Math.exp(-e.deltaY * 0.01), e.clientX - r.left, e.clientY - r.top);
    else { rvsk.view.x -= e.deltaX; rvsk.view.y -= e.deltaY; skApplyView(); }
  }
  function skDbl(e) {
    const p = skToWorld(e), el = skTopHit(p);
    if (el && el.t === 'text') { skEditText(el); return; }
    if (!el) skNewText(p);
  }

  // ---- text ----
  function skNewText(p) {
    const s = rvsk.style, el = { id: skId(), t: 'text', x: p[0], y: p[1] - s.size * 0.6, text: '', stroke: s.stroke, font: s.font, size: s.size, o: s.o, seed: 1 };
    skBegin(); rvsk.els.push(el); skMeasure(el); skEditText(el, true);
  }
  function skEditText(el, isNew) {
    if (!isNew) skBegin();
    rvsk.editing = el; rvsk.sel = new Set([el.id]); skRender();
    const host = $('sketch-view'), v = rvsk.view, r = skSvg().getBoundingClientRect(), hr = host.getBoundingClientRect();
    const ta = document.createElement('textarea'); ta.className = 'rvsk-text'; ta.value = el.text || ''; ta.spellcheck = false;
    Object.assign(ta.style, { left: (r.left - hr.left + v.x + el.x * v.z) + 'px', top: (r.top - hr.top + v.y + el.y * v.z) + 'px', fontFamily: RVSK_FONTS[el.font || 'hand'], fontSize: (el.size * v.z) + 'px', color: skInk(el.stroke || 'ink'), lineHeight: '1.25' });
    const fit = () => { ta.style.height = '0'; ta.style.height = ta.scrollHeight + 'px'; ta.style.width = '0'; ta.style.width = Math.max(40, ta.scrollWidth + 8) + 'px'; };
    ta.oninput = fit;
    ta.onkeydown = ev => { ev.stopPropagation(); if (ev.key === 'Escape' || (ev.key === 'Enter' && (ev.metaKey || ev.ctrlKey))) { ev.preventDefault(); skEndText(); } };
    ta.onblur = () => skEndText();
    host.appendChild(ta); fit(); ta.focus(); setTimeout(() => { if (rvsk.textarea === ta) ta.focus(); }, 0);
    rvsk.textarea = ta;
  }
  function skEndText() {
    const el = rvsk.editing, ta = rvsk.textarea; if (!el) return;
    rvsk.editing = null; rvsk.textarea = null;
    if (ta) { el.text = ta.value.replace(/\s+$/, ''); ta.onblur = null; ta.remove(); }
    if (!el.text) { rvsk.els = rvsk.els.filter(x => x !== el); rvsk.sel.delete(el.id); } else skMeasure(el);
    skEnd(); if (!rvsk.lock) rvsk.tool = 'select'; skRender(); skChrome();
  }

  // ---- keyboard ----
  document.addEventListener('keydown', e => {
    const view = $('sketch-view'); if (!view || view.hidden || rvsk.editing) return;
    const tg = e.target && e.target.closest ? e.target : null; if (tg && tg.closest('input,textarea,select,[contenteditable="true"],.cm-editor')) return;
    if (document.querySelector('.rv-modal:not([hidden]), .rvs-overlay:not([hidden])')) return;
    const mod = e.metaKey || e.ctrlKey, k = e.key.toLowerCase();
    let done = true;
    if (k === ' ' && !mod) { if (!rvsk.space) { rvsk.space = true; skChrome(); } }
    else if (mod && k === 'z') { if (e.shiftKey) skRedo(); else skUndo(); }
    else if (mod && k === 'y') skRedo();
    else if (mod && k === 'a') { rvsk.sel = new Set(rvsk.els.map(x => x.id)); rvsk.tool = 'select'; skChrome(); skRenderUI(); }
    else if (mod && k === 'd') skAction('dup');
    else if (mod && k === 'c') { rvsk.clip = JSON.stringify(rvsk.els.filter(x => rvsk.sel.has(x.id))); done = rvsk.sel.size > 0; }
    else if (mod && k === 'x') { rvsk.clip = JSON.stringify(rvsk.els.filter(x => rvsk.sel.has(x.id))); skAction('del'); }
    else if (mod && k === 'v') { if (rvsk.clip) { skBegin(); skPaste(JSON.parse(rvsk.clip), 24); skEnd(); skRender(); skProps(); } else done = false; }
    else if (mod) done = false;
    else if (k === 'delete' || k === 'backspace') skAction('del');
    else if (k === 'escape') { rvsk.sel.clear(); rvsk.tool = 'select'; skChrome(); skRenderUI(); }
    else if (k === 'enter' && rvsk.sel.size === 1) { const el = rvsk.els.find(x => rvsk.sel.has(x.id)); if (el && el.t === 'text') skEditText(el); else done = false; }
    else if (k.startsWith('arrow') && rvsk.sel.size) {
      const n = e.shiftKey ? 10 : 1, dx = k === 'arrowleft' ? -n : k === 'arrowright' ? n : 0, dy = k === 'arrowup' ? -n : k === 'arrowdown' ? n : 0;
      skBegin(); rvsk.els.forEach(el => { if (!rvsk.sel.has(el.id)) return; if (el.pts) el.pts = el.pts.map(([x, y]) => [x + dx, y + dy]); else { el.x += dx; el.y += dy; } }); skEnd(); skRender();
    }
    else if (k === 'q') { rvsk.lock = !rvsk.lock; skChrome(); }
    else {
      const byKey = RVSK_TOOLS.findIndex(([, , , key]) => key.toLowerCase() === k), byNum = /^[0-9]$/.test(k) ? (k === '0' ? 9 : +k - 1) : -1;
      const i = byKey >= 0 ? byKey : byNum; if (i >= 0 && RVSK_TOOLS[i]) skSetTool(RVSK_TOOLS[i][0]); else done = false;
    }
    if (done) { e.preventDefault(); e.stopPropagation(); }
  }, true);
  document.addEventListener('keyup', e => { if (e.key === ' ' && rvsk.space) { rvsk.space = false; skChrome(); } });

  // ---- export ----
  function skExportSvg() {
    const els = rvsk.els; if (!els.length) return null;
    const bb = skAllBox(els), pad = 24, svg = document.createElementNS(SVGNS, 'svg');
    svg.setAttribute('xmlns', SVGNS); svg.setAttribute('viewBox', [f1(bb.x - pad), f1(bb.y - pad), f1(bb.w + pad * 2), f1(bb.h + pad * 2)].join(' '));
    svg.setAttribute('width', Math.ceil(bb.w + pad * 2)); svg.setAttribute('height', Math.ceil(bb.h + pad * 2));
    const defs = document.createElementNS(SVGNS, 'defs'); svg.appendChild(defs);
    const bg = document.createElementNS(SVGNS, 'rect'); bg.setAttribute('x', bb.x - pad); bg.setAttribute('y', bb.y - pad); bg.setAttribute('width', bb.w + pad * 2); bg.setAttribute('height', bb.h + pad * 2); bg.setAttribute('fill', '#FCFAF9'); svg.appendChild(bg);
    els.forEach(el => svg.appendChild(skElNode(el, defs, true)));
    return new XMLSerializer().serializeToString(svg);
  }
  async function skExport() {
    if (!rvsk.path) return;
    const svg = skExportSvg(); if (!svg) { rvToast('Draw something first'); return; }
    await skSaveNow();
    try {
      const r = await rvJson('/api/sketch?export=svg&path=' + encodeURIComponent(rvsk.path), { method: 'POST', body: svg, headers: { 'Content-Type': 'image/svg+xml' } });
      rvToast('Saved ' + r.path + ' — embed it in a note with ![[' + r.path.split('/').pop() + ']]');
    } catch (e) { rvToast('Export failed: ' + e.message, true); }
  }

  // ---- tabs, files and commands ----
  async function rvNewSketch() {
    let folder = '';
    if (rvSettings.canvasLocation === 'current' && currentFile && currentFile.includes('/')) folder = currentFile.split('/').slice(0, -1).join('/') + '/';
    try {
      const r = await rvJson('/api/sketch?path=' + encodeURIComponent(folder + 'Untitled.sketch'), { method: 'POST', body: JSON.stringify({ type: 'rust-vault-sketch', version: 1, elements: [] }), headers: { 'Content-Type': 'application/json' } });
      await rvLoadSketches(); renderSidebar(files);
      rvOpenSketchFile(r.path);
      skSetTool('rect');
    } catch (e) { rvToast('Could not create the sketch: ' + e.message, true); }
  }
  function rvOpenSketchFile(path) {
    let t = tabs.find(x => x.type === 'sketch' && x.file === path);
    if (!t) {
      const cur = rvActiveTab();
      if (cur && cur.type === 'new') t = cur;
      else { tabCounter++; t = { id: 'tab-' + tabCounter }; tabs.push(t); }
      Object.assign(t, { type: 'sketch', file: path, title: baseName(path).replace(/\.sketch$/, ''), icon: 'gesture' });
    }
    activateTab(t.id);
  }
  RV_MAIN_VIEWS.push('sketch-view');
  var _rvskActivate = activateTab;
  activateTab = function (id) {
    const t = tabs.find(x => x.id === id); if (!t) return;
    if (t.type !== 'sketch') { skFlush(); return _rvskActivate(id); }
    if (typeof rvc !== 'undefined' && rvc.editing) rvcEndEdit();
    if (typeof rvcFlush === 'function') rvcFlush();
    if (['graph', 'canvas', 'publish', 'sync'].includes(currentView)) _rvTvSwitch('workspace');
    activeTabId = id; renderTabs();
    rvHideMainViews('sketch-view');
    $('status-view').textContent = 'Sketch'; $('status-file').textContent = t.file || 'Sketch';
    rvUpdateViewHeader();
    rvskShow(t.file);
  };
  var _rvskSwitch = switchDesktopView;
  switchDesktopView = function (view) {
    const r = _rvskSwitch(view);
    if (view === 'workspace') { const t = rvActiveTab(); if (t && t.type === 'sketch') rvHideMainViews('sketch-view'); }
    return r;
  };
  window.switchDesktopView = switchDesktopView;
  var _rvskSidebar = renderSidebar;
  renderSidebar = function (list) {
    const r = _rvskSidebar((list || []).concat(rvSketches.filter(s => !(list || []).includes(s))));
    document.querySelectorAll('#sidebar .sidebar-file[data-file$=".sketch"]').forEach(b => {
      if (!b.querySelector('.rv-file-badge')) b.insertAdjacentHTML('beforeend', '<span class="rv-file-badge">SKETCH</span>');
      const t = rvActiveTab(); b.classList.toggle('rv-canvas-active', !!(t && t.type === 'sketch' && t.file === b.dataset.file));
    });
    return r;
  };
  var _rvskOpen = openFile;
  openFile = async function (path) {
    if (/\.sketch$/i.test(path || '')) { rvOpenSketchFile(path); return; }
    const t = rvActiveTab();
    if (t && t.type === 'sketch' && /\.md$/i.test(path || '')) {
      skFlush(); Object.assign(t, { type: 'workspace', file: path, title: baseName(path), icon: 'description' });
      activateTab(t.id); return;
    }
    return _rvskOpen.apply(this, arguments);
  };
  window._openFile = openFile; window.openFile = openFile;
  var _rvskSplit = rvSplitOpen;
  rvSplitOpen = function (spec) {
    if (spec && spec.path && /\.sketch$/i.test(spec.path)) { rvOpenSketchFile(spec.path); rvToast('Sketches open in the main area'); return; }
    return _rvskSplit.apply(this, arguments);
  };
  var _rvskLoad = loadFiles;
  loadFiles = async function () { await rvLoadSketches(); return _rvskLoad.apply(this, arguments); };
  cmdCommands.push({ id: 'new-sketch', label: 'Create new sketch', icon: 'gesture', hotkey: '', action: rvNewSketch });
  document.addEventListener('click', e => {
    const b = e.target.closest && e.target.closest('[data-newtab-action="sketch"]'); if (!b) return;
    e.stopImmediatePropagation(); e.preventDefault(); rvNewSketch();
  }, true);
  rvLoadSketches().then(() => renderSidebar(files));
  window.rvSketchDebug = () => ({ path: rvsk.path, els: rvsk.els, tool: rvsk.tool, sel: [...rvsk.sel], view: rvsk.view });

  // ================= GITHUB SYNC (the Sync view) =================
  // Five steps over plain git: a repository on this computer, a GitHub repository to link,
  // when to sync, the first sync, then status and history. Sign-in is whatever git on this
  // computer already uses (an SSH key, or HTTPS credentials saved by GitHub CLI or Git
  // Credential Manager); Rust Vault never asks for or stores a password or token.
  var rvGit = { state: null, step: null, busy: false, log: '', timer: null, failing: false };
  var RVG_STEPS = [
    ['This computer', 'Git repository'], ['GitHub repository', 'Create or link'], ['Schedule', 'When to sync'],
    ['First sync', 'Commit and push'], ['Live', 'Status and history'],
  ];
  function rvgDone(s) {
    s = s || {};
    return [!!s.repo, !!s.remote, !!s.repo && s.auto_minutes != null && rvGit.scheduleSeen, !!s.upstream, !!s.upstream];
  }
  function rvgCurrent(s) { const d = rvgDone(s); const i = d.findIndex(x => !x); return i < 0 ? 4 : i; }
  async function rvGitLoad() {
    try { rvGit.state = await rvJson('/api/git/state'); } catch (e) { rvGit.state = { error: e.message }; }
    if (rvGit.state && rvGit.state.auto_minutes) rvGit.scheduleSeen = true;
    rvGitTimerSet();
    rvGitRender();
    return rvGit.state;
  }
  function rvgEsc(s) { return String(s == null ? '' : s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c])); }
  function rvgPill(s) {
    if (!s || s.error) return ['warn', 'Status unavailable'];
    if (s.sandbox) return ['off', 'Sandbox (not synced)'];
    if (!s.installed) return ['warn', 'git not installed'];
    if (!s.repo) return ['off', 'Not set up'];
    if (!s.remote) return ['off', 'Not connected'];
    if (rvGit.failing) return ['warn', 'Last sync failed'];
    if (!s.upstream) return ['warn', 'Not synced yet'];
    if (s.changes || s.ahead) return ['warn', (s.changes || s.ahead) + ' change' + ((s.changes || s.ahead) === 1 ? '' : 's') + ' to sync'];
    return ['ok', 'Connected'];
  }
  function rvGitRender() {
    const root = $('rv-git'); if (!root) return;
    const s = rvGit.state || {}, done = rvgDone(s), cur = rvgCurrent(s);
    const step = rvGit.step == null ? cur : rvGit.step;
    const [pk, pl] = rvgPill(s);
    let html = '<div class="rvg-head"><div class="rvg-title"><span class="rvg-logo">' + (typeof RV_LOGO_SVG === 'string' ? RV_LOGO_SVG : '') + '</span><div><div class="rvg-crumb">Rust Vault <span>/</span> <b>GitHub sync</b></div>' +
      '<div class="rvg-sub">Keep this vault in a GitHub repository: every change in its history, your notes on every device.</div></div></div>' +
      '<div class="rvg-head-r"><span class="rvg-pill ' + pk + '"><i></i>' + pl + '</span>' +
      (s.remote ? '<button type="button" class="rvg-btn primary" data-g="sync"' + (rvGit.busy ? ' disabled' : '') + '><span class="material-symbols-outlined">sync</span>' + (rvGit.busy ? 'Syncing…' : 'Sync now') + '</button>' : '') + '</div></div>';
    html += '<div class="rvg-steps">' + RVG_STEPS.map(([t, d], i) => '<button type="button" class="rvg-step' + (i === step ? ' on' : '') + (done[i] ? ' done' : '') + '" data-step="' + i + '"><span class="rvg-num">' + (done[i] && i !== step ? '<span class="material-symbols-outlined">check</span>' : i + 1) + '</span><span><b>' + t + '</b><small>' + d + '</small></span></button>').join('') + '</div>';
    html += '<div class="rvg-body"><section class="rvg-card">' + rvgPanel(step, s) + '</section>' +
      '<aside class="rvg-card rvg-why"><h4>Why GitHub for Rust Vault?</h4><ul>' +
      '<li>Full history: every sync is a commit you can look back at or restore.</li>' +
      '<li>Read and edit your notes on github.com, or open the same repository on another computer.</li>' +
      '<li>Plain Markdown files: no lock-in, nothing converted.</li>' +
      '<li>Private repositories keep your notes to yourself.</li></ul>' +
      '<h4>How sign-in works</h4><p>Rust Vault runs git on this computer and uses the GitHub sign-in git already has: an SSH key added to your GitHub account, or HTTPS credentials saved by <code>gh auth login</code> (GitHub CLI) or Git Credential Manager. It never asks for or stores a password or token.</p></aside></div>';
    root.innerHTML = html;
  }
  function rvgPanel(step, s) {
    const head = (n, t, d) => '<div class="rvg-kicker">Step ' + (n + 1) + ' · ' + RVG_STEPS[n][0] + '</div><h3>' + t + '</h3><p class="rvg-desc">' + d + '</p>';
    if (s.error) return '<h3>Couldn\'t read the sync status</h3><p class="rvg-desc">' + rvgEsc(s.error) + '</p>';
    if (s.sandbox) return '<h3>The sandbox isn\'t synced</h3><p class="rvg-desc">The sandbox is a throwaway vault that is deleted when you leave it. Switch back to your vault to set up GitHub sync.</p>';
    const out = rvGit.log ? '<pre class="rvg-log' + (rvGit.logErr ? ' err' : '') + '">' + rvgEsc(rvGit.log) + '</pre>' : '';
    if (step === 0) {
      if (!s.installed) return head(0, 'Install git first', 'GitHub sync uses git, which isn\'t installed on this computer. On a Mac, open Terminal and run <code>xcode-select --install</code>, then come back here.');
      if (s.repo) return head(0, 'This vault is a git repository', 'On branch <b>' + rvgEsc(s.branch) + '</b>. Commits are signed as <b>' + rvgEsc(s.user_name) + '</b> &lt;' + rvgEsc(s.user_email) + '&gt;.') + '<div class="rvg-actions"><button type="button" class="rvg-btn" data-step="1">Next: GitHub repository</button></div>' + out;
      return head(0, 'Turn this vault into a git repository', 'Rust Vault creates the repository in your vault folder with a first commit. Deleted notes (.trash) and local snapshots stay out of it.') +
        '<label class="rvg-field"><span>Name for commits</span><input id="rvg-name" type="text" autocomplete="name" value="' + rvgEsc(s.user_name) + '" placeholder="Your name"></label>' +
        '<label class="rvg-field"><span>Email for commits</span><input id="rvg-email" type="email" autocomplete="email" value="' + rvgEsc(s.user_email) + '" placeholder="The email on your GitHub account"></label>' +
        '<div class="rvg-actions"><button type="button" class="rvg-btn primary" data-g="setup"' + (rvGit.busy ? ' disabled' : '') + '>Create repository</button></div>' + out;
    }
    if (step === 1) {
      if (!s.repo) return head(1, 'Set up this computer first', 'Step 1 makes the vault a git repository.') + '<div class="rvg-actions"><button type="button" class="rvg-btn" data-step="0">Go to step 1</button></div>';
      if (s.remote && !rvGit.changingRemote) return head(1, 'Linked to a repository', '<code>' + rvgEsc(s.remote) + '</code>') +
        '<div class="rvg-actions">' + (s.web ? '<a class="rvg-btn" href="' + rvgEsc(s.web) + '" target="_blank" rel="noopener"><span class="material-symbols-outlined">open_in_new</span>View on GitHub</a>' : '') +
        '<button type="button" class="rvg-btn" data-g="change">Change</button><button type="button" class="rvg-btn danger" data-g="unlink">Unlink</button><button type="button" class="rvg-btn primary" data-step="2">Next: schedule</button></div>' + out;
      return head(1, 'Link a GitHub repository', 'Create an empty repository on GitHub (no README, license or .gitignore; Private is a good choice for notes), then paste its address here. A repository that already holds this vault works too.') +
        '<div class="rvg-actions"><a class="rvg-btn" href="https://github.com/new" target="_blank" rel="noopener"><span class="material-symbols-outlined">add</span>Create a repository on GitHub</a></div>' +
        '<label class="rvg-field"><span>Repository address</span><input id="rvg-url" type="text" spellcheck="false" value="' + rvgEsc(rvGit.changingRemote ? s.remote : '') + '" placeholder="git@github.com:you/notes.git or https://github.com/you/notes.git"></label>' +
        '<p class="rvg-hint">Use the SSH address if you have an SSH key on GitHub; otherwise the HTTPS one.</p>' +
        '<div class="rvg-actions"><button type="button" class="rvg-btn primary" data-g="remote"' + (rvGit.busy ? ' disabled' : '') + '>Link repository</button>' + (rvGit.changingRemote ? '<button type="button" class="rvg-btn" data-g="cancel-change">Cancel</button>' : '') + '</div>' + out;
    }
    if (step === 2) {
      const m = s.auto_minutes || 0;
      return head(2, 'When to sync', 'Rust Vault commits your changes, takes any changes from GitHub, then pushes. It syncs while it\'s open; you can always press Sync now.') +
        '<div class="rvg-choices">' + [[0, 'Only when I press Sync now'], [5, 'Every 5 minutes'], [15, 'Every 15 minutes'], [30, 'Every 30 minutes'], [60, 'Every hour']].map(([v, l]) =>
          '<label class="rvg-choice' + (v === m ? ' on' : '') + '"><input type="radio" name="rvg-auto" value="' + v + '"' + (v === m ? ' checked' : '') + '><span>' + l + '</span></label>').join('') + '</div>' +
        '<div class="rvg-actions"><button type="button" class="rvg-btn primary" data-g="schedule">Save and continue</button></div>';
    }
    if (step === 3) {
      if (!s.remote) return head(3, 'Link a repository first', 'Step 2 links this vault to a GitHub repository.') + '<div class="rvg-actions"><button type="button" class="rvg-btn" data-step="1">Go to step 2</button></div>';
      return head(3, s.upstream ? 'Synced' : 'Send your vault to GitHub', s.upstream ? 'This vault is on GitHub. Each sync commits your changes, takes changes from GitHub, then pushes.' : 'The first sync commits your notes and pushes them to <code>' + rvgEsc(s.remote) + '</code>.') +
        '<div class="rvg-actions"><button type="button" class="rvg-btn primary" data-g="sync"' + (rvGit.busy ? ' disabled' : '') + '><span class="material-symbols-outlined">cloud_upload</span>' + (rvGit.busy ? 'Syncing…' : s.upstream ? 'Sync now' : 'Commit and push') + '</button>' + (s.upstream ? '<button type="button" class="rvg-btn" data-step="4">See status</button>' : '') + '</div>' + out + rvgAuthHint();
    }
    // step 4: live
    if (!s.upstream) return head(4, 'Not on GitHub yet', 'Run the first sync to send your vault to GitHub.') + '<div class="rvg-actions"><button type="button" class="rvg-btn" data-step="3">Go to step 4</button></div>';
    const facts = [['Branch', rvgEsc(s.branch) + ' → ' + rvgEsc(s.upstream)], ['Repository', s.web ? '<a href="' + rvgEsc(s.web) + '" target="_blank" rel="noopener">' + rvgEsc(s.web.replace('https://', '')) + '</a>' : '<code>' + rvgEsc(s.remote) + '</code>'],
      ['Waiting to sync', (s.changes ? s.changes + ' changed file' + (s.changes === 1 ? '' : 's') : 'no changes') + (s.ahead ? ', ' + s.ahead + ' commit' + (s.ahead === 1 ? '' : 's') + ' to push' : '')],
      ['Automatic sync', s.auto_minutes ? 'every ' + (s.auto_minutes === 60 ? 'hour' : s.auto_minutes + ' minutes') : 'off']];
    return head(4, 'Your vault on GitHub', 'Changes made on github.com or another computer come in on the next sync.') +
      '<dl class="rvg-facts">' + facts.map(([k, v]) => '<dt>' + k + '</dt><dd>' + v + '</dd>').join('') + '</dl>' +
      '<div class="rvg-kicker">Recent commits</div><ul class="rvg-commits">' + (s.commits || []).map(c => '<li><code>' + rvgEsc(c.hash) + '</code><span>' + rvgEsc(c.message) + '</span><small>' + rvgEsc(c.when) + '</small></li>').join('') + '</ul>' +
      '<div class="rvg-actions">' + (s.web ? '<a class="rvg-btn" href="' + rvgEsc(s.web) + '/commits" target="_blank" rel="noopener"><span class="material-symbols-outlined">history</span>All commits on GitHub</a>' : '') + '</div>' + out + rvgAuthHint();
  }
  function rvgAuthHint() {
    if (!rvGit.logErr || !/permission denied|authentication|could not read username|publickey|403|terminal prompts disabled/i.test(rvGit.log)) return '';
    return '<div class="rvg-help"><b>GitHub didn\'t accept the sign-in.</b> Set up git\'s access to GitHub once, then sync again: run <code>gh auth login</code> (GitHub CLI) and choose to authenticate git, or add an SSH key to your GitHub account and use the <code>git@github.com:</code> address.</div>';
  }
  async function rvgPost(url) {
    rvGit.busy = true; rvGit.log = ''; rvGit.logErr = false; rvGitRender();
    try { const r = await rvJson(url, { method: 'POST' }); rvGit.log = r.message || 'Done.'; rvGit.logErr = false; return true; }
    catch (e) { rvGit.log = e.message; rvGit.logErr = true; return false; }
    finally { rvGit.busy = false; await rvGitLoad(); if (typeof rvSyncRefresh === 'function') rvSyncRefresh(); }
  }
  async function rvGitSyncNow(quiet) {
    if (rvGit.busy) return;
    const ok = await rvgPost('/api/git/sync');
    rvGit.failing = !ok;
    if (!quiet || !ok) rvToast(ok ? 'Synced with GitHub' : 'Sync failed: ' + rvGit.log.split('\n')[0], !ok);
    if (ok) { try { await loadFiles(); } catch (_) {} }
    rvGitRender();
    return ok;
  }
  function rvGitTimerSet() {
    const m = rvGit.state && rvGit.state.remote && rvGit.state.upstream ? (rvGit.state.auto_minutes || 0) : 0;
    if (rvGit.timerMins === m) return;
    clearInterval(rvGit.timer); rvGit.timer = null; rvGit.timerMins = m;
    if (m) rvGit.timer = setInterval(() => { if (!document.hidden) rvGitSyncNow(true); }, m * 60000);
  }
  document.addEventListener('click', async e => {
    const root = $('rv-git'); if (!root || !root.contains(e.target)) return;
    const st = e.target.closest('[data-step]'); if (st) { rvGit.step = +st.dataset.step; rvGit.log = ''; rvGitRender(); return; }
    const b = e.target.closest('[data-g]'); if (!b || b.disabled) return;
    const g = b.dataset.g, s = rvGit.state || {};
    if (g === 'setup') { if (await rvgPost('/api/git/setup?name=' + encodeURIComponent($('rvg-name').value) + '&email=' + encodeURIComponent($('rvg-email').value))) { rvGit.step = 1; rvGitRender(); } }
    else if (g === 'remote') { if (await rvgPost('/api/git/remote?url=' + encodeURIComponent($('rvg-url').value.trim()))) { rvGit.changingRemote = false; rvGit.step = 2; rvGitRender(); } }
    else if (g === 'change') { rvGit.changingRemote = true; rvGitRender(); }
    else if (g === 'cancel-change') { rvGit.changingRemote = false; rvGitRender(); }
    else if (g === 'unlink') { if (await rvConfirm('Unlink ' + (s.web || s.remote) + '?', 'Your notes and their history stay on this computer and on GitHub; they just stop syncing.', 'Unlink')) await rvgPost('/api/git/unlink'); }
    else if (g === 'schedule') {
      const v = (root.querySelector('input[name="rvg-auto"]:checked') || {}).value || '0';
      rvGit.scheduleSeen = true;
      if (await rvgPost('/api/git/settings?auto_minutes=' + v)) { rvGit.step = s.upstream ? 4 : 3; rvGitRender(); }
    }
    else if (g === 'sync') { const ok = await rvGitSyncNow(false); if (ok && rvGit.step === 3) { rvGit.step = 4; rvGitRender(); } }
  });
  document.addEventListener('change', e => {
    if (e.target && e.target.name === 'rvg-auto') document.querySelectorAll('#rv-git .rvg-choice').forEach(l => l.classList.toggle('on', l.querySelector('input').checked));
  });
  var _rvgSwitch = switchDesktopView;
  switchDesktopView = function (view) {
    const r = _rvgSwitch(view);
    if (view === 'sync') { rvGit.step = null; rvGit.log = ''; rvGitLoad(); }
    return r;
  };
  window.switchDesktopView = switchDesktopView;
  cmdCommands.push({ id: 'git-sync-now', label: 'Sync with GitHub now', icon: 'cloud_sync', hotkey: '', action: () => rvGitSyncNow(false) });
  cmdCommands.push({ id: 'git-sync-open', label: 'Open GitHub sync', icon: 'sync', hotkey: '', action: () => switchDesktopView('sync') });
  rvGitLoad();

  // ================= CORE PLUGINS: Unique note creator, Footnotes view, Page preview, Web viewer,
  // Slides, Workspaces, Audio recorder, Format converter =================
  // The parsing and file work happens in Rust (src/footnotes.rs, slides.rs, convert.rs,
  // workspaces.rs, unique.rs); this part is the page's side of each plugin.
  (function rvCorePluginStyles() {
    const st = document.createElement('style'); st.id = 'rv-core-plugin-css';
    st.textContent = [
      // Page preview
      '.rv-pp{position:fixed;z-index:85;width:440px;max-width:calc(100vw - 16px);max-height:360px;display:flex;flex-direction:column;border-radius:10px;background:var(--rv-bg1,#fff);color:var(--rv-text,#222);border:1px solid var(--rv-line,#ddd);box-shadow:0 12px 32px rgba(0,0,0,.22);overflow:hidden;font-size:14px;line-height:1.55}',
      '.rv-pp-head{display:flex;align-items:center;gap:8px;padding:7px 10px;border-bottom:1px solid var(--rv-line,#ddd);background:var(--rv-bg2,#f6f6f6);font-size:12px;color:var(--rv-muted,#666)}',
      '.rv-pp-title{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-weight:600;color:var(--rv-text,#222);cursor:pointer}',
      '.rv-pp-title:hover{color:var(--rv-link,#9e1c28)}',
      '.rv-pp-body{overflow:auto;padding:10px 16px 14px}',
      '.rv-pp-body img{max-width:100%}.rv-pp-body h1{font-size:1.35em;margin:.2em 0 .4em}.rv-pp-body h2{font-size:1.15em;margin:.8em 0 .3em}.rv-pp-body p{margin:.45em 0}.rv-pp-body ul,.rv-pp-body ol{padding-left:1.4em;margin:.4em 0}.rv-pp-body pre{overflow:auto;padding:8px;border-radius:6px;background:var(--rv-bg2,#f6f6f6)}',
      '.rv-pp-body a,.rv-pp-body .rv-ilink{color:var(--rv-link,#9e1c28);cursor:pointer}',
      '.rv-pp-empty{color:var(--rv-muted,#666);font-style:italic}',
      // Footnotes view
      '.rv-fn-list{list-style:none;margin:0;padding:2px 0;display:flex;flex-direction:column;gap:2px}',
      '.rv-fn{display:flex;gap:8px;padding:6px 8px;border-radius:6px;cursor:pointer}',
      '.rv-fn:hover{background:var(--rv-hover,rgba(0,0,0,.05))}',
      '.rv-fn-num{flex:none;min-width:20px;height:20px;padding:0 5px;border-radius:10px;background:var(--rv-active,rgba(0,0,0,.07));color:var(--rv-link,#9e1c28);font-size:11px;font-weight:600;display:flex;align-items:center;justify-content:center}',
      '.rv-fn-main{min-width:0;flex:1}',
      '.rv-fn-text{font-size:13px;color:var(--rv-text,#222);overflow-wrap:anywhere}',
      '.rv-fn.missing .rv-fn-text{color:var(--rv-faint,#999);font-style:italic}',
      '.rv-fn-meta{margin-top:3px;display:flex;flex-wrap:wrap;gap:4px;font-size:11px;color:var(--rv-muted,#666)}',
      '.rv-fn-ref{padding:0 6px;border-radius:8px;border:1px solid var(--rv-line,#ddd);background:transparent;color:inherit;font-size:11px;cursor:pointer}',
      '.rv-fn-ref:hover{color:var(--rv-link,#9e1c28);border-color:currentColor}',
      '.rv-fn-empty{padding:8px;font-size:13px;color:var(--rv-muted,#666)}',
      '.rv-fn-empty button{margin-top:8px;padding:3px 10px;border-radius:6px;border:1px solid var(--rv-line,#ddd);color:var(--rv-text,#222)}',
      // Web viewer
      '.rvw{display:flex;flex-direction:column;background:var(--rv-bg1,#fff);color:var(--rv-text,#222)}',
      '.rvw-bar{display:flex;align-items:center;gap:4px;padding:6px 8px;border-bottom:1px solid var(--rv-line,#ddd)}',
      '.rvw-bar button{width:28px;height:28px;display:flex;align-items:center;justify-content:center;border-radius:6px;color:var(--rv-muted,#666)}',
      '.rvw-bar button:hover:not(:disabled){background:var(--rv-hover,rgba(0,0,0,.05));color:var(--rv-text,#222)}',
      '.rvw-bar button:disabled{opacity:.35}',
      '.rvw-bar .material-symbols-outlined{font-size:18px}',
      '.rvw-form{flex:1;display:flex}',
      '.rvw-url{flex:1;min-width:0;height:28px;padding:0 10px;border-radius:14px;border:1px solid var(--rv-line,#ddd);background:var(--rv-bg2,#f6f6f6);color:var(--rv-text,#222);font-size:13px;outline:none}',
      '.rvw-url:focus{border-color:var(--rv-accent,#7b0015)}',
      '.rvw-note{padding:5px 12px;font-size:12px;line-height:1.5;color:var(--rv-muted,#666);border-bottom:1px solid var(--rv-line,#ddd)}',
      '.rvw-note button{display:inline;padding:0;font-size:inherit;color:var(--rv-link,#9e1c28);text-decoration:underline}',
      '.rvw-frames{flex:1;position:relative;min-height:0}',
      '.rvw-frame{position:absolute;inset:0;width:100%;height:100%;border:0;background:#fff}',
      '.rvw-empty{position:absolute;inset:0;display:flex;align-items:center;justify-content:center;flex-direction:column;gap:6px;color:var(--rv-muted,#666);font-size:14px}',
      '.rvw-empty .material-symbols-outlined{font-size:40px;opacity:.5}',
      // Slides
      '.rv-slides{position:fixed;inset:0;z-index:95;background:var(--rv-bg1,#fff);color:var(--rv-text,#222);display:flex;flex-direction:column;outline:none}',
      '.rv-slide-stage{flex:1;min-height:0;display:flex;align-items:center;justify-content:center;padding:5vh 7vw;overflow:auto}',
      '.rv-slide{width:100%;max-width:1100px;font-size:clamp(18px,2.3vw,34px);line-height:1.45}',
      '.rv-slide h1{font-size:2em;margin:0 0 .4em;line-height:1.15}.rv-slide h2{font-size:1.5em;margin:0 0 .4em}.rv-slide h3{font-size:1.2em}',
      '.rv-slide p{margin:.5em 0}.rv-slide ul,.rv-slide ol{padding-left:1.3em;margin:.4em 0}.rv-slide li{margin:.2em 0}.rv-slide ul{list-style:disc}.rv-slide ol{list-style:decimal}',
      '.rv-slide img{max-width:100%;max-height:60vh}.rv-slide pre{font-size:.6em;padding:.8em 1em;border-radius:8px;background:var(--rv-bg2,#f6f6f6);overflow:auto}',
      '.rv-slide code{font-family:var(--rv-f-mono,ui-monospace,monospace)}',
      '.rv-slide table{border-collapse:collapse;font-size:.8em}.rv-slide th,.rv-slide td{border:1px solid var(--rv-line,#ddd);padding:.3em .7em}',
      '.rv-slide blockquote{border-left:4px solid var(--rv-accent,#7b0015);padding-left:.8em;color:var(--rv-muted,#666)}',
      '.rv-slide a,.rv-slide .rv-ilink{color:var(--rv-link,#9e1c28)}',
      '.rv-slides-bar{display:flex;align-items:center;justify-content:center;gap:10px;padding:8px;color:var(--rv-muted,#666);font-size:13px;opacity:.35;transition:opacity .2s}',
      '.rv-slides:hover .rv-slides-bar,.rv-slides-bar:focus-within{opacity:1}',
      '.rv-slides-bar button{width:32px;height:32px;display:flex;align-items:center;justify-content:center;border-radius:6px}',
      '.rv-slides-bar button:hover{background:var(--rv-hover,rgba(0,0,0,.05));color:var(--rv-text,#222)}',
      '.rv-slides-count{min-width:64px;text-align:center;font-variant-numeric:tabular-nums}',
      // Audio recorder
      '.rv-rec{position:fixed;right:18px;bottom:40px;z-index:84;display:flex;align-items:center;gap:10px;padding:7px 8px 7px 14px;border-radius:20px;background:var(--rv-bg1,#fff);color:var(--rv-text,#222);border:1px solid var(--rv-line,#ddd);box-shadow:0 8px 22px rgba(0,0,0,.18);font-size:13px;font-variant-numeric:tabular-nums}',
      '.rv-rec-dot{width:10px;height:10px;border-radius:50%;background:#d92d3a;animation:rvRecPulse 1.2s ease-in-out infinite}',
      '@keyframes rvRecPulse{50%{opacity:.25}}',
      '.rv-rec button{display:flex;align-items:center;gap:4px;padding:3px 10px;border-radius:14px;background:#7B0015;color:#fff;font-size:12px}',
      '.rv-rec button .material-symbols-outlined{font-size:15px}',
      // Workspaces and Format converter dialogs
      '.rv-ws-list,.rv-fc-rules{display:flex;flex-direction:column;gap:2px;max-height:300px;overflow:auto;margin:2px 0 12px}',
      '.rv-ws-row{display:flex;align-items:center;gap:6px;padding:5px 8px;border-radius:6px}',
      '.rv-ws-row:hover{background:rgba(127,127,127,.12)}',
      '.rv-ws-name{flex:1;min-width:0;text-align:left;font-size:14px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}',
      '.rv-ws-row.active .rv-ws-name{font-weight:600}',
      '.rv-ws-tag{font-size:11px;padding:0 6px;border-radius:8px;background:rgba(123,0,21,.12);color:#9e1c28}',
      '.rv-ws-row button.rv-ws-act{width:26px;height:26px;display:flex;align-items:center;justify-content:center;border-radius:5px;opacity:.65}',
      '.rv-ws-row button.rv-ws-act:hover{opacity:1;background:rgba(127,127,127,.16)}',
      '.rv-ws-row .material-symbols-outlined{font-size:17px}',
      '.rv-ws-save{display:flex;gap:8px}',
      '.rv-ws-save input,.rv-fc-scope{flex:1;min-width:0;padding:5px 9px;border-radius:6px;border:1px solid rgba(127,127,127,.35);background:transparent;color:inherit;font-size:14px}',
      '.rv-dlg-btn{padding:5px 14px;border-radius:6px;font-size:13px;border:1px solid rgba(127,127,127,.35)}',
      '.rv-dlg-btn.primary{background:#7B0015;border-color:#7B0015;color:#fff}',
      '.rv-dlg-btn:disabled{opacity:.45}',
      '.rv-dlg-note{font-size:12px;opacity:.7;margin:0 0 10px}',
      '.rv-dlg-row{display:flex;justify-content:flex-end;gap:8px;margin-top:12px;align-items:center}',
      '.rv-fc-rule{display:flex;gap:9px;align-items:flex-start;padding:5px 6px;border-radius:6px;cursor:pointer;font-size:14px}',
      '.rv-fc-rule:hover{background:rgba(127,127,127,.12)}',
      '.rv-fc-rule input{margin-top:4px}',
      '.rv-fc-ex{display:block;font-size:12px;opacity:.65;font-family:var(--rv-f-mono,ui-monospace,monospace)}',
      '.rv-fc-out{font-size:13px;max-height:180px;overflow:auto;margin-top:8px}',
      '.rv-fc-out li{display:flex;justify-content:space-between;gap:10px;padding:2px 0}',
    ].join('\n');
    document.head.appendChild(st);
  })();
  var rvCoreHost = () => document.querySelector('.rv-classic') || document.body;
  var rvPluginOff = (id, name) => { if (rvPluginOn(id)) return false; rvToast(name + ' is turned off in Settings → Core plugins.', true); return true; };
  Object.assign(RVS_DEFAULTS, { uniqueFormat: 'YYYYMMDDHHmm', uniqueFolder: '', uniqueTemplate: '', webOpenLinks: false, recFolder: '' });
  ['uniqueFormat', 'uniqueFolder', 'uniqueTemplate', 'webOpenLinks', 'recFolder'].forEach(k => { if (rvSettings[k] === undefined) rvSettings[k] = RVS_DEFAULTS[k]; });
  function rvLocalIso(d) {
    const p = n => String(n).padStart(2, '0');
    return d.getFullYear() + '-' + p(d.getMonth() + 1) + '-' + p(d.getDate()) + 'T' + p(d.getHours()) + ':' + p(d.getMinutes()) + ':' + p(d.getSeconds());
  }
  function rvDialog(title) {
    const wrap = rvModalShell(title);
    const body = wrap.querySelector('.rv-modal-body');
    const close = () => { wrap.remove(); document.removeEventListener('keydown', onKey, true); };
    // Escape closes this dialog only when no other dialog (a confirm or prompt) is open above it.
    const onKey = e => {
      if (e.key !== 'Escape' || !document.body.contains(wrap)) return;
      const open = [...document.querySelectorAll('body > .fixed.inset-0')];
      if (open[open.length - 1] !== wrap) return;
      e.stopPropagation(); close();
    };
    document.addEventListener('keydown', onKey, true);
    wrap.addEventListener('click', e => { if (e.target === wrap) close(); });
    return { wrap, body, close };
  }

  // ---------- Unique note creator ----------
  async function rvNewUniqueNote() {
    if (rvPluginOff('unique-note', 'Unique note creator')) return null;
    const folder = (rvSettings.uniqueFolder || '').trim().replace(/^\/+|\/+$/g, '');
    let url = '/api/unique-note?t=' + encodeURIComponent(rvLocalIso(new Date())) + '&format=' + encodeURIComponent(rvSettings.uniqueFormat || 'YYYYMMDDHHmm');
    if (folder) url += '&folder=' + encodeURIComponent(folder);
    let path;
    try { path = (await rvJson(url, { method: 'POST', body: '' })).path; }
    catch (e) { rvToast('Could not create the note: ' + e.message, true); return null; }
    const tpl = (rvSettings.uniqueTemplate || '').trim().replace(/\.md$/, '');
    if (tpl) {
      try {
        const t = await rvJson('/api/template?name=' + encodeURIComponent(tpl) + rvTplFolderQ('&') + '&title=' + encodeURIComponent(baseName(path)));
        await fetch('/api/file?path=' + encodeURIComponent(path), { method: 'PUT', body: t.content || '' });
      } catch (e) { rvToast('Template “' + tpl + '” was not found; the note was created empty.', true); }
    }
    await loadFiles();
    await openFile(path);
    return path;
  }
  cmdCommands.push({ id: 'unique-note', label: 'Create new unique note', icon: 'schedule', hotkey: '', action: rvNewUniqueNote });

  // ---------- Footnotes view ----------
  function rvJumpToLine(line) {
    const ta = ed(); if (!ta || !currentFile) return;
    const cur = document.querySelector('.view-mode-btn[aria-pressed="true"]');
    if (cur && cur.dataset.viewMode === 'preview') { const b = document.querySelector('[data-view-mode="editor"]'); if (b) b.click(); }
    const lines = ta.value.split('\n');
    let pos = 0;
    for (let i = 0; i < line && i < lines.length; i++) pos += lines[i].length + 1;
    ta.setSelectionRange(pos, pos);
    if (typeof rvLive !== 'undefined' && rvLive && rvLive.focus) rvLive.focus(); else ta.focus();
  }
  (function addFootnotesTab() {
    const tabsEl = $('rv-right-tabs'); if (!tabsEl || tabsEl.querySelector('[data-right-panel="footnotes"]')) return;
    const b = rvIconBtn('superscript', 'Footnotes', () => { activeRightPanel = 'footnotes'; updateRightPanel('footnotes'); rvRightMark(); });
    b.classList.add('right-panel-btn'); b.dataset.rightPanel = 'footnotes';
    const outline = tabsEl.querySelector('[data-right-panel="outline"]');
    if (outline) outline.after(b); else tabsEl.appendChild(b);
  })();
  var rvFnTimer = 0;
  var _rvFnPanel = updateRightPanel;
  updateRightPanel = async function (panel) {
    if (panel !== 'footnotes') return _rvFnPanel.apply(this, arguments);
    const body = $('right-panel-body'); if (!body) return;
    if ($('right-panel-title')) $('right-panel-title').textContent = 'Footnotes';
    if (!currentFile) { body.innerHTML = emptyMsg('No file open.'); return; }
    let list = [];
    try { list = await rvJson('/api/footnotes', { method: 'POST', body: ed() ? ed().value : '' }); } catch (_) {}
    if (activeRightPanel !== 'footnotes') return;
    if (!list.length) {
      body.innerHTML = '<div class="rv-fn-empty">No footnotes in this note.<br><button type="button" data-fn-add>Insert footnote</button></div>';
      body.querySelector('[data-fn-add]').onclick = () => { insertFootnote(); };
      return;
    }
    body.innerHTML = '<ol class="rv-fn-list">' + list.map((f, i) => {
      const at = f.def_line != null ? f.def_line : (f.refs[0] || 0);
      const refs = f.inline ? '' : (f.refs.length ? f.refs.map((l, j) => '<button type="button" class="rv-fn-ref" data-fn-line="' + l + '" title="Go to reference on line ' + (l + 1) + '">↩ ' + (f.refs.length > 1 ? String.fromCharCode(97 + Math.min(j, 25)) : 'ref') + '</button>').join('') : '<span>not referenced</span>');
      return '<li class="rv-fn' + (f.def_line == null ? ' missing' : '') + '" data-fn-line="' + at + '" title="Go to line ' + (at + 1) + '">' +
        '<span class="rv-fn-num">' + (i + 1) + '</span><div class="rv-fn-main"><div class="rv-fn-text">' + (f.text ? esc(f.text) : 'No definition') + '</div>' +
        '<div class="rv-fn-meta"><span>' + (f.inline ? 'inline' : '[^' + esc(f.id) + ']') + '</span>' + refs + '</div></div></li>';
    }).join('') + '</ol>';
    body.querySelectorAll('[data-fn-line]').forEach(el => el.addEventListener('click', e => { e.stopPropagation(); rvJumpToLine(+el.dataset.fnLine); }));
  };
  if (ed()) ed().addEventListener('input', () => {
    if (activeRightPanel !== 'footnotes') return;
    clearTimeout(rvFnTimer); rvFnTimer = setTimeout(() => updateRightPanel('footnotes'), 350);
  });

  // ---------- Page preview ----------
  var rvPP = { el: null, anchor: null, info: null, showT: 0, hideT: 0, seq: 0 };
  function rvPPSource(a) {
    if (a.closest('.cm-editor, .rvc-body')) return 'editor';
    if (a.closest('#right-panel-body')) return 'backlinks';
    return 'preview';
  }
  function rvPPFind(el) {
    if (!el || !el.closest) return null;
    let a;
    if ((a = el.closest('.cm-rv-wikilink'))) {
      const t = (a.dataset.target || a.title || a.textContent || '').split('|')[0];
      const [name, section] = t.split('#');
      return { a, src: rvPPSource(a), path: rvResolveLink(name), section: section || '' };
    }
    if ((a = el.closest('.cm-rv-link[data-url]'))) {
      const u = a.dataset.url; if (/^[a-z][\w+.-]*:/i.test(u)) return null;
      let d = u; try { d = decodeURIComponent(u); } catch (_) {}
      return { a, src: 'editor', path: rvResolveLink(d.replace(/#.*$/, '').replace(/\.md$/, '')), section: (d.split('#')[1] || '') };
    }
    if ((a = el.closest('.rv-ilink[data-link]'))) return { a, src: rvPPSource(a), path: a.dataset.path || rvResolveLink(a.dataset.link), section: '' };
    if ((a = el.closest('#preview-content a[href], #m-preview a[href], .rv-pp a[href], .rv-slide a[href]'))) {
      const href = a.getAttribute('href') || '';
      if (/^[a-z][\w+.-]*:/i.test(href) || href.startsWith('#')) return null;
      let d = href; try { d = decodeURIComponent(href); } catch (_) {}
      return { a, src: 'preview', path: rvResolveLink(d.replace(/#.*$/, '').replace(/\.md$/, '')), section: (d.split('#')[1] || '') };
    }
    if ((a = el.closest('[data-bl]'))) return { a, src: 'backlinks', path: a.dataset.bl, section: '' };
    if ((a = el.closest('#rv-left-search [data-open], #right-search-results [data-sr]'))) return { a, src: 'search', path: a.dataset.open || a.dataset.sr, section: '' };
    if ((a = el.closest('#right-panel-body [data-open]'))) return { a, src: 'backlinks', path: a.dataset.open, section: '' };
    if ((a = el.closest('#tab-list > [data-tab-id]'))) {
      const t = tabs.find(x => x.id === a.dataset.tabId);
      return t && t.type === 'workspace' && t.file ? { a, src: 'tabs', path: t.file, section: '' } : null;
    }
    return null;
  }
  async function rvPPHtml(path, section) {
    if (section && !section.startsWith('^')) {
      const r = await rvEmbedHtml(path.replace(/\.md$/, ''), section, 1);
      if (r != null) return r;
    }
    let html = '';
    try { html = (await rvJson('/api/preview?path=' + encodeURIComponent(path))).html || ''; }
    catch (e) { return '<p class="rv-pp-empty">' + esc(e.message) + '</p>'; }
    const tmp = document.createElement('div'); tmp.innerHTML = html;
    tmp.querySelectorAll('script,iframe,style,object,embed').forEach(x => x.remove());
    tmp.querySelectorAll('img[src]').forEach(img => {
      const s = img.getAttribute('src'); if (/^(https?:|data:|\/)/i.test(s)) return;
      const r = rvResolveAsset(s, false); if (r) img.setAttribute('src', r);
    });
    rvLinkify(tmp);
    tmp.innerHTML = tmp.innerHTML.replace(/!\[\[([^\]#|]+?)(?:#([^\]|]*))?(?:\|[^\]]*)?\]\]/g, (m, t, sec) => '<div class="rv-embed" data-embed-target="' + esc(t) + '" data-embed-section="' + esc(sec || '') + '"></div>');
    await rvFillEmbeds(tmp, 1);
    return tmp.innerHTML.trim() ? tmp.innerHTML : '<p class="rv-pp-empty">Empty note</p>';
  }
  function rvPPHide() {
    clearTimeout(rvPP.showT); clearTimeout(rvPP.hideT);
    if (rvPP.el) rvPP.el.remove();
    rvPP.el = null; rvPP.anchor = null; rvPP.info = null; rvPP.seq++;
  }
  async function rvPPShow(info) {
    if (!info || !info.path || !document.body.contains(info.a)) return;
    const seq = ++rvPP.seq;
    if (rvPP.el) rvPP.el.remove();
    const el = h('div', 'rv-pp'); el.setAttribute('role', 'tooltip');
    el.innerHTML = '<div class="rv-pp-head"><span class="material-symbols-outlined" style="font-size:15px">description</span><span class="rv-pp-title"></span>' + (info.section ? '<span>› ' + esc(info.section) + '</span>' : '') + '</div><div class="rv-pp-body"><p class="rv-pp-empty">Loading…</p></div>';
    el.querySelector('.rv-pp-title').textContent = baseName(info.path);
    el.querySelector('.rv-pp-title').title = 'Open ' + info.path;
    el.dataset.path = info.path;
    rvPP.el = el; rvPP.anchor = info.a; rvPP.info = info;
    rvCoreHost().appendChild(el);
    const place = () => {
      const r = info.a.getBoundingClientRect(), W = el.offsetWidth, H = el.offsetHeight;
      let left = Math.min(Math.max(8, r.left), innerWidth - W - 8);
      let top = r.bottom + 6;
      if (top + H > innerHeight - 8 && r.top - H - 6 > 8) top = r.top - H - 6;
      el.style.left = left + 'px'; el.style.top = Math.max(8, top) + 'px';
    };
    place();
    const html = await rvPPHtml(info.path, info.section);
    if (seq !== rvPP.seq) return;
    el.querySelector('.rv-pp-body').innerHTML = html;
    place();
    el.addEventListener('mouseenter', () => clearTimeout(rvPP.hideT));
    el.addEventListener('mouseleave', e => { if (!(e.relatedTarget && rvPP.anchor && rvPP.anchor.contains(e.relatedTarget))) rvPP.hideT = setTimeout(rvPPHide, 300); });
    el.addEventListener('click', e => {
      const a = e.target.closest('.rv-pp-title, .rv-ilink[data-link], [data-path]:not(.rv-pp), a[href]');
      if (!a) return;
      if (a.matches('a[href]') && /^[a-z][\w+.-]*:/i.test(a.getAttribute('href') || '')) return;
      e.preventDefault(); e.stopPropagation();
      const p = a.classList.contains('rv-pp-title') ? info.path : (a.dataset.path || rvResolveLink(a.dataset.link || decodeURIComponent((a.getAttribute('href') || '').replace(/#.*$/, '').replace(/\.md$/, ''))));
      rvPPHide();
      if (p) openFile(p);
    });
  }
  function rvPPWanted(info, e) {
    if (!rvPluginOn('page-preview') || !info || !info.path) return false;
    const srcs = rvSettings.previewSources || {};
    if (srcs[info.src] === false) return false;
    return !rvSettings.previewRequireMod || e.metaKey || e.ctrlKey;
  }
  document.addEventListener('mouseover', e => {
    if (rvPP.el && rvPP.el.contains(e.target) && !rvPPFind(e.target)) { clearTimeout(rvPP.hideT); return; }
    const info = rvPPFind(e.target);
    if (!info) return;
    clearTimeout(rvPP.hideT);
    if (rvPP.anchor === info.a && rvPP.el) return;
    clearTimeout(rvPP.showT);
    rvPP.pending = info;
    if (!rvPPWanted(info, e)) return;
    rvPP.showT = setTimeout(() => rvPPShow(info), 300);
  }, true);
  document.addEventListener('mouseout', e => {
    const info = rvPP.pending;
    if (!info || !info.a.contains(e.target)) return;
    if (e.relatedTarget && (info.a.contains(e.relatedTarget) || (rvPP.el && rvPP.el.contains(e.relatedTarget)))) return;
    clearTimeout(rvPP.showT); rvPP.pending = null;
    if (rvPP.el && rvPP.anchor === info.a) rvPP.hideT = setTimeout(rvPPHide, 300);
  }, true);
  document.addEventListener('keydown', e => {
    if (e.key === 'Escape' && rvPP.el) { rvPPHide(); return; }
    if ((e.key === 'Meta' || e.key === 'Control') && rvPP.pending && !rvPP.el && rvPP.pending.a.matches(':hover')) {
      if (rvPPWanted(rvPP.pending, { metaKey: true })) rvPPShow(rvPP.pending);
    }
  }, true);
  document.addEventListener('mousedown', e => { if (rvPP.el && !rvPP.el.contains(e.target)) rvPPHide(); }, true);
  window.addEventListener('blur', rvPPHide);

  // ---------- Web viewer ----------
  var rvWeb = { frames: new Map() };
  function rvWebNormalize(input) {
    let u = (input || '').trim();
    if (!u) return null;
    // A bare host ("example.com", "localhost:3000/x") gets a scheme; "localhost:3000" must not be
    // mistaken for a scheme called "localhost".
    if (!/\s/.test(u) && /^(localhost|\[[0-9a-f:]+\]|[\w-]+(\.[\w-]+)+)(:\d+)?([\/?#]|$)/i.test(u)) u = (/^(localhost|127\.|\[)/i.test(u) ? 'http://' : 'https://') + u;
    else if (!/^[a-z][\w+.-]*:/i.test(u)) return null;
    let url; try { url = new URL(u); } catch (_) { return null; }
    return /^https?:$/.test(url.protocol) ? url.href : null;
  }
  function rvWebBuild() {
    if ($('web-view')) return $('web-view');
    const wv = h('div', 'rvw flex-1 relative overflow-hidden min-h-0'); wv.id = 'web-view'; wv.hidden = true;
    wv.innerHTML = '<div class="rvw-bar">' +
      '<button type="button" data-w="back" title="Back"><span class="material-symbols-outlined">arrow_back</span></button>' +
      '<button type="button" data-w="fwd" title="Forward"><span class="material-symbols-outlined">arrow_forward</span></button>' +
      '<button type="button" data-w="reload" title="Reload"><span class="material-symbols-outlined">refresh</span></button>' +
      '<form class="rvw-form"><input class="rvw-url" type="text" spellcheck="false" autocomplete="off" placeholder="Enter a web address, like example.com" aria-label="Web address"></form>' +
      '<button type="button" data-w="external" title="Open in your browser"><span class="material-symbols-outlined">open_in_new</span></button></div>' +
      '<div class="rvw-note">Some sites refuse to be shown inside another page. If this one stays blank, <button type="button" data-w="external">open it in your browser</button>.</div>' +
      '<div class="rvw-frames"><div class="rvw-empty"><span class="material-symbols-outlined">language</span><span>Type a web address above to open a page.</span></div></div>';
    const anchor = $('sketch-view') || $('workspace-view');
    anchor.after(wv);
    wv.querySelector('.rvw-form').addEventListener('submit', e => {
      e.preventDefault();
      const t = rvActiveTab(); if (!t || t.type !== 'web') return;
      const u = rvWebNormalize(wv.querySelector('.rvw-url').value);
      if (!u) { rvToast('Enter a web address that starts with http:// or https://', true); return; }
      rvWebGo(t, u, true);
    });
    wv.addEventListener('click', e => {
      const b = e.target.closest('[data-w]'); if (!b) return;
      const t = rvActiveTab(); if (!t || t.type !== 'web') return;
      const w = b.dataset.w;
      if (w === 'back' && t.idx > 0) { t.idx--; rvWebGo(t, t.hist[t.idx], false); }
      else if (w === 'fwd' && t.idx < t.hist.length - 1) { t.idx++; rvWebGo(t, t.hist[t.idx], false); }
      else if (w === 'reload') { const f = rvWeb.frames.get(t.id); if (f && t.url) { f.src = 'about:blank'; setTimeout(() => { f.src = t.url; }, 0); } }
      else if (w === 'external' && t.url) window.open(t.url, '_blank', 'noopener');
    });
    return wv;
  }
  function rvWebGo(t, url, push) {
    if (push) { t.hist = (t.hist || []).slice(0, (t.idx ?? -1) + 1); t.hist.push(url); t.idx = t.hist.length - 1; }
    t.url = url;
    try { const u = new URL(url); t.title = u.host || url; } catch (_) { t.title = url; }
    renderTabs();
    if (rvActiveTab() === t) rvWebShow(t);
  }
  function rvWebShow(t) {
    const wv = rvWebBuild();
    const box = wv.querySelector('.rvw-frames');
    rvWeb.frames.forEach((f, id) => { f.hidden = id !== t.id; });
    box.querySelector('.rvw-empty').hidden = !!t.url;
    wv.querySelector('.rvw-url').value = t.url || '';
    wv.querySelector('[data-w="back"]').disabled = !(t.idx > 0);
    wv.querySelector('[data-w="fwd"]').disabled = !(t.hist && t.idx < t.hist.length - 1);
    wv.querySelector('.rvw-note').hidden = !t.url;
    if (t.url) {
      let f = rvWeb.frames.get(t.id);
      if (!f) {
        f = document.createElement('iframe'); f.className = 'rvw-frame';
        f.setAttribute('sandbox', 'allow-scripts allow-same-origin allow-forms allow-popups allow-popups-to-escape-sandbox allow-downloads');
        f.setAttribute('referrerpolicy', 'no-referrer');
        f.setAttribute('allow', 'fullscreen');
        rvWeb.frames.set(t.id, f); box.appendChild(f);
      }
      if (f.dataset.url !== t.url) { f.dataset.url = t.url; f.src = t.url; }
      f.hidden = false;
    } else setTimeout(() => wv.querySelector('.rvw-url').focus(), 0);
    $('status-view').textContent = 'Web viewer'; $('status-file').textContent = t.url || 'Web viewer';
  }
  function rvOpenWeb(url, newTab) {
    if (rvPluginOff('web-viewer', 'Web viewer')) return null;
    const u = url ? rvWebNormalize(url) : null;
    if (url && !u) { rvToast('Only http:// and https:// pages open in the web viewer.', true); return null; }
    let t;
    const cur = rvActiveTab();
    if (!newTab && cur && cur.type === 'new') t = cur;
    else { tabCounter++; t = { id: 'tab-' + tabCounter }; tabs.push(t); }
    Object.assign(t, { type: 'web', file: null, title: 'New web page', icon: 'language', url: null, hist: [], idx: -1 });
    if (u) { t.hist = [u]; t.idx = 0; t.url = u; try { t.title = new URL(u).host; } catch (_) {} }
    activateTab(t.id);
    return t;
  }
  RV_MAIN_VIEWS.push('web-view');
  var _rvwActivate = activateTab;
  activateTab = function (id) {
    const t = tabs.find(x => x.id === id); if (!t) return;
    if (t.type !== 'web') { const wv = $('web-view'); if (wv) wv.hidden = true; return _rvwActivate.apply(this, arguments); }
    if (typeof skFlush === 'function') skFlush();
    if (['graph', 'canvas', 'publish', 'sync'].includes(currentView)) _rvTvSwitch('workspace');
    activeTabId = id; renderTabs();
    rvWebBuild();
    rvHideMainViews('web-view');
    rvUpdateViewHeader();
    rvWebShow(t);
  };
  var _rvwSwitch = switchDesktopView;
  switchDesktopView = function (view) {
    const r = _rvwSwitch.apply(this, arguments);
    const t = rvActiveTab();
    if (view === 'workspace' && t && t.type === 'web') rvHideMainViews('web-view');
    else if ($('web-view')) $('web-view').hidden = true;
    return r;
  };
  window.switchDesktopView = switchDesktopView;
  var _rvwVh = rvUpdateViewHeader;
  rvUpdateViewHeader = function () {
    const r = _rvwVh.apply(this, arguments);
    const t = rvActiveTab(), title = $('rv-vh-title');
    if (t && t.type === 'web' && title) { title.textContent = t.title || 'Web viewer'; title.dataset.crumb = ''; }
    return r;
  };
  var _rvwClose = closeTab;
  closeTab = function (id) {
    const f = rvWeb.frames.get(id);
    const r = _rvwClose.apply(this, arguments);
    if (f && !tabs.find(x => x.id === id)) { f.remove(); rvWeb.frames.delete(id); }
    return r;
  };
  var _rvwOpen = openFile;
  openFile = async function (path) {
    const t = rvActiveTab();
    if (t && t.type === 'web' && /\.md$/i.test(path || '')) {
      const f = rvWeb.frames.get(t.id); if (f) { f.remove(); rvWeb.frames.delete(t.id); }
      Object.assign(t, { type: 'workspace', file: path, title: baseName(path), icon: 'description', url: null, hist: [], idx: -1 });
      activateTab(t.id);
    }
    return _rvwOpen.apply(this, arguments);
  };
  window._openFile = openFile; window.openFile = openFile;
  var _rvwSplit = rvSplitOpen;
  rvSplitOpen = function (spec) {
    if (spec && spec.url) { rvOpenWeb(spec.url, true); rvToast('Web pages open in the main area'); return; }
    return _rvwSplit.apply(this, arguments);
  };
  // External links open in the web viewer when that is turned on.
  function rvWebWants(url) { return rvPluginOn('web-viewer') && rvSettings.webOpenLinks && /^https?:\/\//i.test(url || ''); }
  document.addEventListener('mousedown', e => {
    if (e.button !== 0) return;
    const a = e.target.closest && e.target.closest('.cm-rv-link[data-url]');
    if (!a || !rvWebWants(a.dataset.url)) return;
    e.preventDefault(); e.stopPropagation();
    rvOpenWeb(a.dataset.url, true);
  }, true);
  document.addEventListener('click', e => {
    if (e.button !== 0 || e.metaKey || e.ctrlKey) return;
    const a = e.target.closest && e.target.closest('#preview-content a[href], #m-preview a[href], .rv-pp a[href], .cm-rv-embed-body a[href], .rv-slide a[href], .rvc-body a[href]');
    if (!a || !rvWebWants(a.getAttribute('href'))) return;
    e.preventDefault(); e.stopPropagation();
    rvPPHide(); rvSlidesClose();
    rvOpenWeb(a.getAttribute('href'), true);
  }, true);
  cmdCommands.push({ id: 'web-viewer-open', label: 'Open web viewer', icon: 'language', hotkey: '', action: async () => {
    if (rvPluginOff('web-viewer', 'Web viewer')) return;
    const u = await rvPrompt('Open web page', '', 'example.com');
    if (u === null) return;
    const n = rvWebNormalize(u);
    if (!n) { rvToast('Enter a web address that starts with http:// or https://', true); return; }
    rvOpenWeb(n, true);
  } });

  // ---------- Slides ----------
  var rvSlides = { list: [], i: 0, el: null };
  function rvSlidesClose() {
    if (!rvSlides.el) return;
    rvSlides.el.remove(); rvSlides.el = null;
    document.removeEventListener('keydown', rvSlidesKey, true);
    if (document.fullscreenElement && document.exitFullscreen) document.exitFullscreen().catch(() => {});
  }
  async function rvSlidesRender() {
    const el = rvSlides.el; if (!el) return;
    const n = rvSlides.list.length, i = rvSlides.i;
    el.querySelector('.rv-slides-count').textContent = (i + 1) + ' / ' + n;
    el.querySelector('[data-s="prev"]').disabled = i <= 0;
    el.querySelector('[data-s="next"]').disabled = i >= n - 1;
    const slide = el.querySelector('.rv-slide');
    const tmp = document.createElement('div'); tmp.innerHTML = rvSlides.list[i];
    tmp.querySelectorAll('script,iframe[srcdoc]').forEach(x => x.remove());
    tmp.querySelectorAll('img[src]').forEach(img => {
      const s = img.getAttribute('src'); if (/^(https?:|data:|\/)/i.test(s)) return;
      const r = rvResolveAsset(s, false); if (r) img.setAttribute('src', r);
    });
    rvLinkify(tmp);
    tmp.innerHTML = tmp.innerHTML.replace(/!\[\[([^\]#|]+?)(?:#([^\]|]*))?(?:\|[^\]]*)?\]\]/g, (m, t, sec) => '<div class="rv-embed" data-embed-target="' + esc(t) + '" data-embed-section="' + esc(sec || '') + '"></div>');
    slide.innerHTML = tmp.innerHTML;
    slide.dataset.index = String(i);
    await rvFillEmbeds(slide, 1);
  }
  function rvSlidesGo(i) {
    const n = rvSlides.list.length; if (!n) return;
    const j = Math.max(0, Math.min(n - 1, i));
    if (j === rvSlides.i && rvSlides.el.querySelector('.rv-slide').dataset.index === String(j)) return;
    rvSlides.i = j; rvSlidesRender();
  }
  function rvSlidesKey(e) {
    if (!rvSlides.el) return;
    const k = e.key;
    if (k === 'Escape') { e.preventDefault(); e.stopPropagation(); rvSlidesClose(); return; }
    let to = null;
    if (['ArrowRight', 'ArrowDown', 'PageDown', ' ', 'l', 'j', 'Enter'].includes(k)) to = rvSlides.i + 1;
    else if (['ArrowLeft', 'ArrowUp', 'PageUp', 'h', 'k', 'Backspace'].includes(k)) to = rvSlides.i - 1;
    else if (k === 'Home') to = 0;
    else if (k === 'End') to = rvSlides.list.length - 1;
    if (to === null) return;
    e.preventDefault(); e.stopPropagation();
    rvSlidesGo(to);
  }
  async function rvSlidesStart(path) {
    if (rvPluginOff('slides', 'Slides')) return false;
    path = path || currentFile;
    if (!path || !/\.md$/i.test(path)) { rvToast('Open a note to present it as slides.', true); return false; }
    try { if (dirty && currentFile === path) await saveFile(); } catch (_) {}
    let list = [];
    try { list = (await rvJson('/api/slides?path=' + encodeURIComponent(path))).slides || []; }
    catch (e) { rvToast('Could not read the note: ' + e.message, true); return false; }
    if (!list.length) { rvToast('This note is empty. Write slides separated by lines of ---', true); return false; }
    rvSlidesClose(); rvPPHide();
    const el = h('div', 'rv-slides'); el.id = 'rv-slides'; el.tabIndex = -1;
    el.setAttribute('role', 'dialog'); el.setAttribute('aria-label', 'Slides: ' + baseName(path));
    el.innerHTML = '<div class="rv-slide-stage"><div class="rv-slide"></div></div>' +
      '<div class="rv-slides-bar"><button type="button" data-s="prev" title="Previous slide (←)"><span class="material-symbols-outlined">chevron_left</span></button>' +
      '<span class="rv-slides-count"></span>' +
      '<button type="button" data-s="next" title="Next slide (→)"><span class="material-symbols-outlined">chevron_right</span></button>' +
      '<button type="button" data-s="close" title="End presentation (Esc)"><span class="material-symbols-outlined">close</span></button></div>';
    rvSlides = { list, i: 0, el, path };
    rvCoreHost().appendChild(el);
    el.addEventListener('click', e => {
      const b = e.target.closest('[data-s]');
      if (b) { const s = b.dataset.s; if (s === 'prev') rvSlidesGo(rvSlides.i - 1); else if (s === 'next') rvSlidesGo(rvSlides.i + 1); else rvSlidesClose(); return; }
      const link = e.target.closest('.rv-ilink[data-link], a[href]');
      if (link) {
        const href = link.getAttribute('href') || '';
        if (link.matches('a[href]') && /^[a-z][\w+.-]*:/i.test(href)) return;
        e.preventDefault();
        const p = link.dataset.path || rvResolveLink(link.dataset.link || decodeURIComponent(href.replace(/#.*$/, '').replace(/\.md$/, '')));
        if (p) { rvSlidesClose(); openFile(p); }
      }
    });
    document.addEventListener('keydown', rvSlidesKey, true);
    await rvSlidesRender();
    el.focus();
    // Full screen when the browser allows it; never waited on, since some never answer.
    try { if (document.documentElement.requestFullscreen && !document.fullscreenElement) { const fp = document.documentElement.requestFullscreen(); if (fp && fp.catch) fp.catch(() => {}); } } catch (_) {}
    return true;
  }
  document.addEventListener('fullscreenchange', () => { if (!document.fullscreenElement && rvSlides.el && rvSlides.wasFull) rvSlidesClose(); if (document.fullscreenElement && rvSlides.el) rvSlides.wasFull = true; });
  cmdCommands.push({ id: 'slides-start', label: 'Start presentation', icon: 'slideshow', hotkey: '', action: () => rvSlidesStart() });

  // ---------- Workspaces ----------
  var RV_WS_RESTORE = 'rv-ws-restore';
  function rvWsCapture() {
    const keep = tabs.filter(t => (t.type === 'workspace' && t.file) || (t.type === 'sketch' && t.file) || (t.type === 'web' && t.url));
    const cur = document.querySelector('.view-mode-btn[aria-pressed="true"]');
    return {
      version: 1,
      tabs: keep.map(t => ({ type: t.type, file: t.file || null, url: t.url || null, pinned: !!t.pinned })),
      active: Math.max(0, keep.findIndex(t => t.id === activeTabId)),
      paneB: localStorage.getItem(RVB_KEY),
      sides: localStorage.getItem('rv-sides'),
      stacked: localStorage.getItem('rv-stacked'),
      rightPanel: activeRightPanel || null,
      leftTab: typeof rvLeftTab === 'string' ? rvLeftTab : null,
      viewMode: cur ? cur.dataset.viewMode : null,
    };
  }
  async function rvWsList() { try { return await rvJson('/api/workspaces'); } catch (_) { return { active: '', workspaces: {} }; } }
  async function rvWsSave(name) {
    if (rvPluginOff('workspaces', 'Workspaces')) return false;
    try {
      await rvJson('/api/workspaces?name=' + encodeURIComponent(name), { method: 'POST', body: JSON.stringify(rvWsCapture()) });
      rvToast('Saved workspace “' + name.trim() + '”');
      return true;
    } catch (e) { rvToast(e.message, true); return false; }
  }
  async function rvWsLoad(name) {
    if (rvPluginOff('workspaces', 'Workspaces')) return false;
    const all = await rvWsList();
    const lay = all.workspaces[name];
    if (!lay) { rvToast('No workspace called “' + name + '”.', true); return false; }
    try { if (dirty && currentFile) await saveFile(); } catch (_) {}
    try { await rvJson('/api/workspaces/active?name=' + encodeURIComponent(name), { method: 'POST' }); } catch (_) {}
    const set = (k, v) => (v === null || v === undefined) ? localStorage.removeItem(k) : localStorage.setItem(k, v);
    set(RVB_KEY, lay.paneB); set('rv-sides', lay.sides); set('rv-stacked', lay.stacked);
    localStorage.removeItem('rv-last-file');
    sessionStorage.setItem(RV_WS_RESTORE, JSON.stringify(lay));
    location.reload();
    return true;
  }
  async function rvWsRestore() {
    let lay = null;
    try { lay = JSON.parse(sessionStorage.getItem(RV_WS_RESTORE) || 'null'); } catch (_) {}
    sessionStorage.removeItem(RV_WS_RESTORE);
    if (!lay) return;
    for (let n = 0; n < 50 && !allFiles.length; n++) await new Promise(r => setTimeout(r, 100));
    await new Promise(r => setTimeout(r, 500)); // after the start-up file opens
    if (lay.viewMode) { const b = document.querySelector('[data-view-mode="' + lay.viewMode + '"]'); if (b && b.getAttribute('aria-pressed') !== 'true') b.click(); }
    // Start from one empty tab, then open each saved tab in order.
    addNewTab();
    const keepId = activeTabId;
    tabs.filter(t => t.id !== keepId).forEach(t => { const f = rvWeb.frames.get(t.id); if (f) { f.remove(); rvWeb.frames.delete(t.id); } });
    tabs = tabs.filter(t => t.id === keepId);
    const specs = (lay.tabs || []).filter(s => (s.type === 'workspace' && s.file && allFiles.includes(s.file)) || (s.type === 'sketch' && s.file) || (s.type === 'web' && s.url));
    const made = [];
    for (let i = 0; i < specs.length; i++) {
      const s = specs[i];
      if (i > 0) addNewTab();
      if (s.type === 'workspace') await openFile(s.file);
      else if (s.type === 'sketch') rvOpenSketchFile(s.file);
      else rvOpenWeb(s.url, false);
      const t = rvActiveTab(); if (t) { if (s.pinned) t.pinned = true; made.push(t.id); }
    }
    renderTabs();
    const act = made[Math.min(lay.active || 0, made.length - 1)];
    if (act) activateTab(act);
    if (lay.rightPanel) rvRightActivate(lay.rightPanel);
    if (lay.leftTab && typeof rvLeftShow === 'function') rvLeftShow(lay.leftTab);
  }
  function rvWsManage() {
    if (rvPluginOff('workspaces', 'Workspaces')) return;
    const { body, close } = rvDialog('Workspaces');
    const render = async () => {
      const all = await rvWsList();
      const names = Object.keys(all.workspaces);
      body.innerHTML = '<p class="rv-dlg-note">A workspace remembers your open tabs, the split pane and the sidebars. Load one to return to that layout.</p>' +
        '<div class="rv-ws-list">' + (names.length ? names.map(n => '<div class="rv-ws-row' + (n === all.active ? ' active' : '') + '" data-ws="' + esc(n) + '">' +
          '<button type="button" class="rv-ws-name" data-a="load" title="Load this workspace">' + esc(n) + '</button>' + (n === all.active ? '<span class="rv-ws-tag">in use</span>' : '') +
          '<button type="button" class="rv-ws-act" data-a="update" title="Save the current layout into it"><span class="material-symbols-outlined">save</span></button>' +
          '<button type="button" class="rv-ws-act" data-a="rename" title="Rename"><span class="material-symbols-outlined">edit</span></button>' +
          '<button type="button" class="rv-ws-act" data-a="delete" title="Delete"><span class="material-symbols-outlined">delete</span></button></div>').join('')
          : '<p class="rv-dlg-note">No saved workspaces yet.</p>') + '</div>' +
        '<form class="rv-ws-save"><input type="text" placeholder="Name for the current layout" aria-label="Workspace name" maxlength="80"><button type="submit" class="rv-dlg-btn primary">Save</button></form>';
      const input = body.querySelector('.rv-ws-save input');
      body.querySelector('.rv-ws-save').onsubmit = async e => {
        e.preventDefault();
        const n = input.value.trim(); if (!n) { input.focus(); return; }
        if (all.workspaces[n] && !(await rvConfirm('Replace “' + n + '”?', 'The saved layout is replaced with the current one.', 'Replace'))) return;
        if (await rvWsSave(n)) render();
      };
      body.querySelectorAll('[data-ws]').forEach(row => row.addEventListener('click', async e => {
        const b = e.target.closest('[data-a]'); if (!b) return;
        const n = row.dataset.ws, a = b.dataset.a;
        if (a === 'load') { close(); rvWsLoad(n); }
        else if (a === 'update') { if (await rvWsSave(n)) render(); }
        else if (a === 'rename') {
          const nn = await rvPrompt('Rename workspace', n, 'New name'); if (!nn || nn === n) return;
          try { await rvJson('/api/workspaces/rename?old=' + encodeURIComponent(n) + '&new=' + encodeURIComponent(nn), { method: 'POST' }); render(); } catch (err) { rvToast(err.message, true); }
        } else if (a === 'delete') {
          if (!(await rvConfirm('Delete workspace “' + n + '”?', 'Only the saved layout is deleted; your notes are not touched.', 'Delete'))) return;
          try { await rvJson('/api/workspaces?name=' + encodeURIComponent(n), { method: 'DELETE' }); render(); } catch (err) { rvToast(err.message, true); }
        }
      }));
      setTimeout(() => input.focus(), 0);
    };
    render();
  }
  cmdCommands.push({ id: 'workspaces-manage', label: 'Manage workspaces', icon: 'dashboard', hotkey: '', action: rvWsManage });
  cmdCommands.push({ id: 'workspaces-save', label: 'Save current layout as a workspace', icon: 'save', hotkey: '', action: async () => {
    if (rvPluginOff('workspaces', 'Workspaces')) return;
    const all = await rvWsList();
    const n = await rvPrompt('Save workspace as', all.active || '', 'Workspace name'); if (!n) return;
    if (all.workspaces[n] && !(await rvConfirm('Replace “' + n + '”?', 'The saved layout is replaced with the current one.', 'Replace'))) return;
    rvWsSave(n);
  } });
  cmdCommands.push({ id: 'workspaces-load', label: 'Load workspace', icon: 'dashboard', hotkey: '', action: async () => {
    if (rvPluginOff('workspaces', 'Workspaces')) return;
    const all = await rvWsList();
    const names = Object.keys(all.workspaces);
    if (!names.length) { rvToast('No saved workspaces yet. Use “Save current layout as a workspace” first.', true); return; }
    const n = await rvPick('Load workspace', names.map(x => ({ label: x, sub: x === all.active ? 'in use' : '', value: x })));
    if (n) rvWsLoad(n);
  } });
  (function addWorkspaceButton() {
    const help = [...document.querySelectorAll('#rv-left button')].find(b => b.title === 'Help');
    if (!help || $('rv-ws-btn')) return;
    const b = rvIconBtn('dashboard', 'Workspaces', () => rvWsManage(), 'rv-ws-btn');
    help.before(b);
  })();
  rvWsRestore();

  // ---------- Audio recorder ----------
  var rvRec = null;
  function rvRecPill() {
    let p = $('rv-rec');
    if (!rvRec) { if (p) p.remove(); return; }
    if (!p) {
      p = h('div', 'rv-rec'); p.id = 'rv-rec'; p.setAttribute('role', 'status');
      p.innerHTML = '<span class="rv-rec-dot"></span><span class="rv-rec-time">0:00</span><button type="button" data-rec="stop"><span class="material-symbols-outlined">stop</span>Stop</button>';
      p.querySelector('[data-rec="stop"]').onclick = () => rvRecStop();
      rvCoreHost().appendChild(p);
    }
    const s = Math.floor((Date.now() - rvRec.start) / 1000);
    p.querySelector('.rv-rec-time').textContent = Math.floor(s / 60) + ':' + String(s % 60).padStart(2, '0');
  }
  async function rvRecStart() {
    if (rvPluginOff('audio-recorder', 'Audio recorder')) return false;
    if (rvRec) { rvRecStop(); return false; }
    if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia || !window.MediaRecorder) { rvToast('This browser cannot record audio.', true); return false; }
    let stream;
    try { stream = await navigator.mediaDevices.getUserMedia({ audio: true }); }
    catch (e) { rvToast('The microphone is not available: ' + (e.message || e.name), true); return false; }
    const type = ['audio/webm;codecs=opus', 'audio/webm', 'audio/mp4', 'audio/ogg;codecs=opus'].find(m => MediaRecorder.isTypeSupported(m)) || '';
    let rec;
    try { rec = new MediaRecorder(stream, type ? { mimeType: type } : undefined); }
    catch (e) { stream.getTracks().forEach(t => t.stop()); rvToast('Recording could not start: ' + e.message, true); return false; }
    rvRec = { rec, stream, chunks: [], start: Date.now(), note: currentFile, timer: 0 };
    rec.ondataavailable = e => { if (e.data && e.data.size && rvRec) rvRec.chunks.push(e.data); };
    rec.onstop = () => rvRecSave();
    rec.start(500);
    rvRec.timer = setInterval(rvRecPill, 500);
    rvRecPill();
    return true;
  }
  function rvRecStop() { if (rvRec && rvRec.rec.state !== 'inactive') rvRec.rec.stop(); }
  async function rvRecSave() {
    const r = rvRec; if (!r) return;
    rvRec = null; clearInterval(r.timer); rvRecPill();
    r.stream.getTracks().forEach(t => t.stop());
    const type = r.rec.mimeType || (r.chunks[0] && r.chunks[0].type) || 'audio/webm';
    const ext = /mp4|aac/.test(type) ? 'm4a' : /ogg/.test(type) ? 'ogg' : 'webm';
    const blob = new Blob(r.chunks, { type: type.split(';')[0] });
    if (!blob.size) { rvToast('Nothing was recorded.', true); return; }
    let folder = (rvSettings.recFolder || '').trim().replace(/^\/+|\/+$/g, '');
    if (!folder && rvSettings.attachmentLocation === 'current' && r.note && r.note.includes('/')) folder = dirName(r.note);
    const name = 'Recording ' + rvFormatDate(new Date(), 'YYYYMMDDHHmmss') + '.' + ext;
    let saved;
    try { saved = (await rvJson('/api/attachment?path=' + encodeURIComponent((folder ? folder + '/' : '') + name), { method: 'POST', body: blob })).path; }
    catch (e) { rvToast('Could not save the recording: ' + e.message, true); return; }
    await rvLoadAssets();
    const file = saved.split('/').pop();
    if (currentFile && currentFile === r.note && ed()) { insertAtCursor('![[' + file + ']]'); rvToast('Recording saved: ' + file); }
    else rvToast('Recording saved as ' + saved);
    window.rvLastRecording = saved;
  }
  cmdCommands.push({ id: 'audio-start', label: 'Start or stop recording audio', icon: 'mic', hotkey: '', action: () => rvRec ? rvRecStop() : rvRecStart() });
  (function addRecordButton() {
    const actions = document.querySelector('#rv-view-header .rv-vh-actions'); if (!actions || $('rv-rec-btn')) return;
    const b = rvIconBtn('mic', 'Record audio', () => rvRec ? rvRecStop() : rvRecStart(), 'rv-rec-btn');
    actions.prepend(b);
  })();

  // ---------- Format converter ----------
  async function rvFormatConverter() {
    if (rvPluginOff('format-converter', 'Format converter')) return;
    let rules = [];
    try { rules = await rvJson('/api/convert/rules'); } catch (e) { rvToast(e.message, true); return; }
    const { body, close } = rvDialog('Format converter');
    body.innerHTML = '<p class="rv-dlg-note">Rewrites Markdown from other apps into the forms Rust Vault reads. Code and front matter are left alone, and each changed note is saved to File recovery first.</p>' +
      '<div class="rv-fc-rules">' + rules.map(r => '<label class="rv-fc-rule"><input type="checkbox" value="' + esc(r.id) + '" checked><span>' + esc(r.label) + '<span class="rv-fc-ex">' + esc(r.example) + '</span></span></label>').join('') + '</div>' +
      '<select class="rv-fc-scope" aria-label="Notes to convert"><option value="">Every note in the vault</option>' + (currentFile ? '<option value="' + esc(currentFile) + '">Only ' + esc(baseName(currentFile)) + '</option>' : '') + '</select>' +
      '<div class="rv-fc-out" aria-live="polite"></div>' +
      '<div class="rv-dlg-row"><button type="button" class="rv-dlg-btn" data-fc="close">Close</button><button type="button" class="rv-dlg-btn" data-fc="check">Check</button><button type="button" class="rv-dlg-btn primary" data-fc="apply" disabled>Convert</button></div>';
    const out = body.querySelector('.rv-fc-out'), applyBtn = body.querySelector('[data-fc="apply"]');
    const chosen = () => [...body.querySelectorAll('.rv-fc-rule input:checked')].map(i => i.value);
    const qs = apply => '/api/convert?rules=' + encodeURIComponent(chosen().join(',')) + (body.querySelector('.rv-fc-scope').value ? '&path=' + encodeURIComponent(body.querySelector('.rv-fc-scope').value) : '') + (apply ? '&apply=1' : '');
    const show = (res, done) => {
      out.innerHTML = res.total
        ? '<p>' + (done ? 'Converted ' : 'Found ') + res.total + ' change' + (res.total === 1 ? '' : 's') + ' in ' + res.files.length + ' note' + (res.files.length === 1 ? '' : 's') + (done ? '.' : ':') + '</p>' +
          '<ul>' + res.files.slice(0, 200).map(f => '<li><span>' + esc(f.path) + '</span><span>' + f.changes + '</span></li>').join('') + '</ul>'
        : '<p>Nothing to convert with these rules.</p>';
    };
    const check = async () => {
      applyBtn.disabled = true;
      if (!chosen().length) { out.innerHTML = '<p>Choose at least one rule.</p>'; return null; }
      out.innerHTML = '<p>Checking…</p>';
      try { if (dirty && currentFile) await saveFile(); } catch (_) {}
      try { const res = await rvJson(qs(false), { method: 'POST' }); show(res, false); applyBtn.disabled = !res.total; return res; }
      catch (e) { out.innerHTML = '<p>' + esc(e.message) + '</p>'; return null; }
    };
    body.querySelectorAll('.rv-fc-rule input, .rv-fc-scope').forEach(i => i.addEventListener('change', () => { applyBtn.disabled = true; out.innerHTML = ''; }));
    body.querySelector('[data-fc="close"]').onclick = close;
    body.querySelector('[data-fc="check"]').onclick = check;
    applyBtn.onclick = async () => {
      const res = await check(); if (!res || !res.total) return;
      if (!(await rvConfirm('Convert ' + res.files.length + ' note' + (res.files.length === 1 ? '' : 's') + '?', res.total + ' change' + (res.total === 1 ? '' : 's') + ' will be written. Earlier versions stay in File recovery.', 'Convert'))) return;
      try {
        const done = await rvJson(qs(true), { method: 'POST' });
        show(done, true); applyBtn.disabled = true;
        if (currentFile && done.files.some(f => f.path === currentFile)) { dirty = false; await openFile(currentFile); }
        rvToast('Converted ' + done.files.length + ' note' + (done.files.length === 1 ? '' : 's'));
      } catch (e) { out.innerHTML = '<p>' + esc(e.message) + '</p>'; }
    };
  }
  cmdCommands.push({ id: 'format-converter', label: 'Format converter: convert Markdown from other apps', icon: 'transform', hotkey: '', action: rvFormatConverter });

  // ---------- "…" menu entries, settings pages ----------
  var _rvcpVhMenu = rvVhMenu;
  rvVhMenu = function (anchor) {
    const r = _rvcpVhMenu.apply(this, arguments);
    const m = $('rv-vh-menu'); if (!m) return r;
    const add = (icon, label, fn) => { const b = h('button', 'rv-menu-item', '<span class="material-symbols-outlined">' + icon + '</span><span>' + label + '</span>'); b.type = 'button'; b.onclick = () => { m.remove(); fn(); }; return b; };
    const items = [];
    if (rvPluginOn('slides') && currentFile) items.push(add('slideshow', 'Start presentation', () => rvSlidesStart()));
    if (rvPluginOn('footnotes') && currentFile) items.push(add('superscript', 'Show footnotes', () => rvRightActivate('footnotes')));
    if (items.length) { const sep = m.querySelector('.rv-menu-sep'); if (sep) items.reverse().forEach(b => sep.after(b)); else items.forEach(b => m.appendChild(b)); }
    return r;
  };
  RV_PAGES.push(
    { id: 'unique-note', plugin: true, name: 'Unique note creator', icon: 'schedule', sections: () => [
      sec(null, [
        row('Name format', () => rvsFmtDesc('uniqueFormat', 'YYYYMMDDHHmm'), () => ctlText('uniqueFormat', 'YYYYMMDDHHmm', v => rvsLivePreview('uniqueFormat', v))),
        row('New file location', 'Folder for new unique notes. Empty means the vault folder.', () => ctlText('uniqueFolder', 'Example: zettel')),
        row('Template file', 'Name of a note in the templates folder to start each note from.', () => ctlText('uniqueTemplate', 'Example: Zettel')),
        row('Create a unique note now', null, () => ctlButtons(['Create', () => { rvsClose(); rvNewUniqueNote(); }])),
      ]),
    ] },
    { id: 'web-viewer', plugin: true, name: 'Web viewer', icon: 'language', sections: () => [
      sec(null, [
        row('Open external links in Web viewer', 'When off, links to websites open in your browser.', () => ctlToggle('webOpenLinks')),
        row('Open a page', 'Opens a web page in a new tab.', () => ctlButtons(['Open…', () => { rvsClose(); const c = cmdCommands.find(x => x.id === 'web-viewer-open'); if (c) c.action(); }])),
      ]),
    ] },
    { id: 'audio-recorder', plugin: true, name: 'Audio recorder', icon: 'mic', sections: () => [
      sec(null, [
        row('Recordings folder', 'Where recordings are saved. Empty follows “Default location for new attachments”.', () => ctlText('recFolder', 'Example: attachments/audio')),
        row('Record', 'Uses the microphone through the browser; the browser asks before allowing it.', () => ctlButtons([rvRec ? 'Stop' : 'Start recording', () => { rvsClose(); rvRec ? rvRecStop() : rvRecStart(); }])),
      ]),
    ] },
    { id: 'workspaces', plugin: true, name: 'Workspaces', icon: 'dashboard', sections: () => [
      sec(null, [row('Saved workspaces', 'Save, load, rename and delete layouts. They are stored in .rust-vault/workspaces.json in this vault.', () => ctlButtons(['Manage…', () => { rvsClose(); rvWsManage(); }]))]),
    ] },
    { id: 'format-converter', plugin: true, name: 'Format converter', icon: 'transform', sections: () => [
      sec(null, [row('Convert notes', 'Check what would change before anything is written.', () => ctlButtons(['Open…', () => { rvsClose(); rvFormatConverter(); }]))]),
    ] },
  );
  Object.assign(RV_PLUGIN_PAGE, { 'unique-note': 'unique-note', 'web-viewer': 'web-viewer', 'audio-recorder': 'audio-recorder', workspaces: 'workspaces', 'format-converter': 'format-converter' });
  window.rvCorePlugins = {
    uniqueNote: rvNewUniqueNote, slides: rvSlidesStart, slidesState: () => ({ open: !!rvSlides.el, i: rvSlides.i, n: rvSlides.list.length }),
    openWeb: rvOpenWeb, wsSave: rvWsSave, wsLoad: rvWsLoad, wsCapture: rvWsCapture, recStart: rvRecStart, recStop: rvRecStop,
    recording: () => !!rvRec, converter: rvFormatConverter, jumpToLine: rvJumpToLine, previewHide: rvPPHide,
    setting: (k, v) => rvSet(k, v),
  };

  // ========== INIT ==========
  renderTabs();
  switchDesktopView('workspace');
  loadFiles();
})();
</script>
</body>
</html>
"##;
    html.to_string()
}

#[cfg(test)]
mod property_writer_tests {
    use super::set_yaml_property;
    use serde_json::json;
    const FM: &str = "title: Learning Rust\naliases: [rust-learning, rust notes]\ntags:\n  - learning\n  - rust\ncreated: 2024-11-01\n";

    #[test]
    fn replaces_only_the_edited_line() {
        let out = set_yaml_property(FM, "created", Some(&json!("2025-01-02")));
        assert_eq!(out, FM.replace("2024-11-01", "2025-01-02"));
    }
    #[test]
    fn appends_new_property_and_keeps_flow_lists() {
        let out = set_yaml_property(FM, "status", Some(&json!("active")));
        assert_eq!(out, format!("{FM}status: active\n"));
    }
    #[test]
    fn replaces_a_whole_block_list() {
        let out = set_yaml_property(FM, "tags", Some(&json!(["a", "b c"])));
        assert_eq!(out, "title: Learning Rust\naliases: [rust-learning, rust notes]\ntags:\n  - a\n  - b c\ncreated: 2024-11-01\n");
    }
    #[test]
    fn unindented_block_lists_are_one_property() {
        let out = set_yaml_property("tags:\n- a\n- b\nx: 1\n", "tags", None);
        assert_eq!(out, "x: 1\n");
    }
    #[test]
    fn removes_and_empties() {
        assert_eq!(set_yaml_property("a: 1\n", "a", None), "");
        assert_eq!(set_yaml_property("a: 1\nb: 2\n", "a", Some(&json!(null))), "a:\nb: 2\n");
    }
    #[test]
    fn numbers_bools_and_quoted_keys() {
        assert_eq!(set_yaml_property("\"my key\": old\n", "my key", Some(&json!(5))), "my key: 5\n");
        assert_eq!(set_yaml_property("", "done", Some(&json!(true))), "done: true\n");
    }
    #[test]
    fn result_is_still_valid_yaml_with_same_other_values() {
        let out = set_yaml_property(FM, "rating", Some(&json!(4.5)));
        let v: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(v["aliases"][1].as_str(), Some("rust notes"));
        assert_eq!(v["rating"].as_f64(), Some(4.5));
    }
}

#[cfg(test)]
mod link_rewrite_tests {
    use super::rewrite_file_links as rw;
    #[test]
    fn bare_and_full_links_with_headings_and_aliases() {
        let c = "![[Books.base]] and [[books/Books.base#Table|my books]] and ![[Books.base#Cards]] and [[Other.base]]\n";
        assert_eq!(rw(c, "books/Books.base", "lib/Library.base").unwrap(),
            "![[Library.base]] and [[lib/Library.base#Table|my books]] and ![[Library.base#Cards]] and [[Other.base]]\n");
    }
    #[test]
    fn case_insensitive_and_untouched_when_absent() {
        assert_eq!(rw("[[board.CANVAS]]", "Board.canvas", "Plan.canvas").unwrap(), "[[Plan.canvas]]");
        assert!(rw("[[Board]] [[Board.md]] text Board.canvas", "Board.canvas", "Plan.canvas").is_none());
    }
    #[test]
    fn short_links_stay_short_when_moving_out_of_the_root() {
        assert!(rw("[[Board.canvas|the board]]", "Board.canvas", "projects/Board.canvas").is_none());
        assert_eq!(rw("[[Board.canvas]]", "Board.canvas", "projects/Plan.canvas").unwrap(), "[[Plan.canvas]]");
    }
    #[test]
    fn a_bare_link_to_a_different_folder_file_with_a_path_is_kept() {
        assert!(rw("[[other/Books.base]]", "books/Books.base", "x/Y.base").is_none());
    }
}
