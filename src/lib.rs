pub mod adapter;
pub mod bookmarks;
pub mod canvas;
pub mod config;
pub mod convert;
pub mod coverage;
pub mod error;
pub mod export;
pub mod footnotes;
pub mod frontmatter;
pub mod graph;
pub mod links;
pub mod live_parse;
pub mod metadata;
pub mod plugins;
pub mod search;
pub mod site_gen;
pub mod slides;
pub mod sync;
pub mod templates;
pub mod unique;
pub mod vault;
pub mod watcher;
pub mod web;
pub mod workspaces;

/// Paths as text with `/` between parts on every system, so the page, links and saved
/// settings see the same paths on Windows as on macOS and Linux. Otherwise like
/// `Path::to_string_lossy`.
pub trait SlashPath {
    fn to_slash_lossy(&self) -> std::borrow::Cow<'_, str>;
}

impl SlashPath for std::path::Path {
    fn to_slash_lossy(&self) -> std::borrow::Cow<'_, str> {
        let s = self.to_string_lossy();
        if std::path::MAIN_SEPARATOR == '\\' && s.contains('\\') {
            std::borrow::Cow::Owned(s.replace('\\', "/"))
        } else {
            s
        }
    }
}

impl SlashPath for std::ffi::OsStr {
    fn to_slash_lossy(&self) -> std::borrow::Cow<'_, str> {
        std::path::Path::new(self).to_slash_lossy()
    }
}
