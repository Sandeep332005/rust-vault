use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("file not found: {0}")]
    FileNotFound(PathBuf),

    #[error("not a vault directory (missing .rust-vault/): {0}")]
    NotAVault(PathBuf),

    #[error("frontmatter parse error in {path}: {source}")]
    FrontmatterParse {
        path: PathBuf,
        source: serde_yaml::Error,
    },

    #[error("link resolution failed: {link} from {source_path}")]
    UnresolvedLink { link: String, source_path: PathBuf },

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("config error: {0}")]
    Config(String),

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, VaultError>;
