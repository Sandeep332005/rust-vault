use std::path::PathBuf;
use std::sync::mpsc;

use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// FS event types matching Rust Vault's vault events:
/// create, modify, delete, rename.
#[derive(Debug)]
pub enum VaultEvent {
    Created(PathBuf),
    Modified(PathBuf),
    Deleted(PathBuf),
    Renamed { from: PathBuf, to: PathBuf },
}

/// Watch vault directory for changes. Feeds events to MetadataCache for recomputation.
/// Mirrors Rust Vault's event flow: FS change → Vault event → MetadataCache recompute → "changed" → resolveLinks → "resolved"
pub struct VaultWatcher {
    _watcher: RecommendedWatcher,
    pub receiver: mpsc::Receiver<VaultEvent>,
}

impl VaultWatcher {
    pub fn new(root: PathBuf) -> Result<Self, notify::Error> {
        let (tx, rx) = mpsc::channel();

        let mut watcher = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| {
                if let Ok(event) = res {
                    let events = translate_event(event);
                    for ve in events {
                        tx.send(ve).ok();
                    }
                }
            },
            Config::default(),
        )?;

        watcher.watch(&root, RecursiveMode::Recursive)?;

        Ok(Self { _watcher: watcher, receiver: rx })
    }
}

fn translate_event(event: Event) -> Vec<VaultEvent> {
    let mut out = Vec::new();
    match event.kind {
        EventKind::Create(_) => {
            for path in event.paths {
                out.push(VaultEvent::Created(path));
            }
        }
        EventKind::Modify(_) => {
            if event.paths.len() == 2 {
                out.push(VaultEvent::Renamed {
                    from: event.paths[0].clone(),
                    to: event.paths[1].clone(),
                });
            } else {
                for path in event.paths {
                    out.push(VaultEvent::Modified(path));
                }
            }
        }
        EventKind::Remove(_) => {
            for path in event.paths {
                out.push(VaultEvent::Deleted(path));
            }
        }
        _ => {}
    }
    out
}
