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

/// A remote the app will accept: https://, ssh:// or scp-style git@host:path, with no spaces,
/// control characters or leading dash (so it can never be read as a git option).
pub fn valid_remote_url(u: &str) -> bool {
    let u = u.trim();
    if u.is_empty() || u.len() > 300 || u.starts_with('-') || u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    if let Some(rest) = u.strip_prefix("https://").or_else(|| u.strip_prefix("ssh://")) {
        let mut parts = rest.splitn(2, '/');
        let host = parts.next().unwrap_or("");
        let path = parts.next().unwrap_or("");
        return !host.is_empty() && !path.trim_matches('/').is_empty();
    }
    // scp-like: user@host:owner/repo(.git)
    match u.split_once(':') {
        Some((left, path)) => left.contains('@') && !left.contains('/') && !path.is_empty() && !path.starts_with('/') && !path.starts_with('-'),
        None => false,
    }
}

/// "https://github.com/owner/repo" for a GitHub remote in any form, to link to it.
pub fn github_web_url(remote: &str) -> Option<String> {
    let r = remote.trim().trim_end_matches(".git");
    let path = r.strip_prefix("https://github.com/")
        .or_else(|| r.strip_prefix("git@github.com:"))
        .or_else(|| r.strip_prefix("ssh://git@github.com/"))?;
    if path.split('/').filter(|p| !p.is_empty()).count() == 2 { Some(format!("https://github.com/{path}")) } else { None }
}

const VAULT_GITIGNORE: &str = "# Local to this computer\n.trash/\n.vault-history/\n.rust-vault/sync.json\n.DS_Store\n";

