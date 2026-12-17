---
title: Architecture Decisions
tags: [architecture, decisions]
---

# Architecture Decisions

## ADR-001: Pure Rust, No Electron

**Decision:** Build vault engine as native Rust CLI + library crate.
**Rationale:** Zero runtime overhead, single binary distribution, embeddable in other tools.
**Related:** [[projects/Rust Vault]]

## ADR-002: Eager Link Resolution

**Decision:** Resolve all links on `metadata.refresh()` instead of lazy resolution.
**Rationale:** Enables heading/block subpath validation at index time. Trade-off: slightly slower refresh, but catches broken `#heading` and `^block` refs immediately.
**Related:** [[projects/Learning Rust]] (ownership model makes eager safe)

## ADR-003: Embedded Web Server

**Decision:** stdlib `TcpListener`, no framework dependency.
**Rationale:** Keep dependency count low. Single-user local server doesn't need async runtime.
**Related:** [[Future Plans]] for when we might need tokio.
