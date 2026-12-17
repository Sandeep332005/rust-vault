---
title: Rust Vault Project
aliases: [rust-vault, rv]
tags: [project, rust, active]
status: active
created: 2024-12-10
---

# Rust Vault Project

A local-first Markdown vault engine, written in pure Rust. See [[Welcome]] for context.

## Goals

1. Full wikilink resolution with aliases
2. A metadata cache with lazy link resolution
3. Full-text search via tantivy
4. Static HTML export with backlinks
5. Web UI with live preview

## Architecture

The crate is organized as:
- `vault.rs` — core vault operations
- `metadata.rs` — MetadataCache with resolved/unresolved links  
- `links.rs` — wikilink and markdown link parsing
- `search.rs` — tantivy full-text index
- `export.rs` — static site generation
- `web.rs` — embedded HTTP server

## Progress

- [x] Basic vault indexing #done
- [x] Wikilink resolution #done
- [x] Search integration #done
- [x] HTML export with callouts #done
- [x] Web UI #done
- [ ] Canvas editing #todo
- [ ] Plugin system polish #todo

## Related

- [[projects/Learning Rust]] — prerequisite knowledge
- [[Ideas]] — feature ideas
- [[Workflow]] — how I use the vault
- [Rust Book](https://doc.rust-lang.org/book/) — reference
