use std::path::PathBuf;
use std::process::Command;

pub struct VaultSync {
    vault_root: PathBuf,
}

#[derive(Debug)]
pub struct SyncStatus {
    pub is_git_repo: bool,
    pub branch: String,
    pub has_remote: bool,
    pub uncommitted: usize,
    pub ahead: usize,
    pub behind: usize,
}

impl VaultSync {
    pub fn new(vault_root: PathBuf) -> Self {
        Self { vault_root }
    }

    pub fn init(&self) -> crate::error::Result<String> {
        if self.vault_root.join(".git").exists() {
            return Ok("Already a git repository.".into());
        }

        self.git(&["init"])?;
        self.git(&["add", "."])?;
        self.git(&["commit", "-m", "Initial vault commit"])?;

        Ok(format!("Initialized git repo at {}", self.vault_root.display()))
    }

    pub fn status(&self) -> crate::error::Result<SyncStatus> {
        let is_git = self.vault_root.join(".git").exists();
        if !is_git {
            return Ok(SyncStatus {
                is_git_repo: false,
                branch: String::new(),
                has_remote: false,
                uncommitted: 0,
                ahead: 0,
                behind: 0,
            });
        }

        let branch = self.git(&["rev-parse", "--abbrev-ref", "HEAD"])
            .unwrap_or_default().trim().to_string();

        let has_remote = self.git(&["remote"]).map(|s| !s.trim().is_empty()).unwrap_or(false);

        let status_out = self.git(&["status", "--porcelain"]).unwrap_or_default();
        let uncommitted = status_out.lines().filter(|l| !l.is_empty()).count();

        let (ahead, behind) = if has_remote {
            let _ = self.git(&["fetch", "--quiet"]);
            let log_ahead = self.git(&["rev-list", "--count", "@{u}..HEAD"]).unwrap_or_default();
            let log_behind = self.git(&["rev-list", "--count", "HEAD..@{u}"]).unwrap_or_default();
            (
                log_ahead.trim().parse().unwrap_or(0),
                log_behind.trim().parse().unwrap_or(0),
            )
        } else {
            (0, 0)
        };

        Ok(SyncStatus {
            is_git_repo: true,
            branch,
            has_remote,
            uncommitted,
            ahead,
            behind,
        })
    }

    pub fn snapshot(&self, message: &str) -> crate::error::Result<String> {
        self.ensure_git()?;
        self.git(&["add", "-A"])?;

        let status = self.git(&["status", "--porcelain"])?;
        if status.trim().is_empty() {
            return Ok("Nothing to commit.".into());
        }

        let output = self.git(&["commit", "-m", message])?;
        Ok(output)
    }

    pub fn push(&self) -> crate::error::Result<String> {
        self.ensure_git()?;
        let output = self.git(&["push"])?;
        Ok(if output.trim().is_empty() { "Pushed.".into() } else { output })
    }

    pub fn pull(&self) -> crate::error::Result<String> {
        self.ensure_git()?;
        let output = self.git(&["pull", "--rebase"])?;
        Ok(output)
    }

    pub fn sync_full(&self) -> crate::error::Result<String> {
        self.ensure_git()?;

        let mut log = String::new();

        // Snapshot local changes
        let snap = self.snapshot("vault auto-sync")?;
        log.push_str(&snap);
        log.push('\n');

        let status = self.status()?;
        if !status.has_remote {
            log.push_str("No remote configured. Local snapshot only.\n");
            return Ok(log);
        }

        // Pull remote changes
        match self.pull() {
            Ok(out) => { log.push_str(&out); log.push('\n'); }
            Err(e) => { log.push_str(&format!("Pull failed: {e}\n")); }
        }

        // Push local changes
        match self.push() {
            Ok(out) => { log.push_str(&out); log.push('\n'); }
            Err(e) => { log.push_str(&format!("Push failed: {e}\n")); }
        }

        Ok(log)
    }

    pub fn log(&self, count: usize) -> crate::error::Result<String> {
        self.ensure_git()?;
        self.git(&["log", "--oneline", &format!("-{count}")])
    }

    pub fn diff(&self) -> crate::error::Result<String> {
        self.ensure_git()?;
        self.git(&["diff", "--stat"])
    }

    fn ensure_git(&self) -> crate::error::Result<()> {
        if !self.vault_root.join(".git").exists() {
            return Err(crate::error::VaultError::Other(
                "Not a git repository. Run `rust-vault sync init` first.".into()));
        }
        Ok(())
    }

    fn git(&self, args: &[&str]) -> crate::error::Result<String> {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.vault_root)
            .output()
            .map_err(|e| crate::error::VaultError::Other(format!("git: {e}")))?;

        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(crate::error::VaultError::Other(format!("git error: {stderr}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_non_git_dir() {
        let sync = VaultSync::new(PathBuf::from("/tmp"));
        let status = sync.status().unwrap();
        assert!(!status.is_git_repo);
    }
}
