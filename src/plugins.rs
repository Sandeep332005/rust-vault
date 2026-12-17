use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub commands: Vec<PluginCommand>,
    #[serde(default)]
    pub hooks: Vec<PluginHook>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginCommand {
    pub name: String,
    pub script: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginHook {
    pub event: String, // "on-create", "on-modify", "on-delete", "on-rename"
    pub script: String,
}

pub struct PluginManager {
    pub plugins: Vec<PluginManifest>,
    plugins_dir: PathBuf,
    vault_root: PathBuf,
}

impl PluginManager {
    pub fn load(vault_root: &Path) -> Self {
        let plugins_dir = vault_root.join(".vault-plugins");
        let mut plugins = Vec::new();

        if plugins_dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&plugins_dir) {
                for entry in entries.flatten() {
                    let manifest_path = entry.path().join("manifest.json");
                    if manifest_path.exists() {
                        if let Ok(data) = std::fs::read_to_string(&manifest_path) {
                            if let Ok(manifest) = serde_json::from_str::<PluginManifest>(&data) {
                                plugins.push(manifest);
                            }
                        }
                    }
                }
            }
        }

        Self { plugins, plugins_dir, vault_root: vault_root.to_path_buf() }
    }

    pub fn list_commands(&self) -> Vec<(String, String, String)> {
        let mut cmds = Vec::new();
        for plugin in &self.plugins {
            for cmd in &plugin.commands {
                cmds.push((
                    format!("{}:{}", plugin.id, cmd.name),
                    cmd.description.clone(),
                    cmd.script.clone(),
                ));
            }
        }
        cmds
    }

    pub fn run_command(&self, plugin_id: &str, command_name: &str, args: &[String]) -> crate::error::Result<String> {
        let plugin = self.plugins.iter()
            .find(|p| p.id == plugin_id)
            .ok_or_else(|| crate::error::VaultError::Other(format!("Plugin not found: {plugin_id}")))?;

        let cmd = plugin.commands.iter()
            .find(|c| c.name == command_name)
            .ok_or_else(|| crate::error::VaultError::Other(format!("Command not found: {command_name}")))?;

        let script_path = self.plugins_dir.join(&plugin.id).join(&cmd.script);
        self.execute_script(&script_path, args)
    }

    pub fn fire_hook(&self, event: &str, env_vars: &HashMap<String, String>) {
        for plugin in &self.plugins {
            for hook in &plugin.hooks {
                if hook.event == event {
                    let script_path = self.plugins_dir.join(&plugin.id).join(&hook.script);
                    let _ = self.execute_script_with_env(&script_path, env_vars);
                }
            }
        }
    }

    pub fn init_plugin(&self, id: &str, name: &str) -> crate::error::Result<PathBuf> {
        let plugin_dir = self.plugins_dir.join(id);
        std::fs::create_dir_all(&plugin_dir)?;

        let manifest = PluginManifest {
            id: id.to_string(),
            name: name.to_string(),
            version: "0.1.0".to_string(),
            description: String::new(),
            commands: vec![PluginCommand {
                name: "hello".to_string(),
                script: "hello.sh".to_string(),
                description: "Example command".to_string(),
            }],
            hooks: Vec::new(),
        };

        let manifest_json = serde_json::to_string_pretty(&manifest)
            .map_err(|e| crate::error::VaultError::Other(e.to_string()))?;
        std::fs::write(plugin_dir.join("manifest.json"), manifest_json)?;

        std::fs::write(plugin_dir.join("hello.sh"),
            "#!/bin/sh\necho \"Hello from plugin: $VAULT_ROOT\"\n")?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(plugin_dir.join("hello.sh"))?.permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(plugin_dir.join("hello.sh"), perms)?;
        }

        Ok(plugin_dir)
    }

    fn execute_script(&self, script_path: &Path, args: &[String]) -> crate::error::Result<String> {
        let env = HashMap::new();
        self.execute_script_with_env_and_args(script_path, &env, args)
    }

    fn execute_script_with_env(&self, script_path: &Path, env: &HashMap<String, String>) -> crate::error::Result<String> {
        self.execute_script_with_env_and_args(script_path, env, &[])
    }

    fn execute_script_with_env_and_args(
        &self,
        script_path: &Path,
        env: &HashMap<String, String>,
        args: &[String],
    ) -> crate::error::Result<String> {
        if !script_path.exists() {
            return Err(crate::error::VaultError::Other(
                format!("Script not found: {}", script_path.display())));
        }

        let mut cmd = Command::new(script_path);
        cmd.current_dir(&self.vault_root)
            .env("VAULT_ROOT", &self.vault_root)
            .args(args);

        for (k, v) in env {
            cmd.env(k, v);
        }

        let output = cmd.output()
            .map_err(|e| crate::error::VaultError::Other(
                format!("Failed to run {}: {e}", script_path.display())))?;

        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(crate::error::VaultError::Other(
                format!("Plugin script failed: {stderr}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_plugin_manager() {
        let mgr = PluginManager::load(Path::new("/tmp/nonexistent-vault"));
        assert!(mgr.plugins.is_empty());
        assert!(mgr.list_commands().is_empty());
    }

    #[test]
    fn manifest_round_trip() {
        let manifest = PluginManifest {
            id: "test".into(),
            name: "Test Plugin".into(),
            version: "1.0.0".into(),
            description: "A test".into(),
            commands: vec![PluginCommand {
                name: "run".into(),
                script: "run.sh".into(),
                description: "Run it".into(),
            }],
            hooks: vec![PluginHook {
                event: "on-create".into(),
                script: "hook.sh".into(),
            }],
        };

        let json = serde_json::to_string(&manifest).unwrap();
        let parsed: PluginManifest = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.id, "test");
        assert_eq!(parsed.commands.len(), 1);
        assert_eq!(parsed.hooks.len(), 1);
    }
}
