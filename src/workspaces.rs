//! Workspaces: named window layouts kept in the vault's settings folder
//! (`.rust-vault/workspaces.json`), so they travel with the vault. The page decides what a
//! layout holds (open tabs, the split pane, the sidebars); this module stores it, checks
//! names and keeps track of the workspace in use.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

/// A layout larger than this is refused (a layout is a few hundred bytes).
const MAX_LAYOUT: usize = 256 * 1024;
const MAX_COUNT: usize = 100;

fn file(root: &Path) -> PathBuf {
    root.join(crate::config::CONFIG_DIR).join("workspaces.json")
}

/// `{"active": name or "", "workspaces": {name: layout}}`, empty when nothing was saved.
pub fn load(root: &Path) -> Value {
    let v: Value = std::fs::read_to_string(file(root)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
    let ws = v.get("workspaces").and_then(Value::as_object).cloned().unwrap_or_default();
    let active = v.get("active").and_then(Value::as_str).filter(|a| ws.contains_key(*a)).unwrap_or("").to_string();
    json!({"active": active, "workspaces": ws})
}

fn store(root: &Path, v: &Value) -> Result<(), String> {
    let f = file(root);
    if let Some(d) = f.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
    let tmp = f.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(v).unwrap()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &f).map_err(|e| e.to_string())
}

/// A workspace name: trimmed, 1 to 80 characters, no control characters.
pub fn clean_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() { return Err("Give the workspace a name.".into()); }
    if n.chars().count() > 80 { return Err("Workspace names can be at most 80 characters.".into()); }
    if n.chars().any(char::is_control) { return Err("Workspace names cannot contain control characters.".into()); }
    Ok(n.to_string())
}

fn parts(root: &Path) -> (String, Map<String, Value>) {
    let v = load(root);
    (v["active"].as_str().unwrap_or("").to_string(), v["workspaces"].as_object().cloned().unwrap_or_default())
}

/// Saves `layout` (a JSON object) under `name`, replacing one of that name, and makes it active.
pub fn save(root: &Path, name: &str, layout: &str) -> Result<Value, String> {
    let name = clean_name(name)?;
    if layout.len() > MAX_LAYOUT { return Err("That layout is too large to save.".into()); }
    let lv: Value = serde_json::from_str(layout).map_err(|_| "The layout is not valid JSON.".to_string())?;
    if !lv.is_object() { return Err("The layout must be a JSON object.".into()); }
    let (_, mut ws) = parts(root);
    if !ws.contains_key(&name) && ws.len() >= MAX_COUNT { return Err(format!("A vault can keep at most {MAX_COUNT} workspaces.")); }
    ws.insert(name.clone(), lv);
    let v = json!({"active": name, "workspaces": ws});
    store(root, &v)?;
    Ok(v)
}

pub fn delete(root: &Path, name: &str) -> Result<Value, String> {
    let (active, mut ws) = parts(root);
    if ws.remove(name.trim()).is_none() { return Err("No workspace has that name.".into()); }
    let active = if active == name.trim() { String::new() } else { active };
    let v = json!({"active": active, "workspaces": ws});
    store(root, &v)?;
    Ok(v)
}

pub fn rename(root: &Path, old: &str, new: &str) -> Result<Value, String> {
    let new = clean_name(new)?;
    let (active, ws) = parts(root);
    let old = old.trim();
    if !ws.contains_key(old) { return Err("No workspace has that name.".into()); }
    if old != new && ws.contains_key(&new) { return Err(format!("A workspace called “{new}” already exists.")); }
    // Rebuild the map so the renamed entry keeps its place in the list.
    let ws: Map<String, Value> = ws.into_iter().map(|(k, v)| if k == old { (new.clone(), v) } else { (k, v) }).collect();
    let active = if active == old { new } else { active };
    let v = json!({"active": active, "workspaces": ws});
    store(root, &v)?;
    Ok(v)
}

/// Marks `name` as the workspace in use (empty clears it).
pub fn set_active(root: &Path, name: &str) -> Result<Value, String> {
    let (_, ws) = parts(root);
    let name = name.trim();
    if !name.is_empty() && !ws.contains_key(name) { return Err("No workspace has that name.".into()); }
    let v = json!({"active": name, "workspaces": ws});
    store(root, &v)?;
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rv-ws-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn save_load_rename_delete() {
        let d = tmp("cycle");
        assert_eq!(load(&d)["active"], "");
        save(&d, "  Writing ", r#"{"tabs":["A.md"]}"#).unwrap();
        save(&d, "Research", r#"{"tabs":[]}"#).unwrap();
        let v = load(&d);
        assert_eq!(v["active"], "Research");
        assert_eq!(v["workspaces"]["Writing"]["tabs"][0], "A.md");
        assert!(rename(&d, "Writing", "Research").is_err());
        let v = rename(&d, "Writing", "Drafting").unwrap();
        assert_eq!(v["workspaces"].as_object().unwrap().keys().collect::<Vec<_>>(), vec!["Drafting", "Research"]);
        let v = delete(&d, "Research").unwrap();
        assert_eq!(v["active"], "");
        assert!(set_active(&d, "Nope").is_err());
        assert_eq!(set_active(&d, "Drafting").unwrap()["active"], "Drafting");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn refuses_bad_names_and_layouts() {
        let d = tmp("bad");
        assert!(save(&d, "   ", "{}").is_err());
        assert!(save(&d, "x\u{7}", "{}").is_err());
        assert!(save(&d, &"n".repeat(81), "{}").is_err());
        assert!(save(&d, "ok", "[1,2]").is_err());
        assert!(save(&d, "ok", "not json").is_err());
        assert!(save(&d, "ok", &format!("{{\"a\":\"{}\"}}", "x".repeat(MAX_LAYOUT))).is_err());
        assert!(save(&d, "ok", "{}").is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_damaged_file_reads_as_empty() {
        let d = tmp("damaged");
        std::fs::create_dir_all(d.join(crate::config::CONFIG_DIR)).unwrap();
        std::fs::write(file(&d), "{oops").unwrap();
        assert_eq!(load(&d), json!({"active": "", "workspaces": {}}));
        let _ = std::fs::remove_dir_all(&d);
    }
}
