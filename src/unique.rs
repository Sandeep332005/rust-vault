//! Unique note creator: names a new note from the time it was made, with a date format such
//! as `YYYYMMDDHHmm`, and saves it in a chosen folder. The page sends its local time, since
//! the time zone belongs to the person, not the server.
//!
//! Also saves recordings and other attachments sent from the page as raw bytes.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl LocalTime {
    /// `YYYY-MM-DDTHH:MM:SS` (a trailing fraction or zone is ignored).
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let (d, t) = s.split_once('T').or_else(|| s.split_once(' '))?;
        let mut dp = d.split('-');
        let year = dp.next()?.parse().ok()?;
        let month = dp.next()?.parse().ok()?;
        let day = dp.next()?.parse().ok()?;
        let mut tp = t.split(':');
        let hour = tp.next()?.parse().ok()?;
        let minute = tp.next()?.parse().ok()?;
        let second = tp.next().map(|x| x.chars().take_while(char::is_ascii_digit).collect::<String>()).and_then(|x| x.parse().ok()).unwrap_or(0);
        let lt = LocalTime { year, month, day, hour, minute, second };
        let max_day = match month { 1 | 3 | 5 | 7 | 8 | 10 | 12 => 31, 4 | 6 | 9 | 11 => 30, 2 if leap(year) => 29, 2 => 28, _ => 0 };
        (day >= 1 && day <= max_day && hour < 24 && minute < 60 && second < 61).then_some(lt)
    }

    /// 0 = Sunday.
    fn weekday(&self) -> usize {
        // Sakamoto's method.
        const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let y = if self.month < 3 { self.year - 1 } else { self.year };
        ((y + y / 4 - y / 100 + y / 400 + T[(self.month - 1) as usize] + self.day as i32).rem_euclid(7)) as usize
    }
}

