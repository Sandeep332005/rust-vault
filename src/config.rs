use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use crate::SlashPath;

/// Folder inside a vault that holds its settings.
pub const CONFIG_DIR: &str = ".rust-vault";
/// Settings folder of vaults made before the rename; copied into CONFIG_DIR the first time
/// such a vault is opened (and left untouched).
pub const LEGACY_CONFIG_DIR: &str = ".obsidian";

/// Vault settings, stored in .rust-vault/app.json
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultConfig {
    #[serde(default = "default_false")]
    pub use_markdown_links: bool,

    #[serde(default = "default_link_format")]
    pub new_link_format: LinkFormat,

    #[serde(default = "default_file_location")]
    pub new_file_location: NewFileLocation,

    #[serde(default = "default_slash")]
    pub new_file_folder_path: String,

    #[serde(default = "default_slash")]
    pub attachment_folder_path: String,

    #[serde(default = "default_true")]
    pub prompt_delete: bool,

    #[serde(default)]
    pub user_ignore_filters: Option<Vec<String>>,

    #[serde(default = "default_true")]
    pub show_unsupported_files: bool,

    #[serde(default = "default_templates_folder")]
    pub templates_folder: String,

    #[serde(default = "default_daily_folder")]
    pub daily_notes_folder: String,

    #[serde(default = "default_daily_format")]
    pub daily_notes_format: String,

    #[serde(default)]
    pub daily_notes_template: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum LinkFormat {
    Shortest,
    Relative,
    Absolute,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NewFileLocation {
    Root,
    Current,
    Folder,
}

fn default_false() -> bool { false }
fn default_true() -> bool { true }
fn default_link_format() -> LinkFormat { LinkFormat::Shortest }
fn default_file_location() -> NewFileLocation { NewFileLocation::Root }
fn default_slash() -> String { "/".into() }
fn default_templates_folder() -> String { "templates".into() }
fn default_daily_folder() -> String { "daily".into() }
fn default_daily_format() -> String { "%Y-%m-%d".into() }

impl Default for VaultConfig {
    fn default() -> Self {
        Self {
            use_markdown_links: false,
            new_link_format: LinkFormat::Shortest,
            new_file_location: NewFileLocation::Root,
            new_file_folder_path: "/".into(),
            attachment_folder_path: "/".into(),
            prompt_delete: true,
            user_ignore_filters: None,
            show_unsupported_files: false,
            templates_folder: "templates".into(),
            daily_notes_folder: "daily".into(),
            daily_notes_format: "%Y-%m-%d".into(),
            daily_notes_template: None,
        }
    }
}

/// Appearance settings from .rust-vault/appearance.json
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppearanceConfig {
    #[serde(default)]
    pub base_font_size: Option<u32>,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub css_theme: Option<String>,
    #[serde(default)]
    pub enabled_css_snippets: Option<Vec<String>>,
    #[serde(default)]
    pub interface_font_family: Option<String>,
    #[serde(default)]
    pub text_font_family: Option<String>,
    #[serde(default)]
    pub monospace_font_family: Option<String>,
}

impl AppearanceConfig {
    pub fn load(vault_root: &Path) -> crate::error::Result<Self> {
        let path = vault_root.join(CONFIG_DIR).join("appearance.json");
        if path.exists() {
            let data = std::fs::read_to_string(&path)?;
            serde_json::from_str(&data).map_err(|e| crate::error::VaultError::Config(e.to_string()))
        } else {
            Ok(Self::default())
        }
    }
}

/// Rust Vault core plugins config
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CorePluginsConfig {
    #[serde(flatten)]
    pub plugins: std::collections::HashMap<String, bool>,
}

impl CorePluginsConfig {
    pub fn load(vault_root: &Path) -> crate::error::Result<Self> {
        let path = vault_root.join(CONFIG_DIR).join("core-plugins.json");
        if path.exists() {
            let data = std::fs::read_to_string(&path)?;
            let list: Vec<String> = serde_json::from_str(&data)
                .map_err(|e| crate::error::VaultError::Config(e.to_string()))?;
            let mut plugins = std::collections::HashMap::new();
            for name in list {
                plugins.insert(name, true);
            }
            Ok(Self { plugins })
        } else {
            Ok(Self::default())
        }
    }
}

/// Rust Vault hotkeys config
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HotkeysConfig {
    #[serde(flatten)]
    pub bindings: std::collections::HashMap<String, Vec<HotkeyBinding>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotkeyBinding {
    pub modifiers: Vec<String>,
    pub key: String,
}

impl HotkeysConfig {
    pub fn load(vault_root: &Path) -> crate::error::Result<Self> {
        let path = vault_root.join(CONFIG_DIR).join("hotkeys.json");
        if path.exists() {
            let data = std::fs::read_to_string(&path)?;
            serde_json::from_str(&data).map_err(|e| crate::error::VaultError::Config(e.to_string()))
        } else {
            Ok(Self::default())
        }
    }
}

impl VaultConfig {
    pub fn load(vault_root: &Path) -> crate::error::Result<Self> {
        let config_path = vault_root.join(CONFIG_DIR).join("app.json");
        if config_path.exists() {
            let data = std::fs::read_to_string(&config_path)?;
            serde_json::from_str(&data).map_err(|e| crate::error::VaultError::Config(e.to_string()))
        } else {
            Ok(Self::default())
        }
    }

    pub fn save(&self, vault_root: &Path) -> crate::error::Result<()> {
        let config_dir = vault_root.join(CONFIG_DIR);
        std::fs::create_dir_all(&config_dir)?;
        let data = serde_json::to_string_pretty(self)
            .map_err(|e| crate::error::VaultError::Config(e.to_string()))?;
        std::fs::write(config_dir.join("app.json"), data)?;
        Ok(())
    }

    pub fn config_dir(vault_root: &Path) -> PathBuf {
        vault_root.join(CONFIG_DIR)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkspaceLayout {
    #[serde(default)]
    pub main: serde_json::Value,
    #[serde(default)]
    pub left: serde_json::Value,
    #[serde(default)]
    pub right: serde_json::Value,
    #[serde(default, rename = "leftRibbon")]
    pub left_ribbon: serde_json::Value,
    #[serde(default, rename = "rightRibbon")]
    pub right_ribbon: serde_json::Value,
    #[serde(default)]
    pub active: Option<String>,
    #[serde(default, rename = "lastOpenFiles")]
    pub last_open_files: Vec<String>,
}

impl WorkspaceLayout {
    pub fn load(vault_root: &Path) -> crate::error::Result<Self> {
        let path = vault_root.join(CONFIG_DIR).join("workspace.json");
        if path.exists() {
            let data = std::fs::read_to_string(&path)?;
            serde_json::from_str(&data).map_err(|e| crate::error::VaultError::Config(e.to_string()))
        } else {
            Ok(Self::default())
        }
    }

    pub fn save(&self, vault_root: &Path) -> crate::error::Result<()> {
        let dir = vault_root.join(CONFIG_DIR);
        std::fs::create_dir_all(&dir)?;
        let data = serde_json::to_string_pretty(self)
            .map_err(|e| crate::error::VaultError::Config(e.to_string()))?;
        std::fs::write(dir.join("workspace.json"), data)?;
        Ok(())
    }

    pub fn list_saved(vault_root: &Path) -> Vec<String> {
        let dir = vault_root.join(CONFIG_DIR).join("workspaces");
        if !dir.is_dir() { return Vec::new(); }
        std::fs::read_dir(&dir)
            .ok()
            .map(|entries| {
                entries.flatten()
                    .filter_map(|e| {
                        let name = e.file_name().to_slash_lossy().to_string();
                        if name.ends_with(".json") {
                            Some(name.trim_end_matches(".json").to_string())
                        } else {
                            None
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}
