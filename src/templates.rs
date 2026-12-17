use std::path::Path;

use regex::Regex;

use crate::error::{Result, VaultError};

pub fn load_template(vault_root: &Path, templates_folder: &str, template_name: &str) -> Result<String> {
    let mut path = vault_root.join(templates_folder).join(template_name);
    if path.extension().is_none() {
        path.set_extension("md");
    }
    std::fs::read_to_string(&path)
        .map_err(|_| VaultError::FileNotFound(path))
}

pub fn list_templates(vault_root: &Path, templates_folder: &str) -> Vec<String> {
    let dir = vault_root.join(templates_folder);
    let Ok(entries) = std::fs::read_dir(&dir) else { return vec![] };
    entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "md"))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

pub fn expand_template(content: &str, title: &str) -> String {
    let now = chrono_now();
    let result = content.to_string();

    let result = result.replace("{{title}}", title);
    let result = result.replace("{{date}}", &now.0);
    let result = result.replace("{{time}}", &now.1);

    let re = Regex::new(r"\{\{date:([^}]+)\}\}").unwrap();
    let result = re.replace_all(&result, |caps: &regex::Captures| {
        format_date(&caps[1])
    });

    result.into_owned()
}

fn chrono_now() -> (String, String) {
    let now = std::time::SystemTime::now();
    let since_epoch = now.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = since_epoch.as_secs() as i64;

    let days = secs / 86400;
    let time_of_day = secs % 86400;
    let hours = time_of_day / 3600;
    let minutes = (time_of_day % 3600) / 60;

    let (year, month, day) = days_to_ymd(days + 719468);

    let date = format!("{year:04}-{month:02}-{day:02}");
    let time = format!("{hours:02}:{minutes:02}");
    (date, time)
}

fn format_date(fmt: &str) -> String {
    let (date, time) = chrono_now();
    let parts: Vec<&str> = date.split('-').collect();
    let time_parts: Vec<&str> = time.split(':').collect();
    if parts.len() < 3 { return date; }

    fmt.replace("%Y", parts[0])
        .replace("%m", parts[1])
        .replace("%d", parts[2])
        .replace("%H", time_parts.get(0).unwrap_or(&"00"))
        .replace("%M", time_parts.get(1).unwrap_or(&"00"))
}

fn days_to_ymd(day_count: i64) -> (i64, u32, u32) {
    let era = if day_count >= 0 { day_count } else { day_count - 146096 } / 146097;
    let doe = (day_count - era * 146097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_basic_variables() {
        let tpl = "# {{title}}\n\nCreated: {{date}} at {{time}}";
        let result = expand_template(tpl, "My Note");
        assert!(result.starts_with("# My Note\n"));
        assert!(result.contains("Created: "));
        assert!(!result.contains("{{"));
    }

    #[test]
    fn expand_date_format() {
        let tpl = "Date: {{date:%Y/%m/%d}}";
        let result = expand_template(tpl, "test");
        assert!(!result.contains("{{"));
        assert!(result.contains("/"));
    }

    #[test]
    fn no_variables_passthrough() {
        let tpl = "Plain text with no variables";
        assert_eq!(expand_template(tpl, "x"), tpl);
    }
}