fn leap(y: i32) -> bool { (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 }

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Formats `t` with Moment-style tokens: YYYY YY MMMM MMM MM M DD D dddd ddd HH H hh h mm ss
/// A a, and [literal text].
pub fn format(fmt: &str, t: &LocalTime) -> String {
    const TOKENS: [&str; 19] = ["YYYY", "YY", "MMMM", "MMM", "MM", "M", "DD", "D", "dddd", "ddd", "HH", "H", "hh", "h", "mm", "ss", "A", "a", "m"];
    let h12 = if t.hour % 12 == 0 { 12 } else { t.hour % 12 };
    let mut out = String::new();
    let mut rest = fmt;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('[') {
            if let Some(end) = r.find(']') { out.push_str(&r[..end]); rest = &r[end + 1..]; continue; }
        }
        if let Some(tok) = TOKENS.iter().find(|tk| rest.starts_with(**tk)) {
            let v = match *tok {
                "YYYY" => format!("{:04}", t.year),
                "YY" => format!("{:02}", t.year.rem_euclid(100)),
                "MMMM" => MONTHS[(t.month - 1) as usize].to_string(),
                "MMM" => MONTHS[(t.month - 1) as usize][..3].to_string(),
                "MM" => format!("{:02}", t.month),
                "M" => t.month.to_string(),
                "DD" => format!("{:02}", t.day),
                "D" => t.day.to_string(),
                "dddd" => DAYS[t.weekday()].to_string(),
                "ddd" => DAYS[t.weekday()][..3].to_string(),
                "HH" => format!("{:02}", t.hour),
                "H" => t.hour.to_string(),
                "hh" => format!("{:02}", h12),
                "h" => h12.to_string(),
                "mm" => format!("{:02}", t.minute),
                "m" => t.minute.to_string(),
                "ss" => format!("{:02}", t.second),
                "A" => (if t.hour < 12 { "AM" } else { "PM" }).to_string(),
                _ => (if t.hour < 12 { "am" } else { "pm" }).to_string(),
            };
            out.push_str(&v);
            rest = &rest[tok.len()..];
            continue;
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The note's file name (without `.md`): the formatted time with characters that cannot be
/// in a file name replaced by `-`.
pub fn file_name(fmt: &str, t: &LocalTime) -> String {
    let fmt = if fmt.trim().is_empty() { "YYYYMMDDHHmm" } else { fmt };
    let raw = format(fmt, t);
    let clean: String = raw.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']') || c.is_control() { '-' } else { c }).collect();
    let clean = clean.trim().trim_start_matches('.').to_string();
    if clean.is_empty() { "Untitled".into() } else { clean }
}

/// File types the page may upload as attachments (audio recordings).
pub const ATTACHMENT_EXTS: &[&str] = &["webm", "ogg", "m4a", "mp3", "wav", "mp4", "flac"];

/// Saves `bytes` at `rel` inside `root` without overwriting: an existing name gets " 1",
/// " 2"… added. Returns the vault-relative path it was saved at.
pub fn save_attachment(root: &Path, rel: &str, bytes: &[u8]) -> Result<String, String> {
    let rel = rel.trim_matches('/');
    let p = PathBuf::from(rel);
    let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    if !ATTACHMENT_EXTS.contains(&ext.as_str()) { return Err("That type of file cannot be saved here.".into()); }
    if bytes.is_empty() { return Err("The recording is empty.".into()); }
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("Recording").to_string();
    let dir = p.parent().map(|d| d.to_path_buf()).unwrap_or_default();
    std::fs::create_dir_all(root.join(&dir)).map_err(|e| e.to_string())?;
    let mut n = 0;
    loop {
        let name = if n == 0 { format!("{stem}.{ext}") } else { format!("{stem} {n}.{ext}") };
        let candidate = dir.join(&name);
        // create_new refuses to replace a file that appeared in the meantime.
        match std::fs::OpenOptions::new().write(true).create_new(true).open(root.join(&candidate)) {
            Ok(mut f) => {
                use std::io::Write;
                f.write_all(bytes).map_err(|e| e.to_string())?;
                return Ok(crate::SlashPath::to_slash_lossy(candidate.as_path()).into_owned());
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t() -> LocalTime { LocalTime::parse("2026-12-23T15:07:09").unwrap() }

    #[test]
    fn formats_tokens_and_literals() {
        assert_eq!(format("YYYYMMDDHHmm", &t()), "202612231507");
        assert_eq!(format("dddd D MMMM YY, h:mm a [at] ss", &t()), "Wednesday 23 December 26, 3:07 pm at 09");
        assert_eq!(format("ddd MMM", &LocalTime::parse("2024-02-29 00:00").unwrap()), "Thu Feb");
        assert_eq!(format("hh A", &LocalTime::parse("2024-01-01T00:30:00").unwrap()), "12 AM");
    }

    #[test]
    fn names_are_safe_file_names() {
        assert_eq!(file_name("YYYY-MM-DD HH:mm", &t()), "2026-12-23 15-07");
        assert_eq!(file_name("", &t()), "202612231507");
        assert_eq!(file_name("[../]YYYY", &t()), "-2026");
        assert_eq!(file_name("[...]", &t()), "Untitled");
    }

    #[test]
    fn parse_refuses_impossible_times() {
        assert!(LocalTime::parse("2025-02-29T10:00:00").is_none());
        assert!(LocalTime::parse("2026-13-01T10:00:00").is_none());
        assert!(LocalTime::parse("2026-12-23T24:00:00").is_none());
        assert!(LocalTime::parse("yesterday").is_none());
        assert_eq!(LocalTime::parse("2026-12-23T15:07:09.123Z").unwrap().second, 9);
    }

    #[test]
    fn attachments_never_overwrite() {
        let d = std::env::temp_dir().join(format!("rv-att-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(save_attachment(&d, "rec/Recording.webm", b"one").unwrap(), "rec/Recording.webm");
        assert_eq!(save_attachment(&d, "rec/Recording.webm", b"two").unwrap(), "rec/Recording 1.webm");
        assert_eq!(std::fs::read(d.join("rec/Recording.webm")).unwrap(), b"one");
        assert!(save_attachment(&d, "x.exe", b"MZ").is_err());
        assert!(save_attachment(&d, "x.webm", b"").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