/// The guided sync used by the app. git runs without prompts: a remote that needs a password
/// the system does not already have fails fast with a message instead of hanging.
impl VaultSync {
    fn git_batch(&self, args: &[&str]) -> crate::error::Result<String> {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.vault_root)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes -o ConnectTimeout=15")
            .output()
            .map_err(|e| crate::error::VaultError::Other(format!("git: {e}")))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        } else {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
            Err(crate::error::VaultError::Other(if err.is_empty() { out } else { err }))
        }
    }

    fn ok(&self, args: &[&str]) -> Option<String> {
        self.git_batch(args).ok().map(|s| s.trim().to_string())
    }

    pub fn git_installed() -> bool {
        Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
    }

    /// Everything the Sync settings page shows. Local only: never contacts the remote.
    pub fn state_json(&self) -> serde_json::Value {
        let installed = Self::git_installed();
        let repo = installed && self.vault_root.join(".git").exists();
        let name = if installed { self.ok(&["config", "user.name"]).unwrap_or_default() } else { String::new() };
        let email = if installed { self.ok(&["config", "user.email"]).unwrap_or_default() } else { String::new() };
        if !repo {
            return serde_json::json!({ "installed": installed, "repo": false, "user_name": name, "user_email": email });
        }
        let branch = self.ok(&["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_default();
        let remote = self.ok(&["remote", "get-url", "origin"]).unwrap_or_default();
        let changes = self.ok(&["status", "--porcelain"]).map(|s| s.lines().filter(|l| !l.is_empty()).count()).unwrap_or(0);
        let upstream = self.ok(&["rev-parse", "--abbrev-ref", "@{u}"]).unwrap_or_default();
        let (ahead, behind) = if upstream.is_empty() { (0, 0) } else {
            let c = self.ok(&["rev-list", "--left-right", "--count", "HEAD...@{u}"]).unwrap_or_default();
            let mut it = c.split_whitespace().map(|n| n.parse::<u64>().unwrap_or(0));
            (it.next().unwrap_or(0), it.next().unwrap_or(0))
        };
        serde_json::json!({
            "installed": true, "repo": true, "branch": branch, "remote": remote,
            "web": github_web_url(&remote), "upstream": upstream, "changes": changes,
            "ahead": ahead, "behind": behind, "user_name": name, "user_email": email,
            "commits": self.recent(8),
        })
    }

    pub fn recent(&self, n: usize) -> Vec<serde_json::Value> {
        let out = self.ok(&["log", &format!("-{n}"), "--format=%h%x1f%s%x1f%cr"]).unwrap_or_default();
        out.lines().filter_map(|l| {
            let mut p = l.split('\u{1f}');
            Some(serde_json::json!({ "hash": p.next()?, "message": p.next()?, "when": p.next()? }))
        }).collect()
    }

    /// Step 1: make the vault a git repository with a first commit. A name and email are
    /// stored for this vault only, when git has none yet.
    pub fn setup(&self, name: &str, email: &str) -> crate::error::Result<String> {
        if !Self::git_installed() {
            return Err(crate::error::VaultError::Other("git is not installed on this computer.".into()));
        }
        // Check the identity before touching the folder, so a refused setup leaves nothing behind.
        let (name, email) = (name.trim(), email.trim());
        let have_name = !self.ok(&["config", "user.name"]).unwrap_or_default().is_empty();
        let have_email = !self.ok(&["config", "user.email"]).unwrap_or_default().is_empty();
        if name.is_empty() && !have_name { return Err(crate::error::VaultError::Other("Enter your name for commits.".into())); }
        if (email.is_empty() && !have_email) || (!email.is_empty() && !email.contains('@')) {
            return Err(crate::error::VaultError::Other("Enter the email for commits.".into()));
        }
        if name.chars().any(char::is_control) || email.chars().any(char::is_control) || name.len() > 100 || email.len() > 200 {
            return Err(crate::error::VaultError::Other("Use a shorter name and email, on one line.".into()));
        }
        if !self.vault_root.join(".git").exists() {
            self.git_batch(&["init", "-q", "-b", "main"])?;
        }
        if !name.is_empty() { self.git_batch(&["config", "user.name", name])?; }
        if !email.is_empty() { self.git_batch(&["config", "user.email", email])?; }
        let ignore = self.vault_root.join(".gitignore");
        if !ignore.exists() { std::fs::write(&ignore, VAULT_GITIGNORE)?; }
        self.git_batch(&["add", "-A"])?;
        if self.ok(&["rev-parse", "--verify", "HEAD"]).is_none() {
            self.git_batch(&["commit", "-q", "--allow-empty", "-m", "Start of the vault"])?;
            return Ok("Created the repository with a first commit.".into());
        }
        Ok("The vault is already a git repository.".into())
    }

    /// Step 2: point "origin" at a repository (an empty one on GitHub, or an existing vault).
    pub fn set_remote(&self, url: &str) -> crate::error::Result<String> {
        self.ensure_git()?;
        let url = url.trim();
        if !valid_remote_url(url) {
            return Err(crate::error::VaultError::Other("That doesn't look like a repository address. Use https://github.com/you/notes.git or git@github.com:you/notes.git".into()));
        }
        if self.ok(&["remote", "get-url", "origin"]).is_some() {
            self.git_batch(&["remote", "set-url", "origin", url])?;
        } else {
            self.git_batch(&["remote", "add", "origin", url])?;
        }
        Ok(format!("Linked to {url}"))
    }

    pub fn remove_remote(&self) -> crate::error::Result<String> {
        self.ensure_git()?;
        self.git_batch(&["remote", "remove", "origin"])?;
        Ok("Unlinked the repository. Your notes and history stay on this computer.".into())
    }

    /// Commit local changes, take the remote's changes (rebasing on top), then push.
    /// A conflicting rebase is aborted, so the vault is left exactly as it was.
    pub fn sync_now(&self) -> crate::error::Result<String> {
        self.ensure_git()?;
        let mut log = Vec::new();
        self.git_batch(&["add", "-A"])?;
        if !self.ok(&["status", "--porcelain"]).unwrap_or_default().is_empty() {
            self.git_batch(&["commit", "-q", "-m", "Sync from Rust Vault"])?;
            log.push("Committed your changes.".to_string());
        }
        if self.ok(&["remote", "get-url", "origin"]).is_none() {
            log.push("Saved locally. Link a GitHub repository to sync it.".into());
            return Ok(log.join("\n"));
        }
        let branch = self.ok(&["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_else(|| "main".into());
        self.git_batch(&["fetch", "-q", "origin"]).map_err(|e| crate::error::VaultError::Other(format!("Couldn't reach the repository: {e}")))?;
        let remote_ref = format!("refs/remotes/origin/{branch}");
        if self.ok(&["rev-parse", "--verify", "-q", &remote_ref]).is_some() {
            let before = self.ok(&["rev-parse", "HEAD"]).unwrap_or_default();
            if let Err(e) = self.git_batch(&["rebase", "-q", &format!("origin/{branch}")]) {
                let files = self.ok(&["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
                let _ = self.git_batch(&["rebase", "--abort"]);
                let list = files.lines().collect::<Vec<_>>().join(", ");
                return Err(crate::error::VaultError::Other(if list.is_empty() {
                    format!("Couldn't combine the changes from GitHub with yours ({e}). Nothing was changed.")
                } else {
                    format!("The same lines changed here and on GitHub in: {list}. Nothing was changed; edit one copy, then sync again.")
                }));
            }
            if self.ok(&["rev-parse", "HEAD"]).unwrap_or_default() != before { log.push("Took the changes from GitHub.".into()); }
        }
        let out = self.git_batch(&["push", "-q", "-u", "origin", "HEAD"])
            .map_err(|e| crate::error::VaultError::Other(format!("Push failed: {e}")))?;
        let _ = out;
        log.push(format!("Pushed to origin/{branch}."));
        Ok(log.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_urls() {
        for ok in ["https://github.com/me/notes.git", "https://github.com/me/notes", "git@github.com:me/notes.git", "ssh://git@github.com/me/notes.git", "https://gitlab.com/g/s/notes.git"] {
            assert!(valid_remote_url(ok), "{ok}");
        }
        for bad in ["", "notes", "-uhttps://x/y", "https://github.com/", "https://x/y z", "git@github.com:/abs", "file:///tmp/x", "/tmp/repo", "ext::sh -c touch% /tmp/pwned"] {
            assert!(!valid_remote_url(bad), "{bad}");
        }
        assert_eq!(github_web_url("git@github.com:me/notes.git").as_deref(), Some("https://github.com/me/notes"));
        assert_eq!(github_web_url("https://github.com/me/notes").as_deref(), Some("https://github.com/me/notes"));
        assert_eq!(github_web_url("https://gitlab.com/me/notes"), None);
    }

    #[test]
    fn guided_sync_round_trip() {
        if !VaultSync::git_installed() { return; }
        let base = std::env::temp_dir().join(format!("rv-sync-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (vault, remote, other) = (base.join("vault"), base.join("remote.git"), base.join("other"));
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(vault.join("A.md"), "one").unwrap();
        assert!(Command::new("git").args(["init", "-q", "--bare", "-b", "main"]).arg(&remote).status().unwrap().success());
        let s = VaultSync::new(vault.clone());
        s.setup("Test", "test@example.com").unwrap();
        assert!(vault.join(".gitignore").exists());
        // A local path isn't accepted from the app; link it directly for the test.
        s.git_batch(&["remote", "add", "origin", remote.to_str().unwrap()]).unwrap();
        assert!(s.sync_now().unwrap().contains("Pushed"));
        let st = s.state_json();
        assert_eq!(st["upstream"], "origin/main");
        assert_eq!(st["changes"], 0);
        // Someone else edits a different note and pushes; we edit ours and sync: both survive.
        assert!(Command::new("git").args(["clone", "-q"]).arg(&remote).arg(&other).status().unwrap().success());
        let o = VaultSync::new(other.clone());
        o.git_batch(&["config", "user.name", "O"]).unwrap();
        o.git_batch(&["config", "user.email", "o@example.com"]).unwrap();
        std::fs::write(other.join("B.md"), "from elsewhere").unwrap();
        o.sync_now().unwrap();
        std::fs::write(vault.join("A.md"), "two").unwrap();
        s.sync_now().unwrap();
        assert_eq!(std::fs::read_to_string(vault.join("B.md")).unwrap(), "from elsewhere");
        // Both sides change the same line: the sync stops and leaves the vault untouched.
        o.git_batch(&["pull", "-q", "--rebase"]).unwrap();
        std::fs::write(other.join("A.md"), "theirs").unwrap();
        o.sync_now().unwrap();
        std::fs::write(vault.join("A.md"), "mine").unwrap();
        let err = s.sync_now().unwrap_err().to_string();
        assert!(err.contains("A.md"), "{err}");
        assert_eq!(std::fs::read_to_string(vault.join("A.md")).unwrap(), "mine");
        assert!(!vault.join(".git/rebase-merge").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn status_non_git_dir() {
        let sync = VaultSync::new(PathBuf::from("/tmp"));
        let status = sync.status().unwrap();
        assert!(!status.is_git_repo);
    }
}
