//! Where files live on disk. Nothing here ever overwrites or permanently deletes a user's file.

use crate::error::{invalid, Result};
use chrono::{Datelike, Local, NaiveDate, TimeZone};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

pub fn thumbnail_path(cache_dir: &Path, id: i64) -> PathBuf {
    cache_dir.join("thumbnails").join(format!("{:02x}", id & 0xff)).join(format!("{id}.jpg"))
}

/// Folder for an image captured at `ms`: `<storage>/2026/03`.
pub fn month_dir(storage: &Path, ms: i64) -> PathBuf {
    let d = Local.timestamp_millis_opt(ms).earliest().unwrap_or_else(Local::now);
    storage.join(format!("{:04}", d.year())).join(format!("{:02}", d.month()))
}

/// Atomically claims `dir/name`, or `dir/name (2)` and so on, by creating an empty file.
pub fn claim_name(dir: &Path, name: &str) -> Result<(PathBuf, File)> {
    std::fs::create_dir_all(dir)?;
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    let ext = p.extension().and_then(|s| s.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    let mut n = 1;
    loop {
        let path = dir.join(if n == 1 { format!("{stem}{ext}") } else { format!("{stem} ({n}){ext}") });
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e.into()),
        }
    }
}

/// Makes user text safe as a Windows file name, ending in `.ext`.
pub fn clean_file_name(name: &str, ext: &str) -> Result<String> {
    let name = name.trim();
    let suffix = format!(".{ext}");
    let cut = name.len().saturating_sub(suffix.len());
    let stem = match name.get(cut..) {
        Some(end) if end.eq_ignore_ascii_case(&suffix) => &name[..cut],
        _ => name,
    };
    let stem: String = stem
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .take(150)
        .collect();
    let stem = stem.trim_matches(['.', ' ']);
    if stem.is_empty() {
        return invalid("Enter a name.");
    }
    let base = stem.split('.').next().unwrap_or("").to_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.chars().count() == 4 && (base.starts_with("COM") || base.starts_with("LPT")));
    Ok(format!("{}{stem}{suffix}", if reserved { "_" } else { "" }))
}

/// Reads the date from names such as `Screenshot 2026-03-14 091500.png` or `IMG_20260314_091500.jpg`.
pub fn date_from_name(name: &str) -> Option<i64> {
    let b = name.as_bytes();
    let num = |from: usize, len: usize| -> Option<u32> {
        let s = b.get(from..from + len)?;
        if !s.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(s).ok()?.parse().ok()
    };
    let sep = |i: usize| b.get(i).is_some_and(|c| b"-_. ".contains(c));
    for i in 0..b.len() {
        if i > 0 && b[i - 1].is_ascii_digit() {
            continue;
        }
        let Some(year) = num(i, 4).filter(|y| (1990..2100).contains(y)) else { continue };
        let step = usize::from(sep(i + 4));
        let (m, d) = (i + 4 + step, i + 6 + 2 * step);
        if step == 1 && !sep(m + 2) {
            continue;
        }
        let date = num(m, 2).zip(num(d, 2)).and_then(|(m, d)| NaiveDate::from_ymd_opt(year as i32, m, d));
        let Some(date) = date else { continue };
        // Only trusted with a full time; otherwise the file's own timestamp is more precise.
        let mut t = d + 2;
        while b.get(t).is_some_and(|c| b"-_ Tat".contains(c)) {
            t += 1;
        }
        let gap = usize::from(sep(t + 2));
        let time = date.and_hms_opt(num(t, 2)?, num(t + 2 + gap, 2)?, num(t + 4 + 2 * gap, 2)?)?;
        return Local.from_local_datetime(&time).earliest().map(|x| x.timestamp_millis());
    }
    None
}

pub fn system_time_ms(t: std::time::SystemTime) -> i64 {
    chrono::DateTime::<chrono::Utc>::from(t).timestamp_millis()
}

/// True for a cloud placeholder whose content would have to be downloaded first.
#[cfg(windows)]
pub fn is_cloud_only(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    meta.file_attributes() & (OFFLINE | RECALL_ON_DATA_ACCESS) != 0
}
#[cfg(not(windows))]
pub fn is_cloud_only(_: &std::fs::Metadata) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_from_common_names() {
        let at = |s| Local.with_ymd_and_hms(2026, 3, 14, 9, 15, s).unwrap().timestamp_millis();
        assert_eq!(date_from_name("Screenshot 2026-03-14 091500.png"), Some(at(0)));
        assert_eq!(date_from_name("IMG_20260314_091501.jpg"), Some(at(1)));
        assert_eq!(date_from_name("Screen Shot 2026-03-14 at 09.15.02.png"), Some(at(2)));
        for none in [
            "invoice 20261.png",
            "2026-13-40 101010.png",
            "Screenshot (12).png",
            "x1920x1080.png",
            "2026-03-14.png",
        ] {
            assert_eq!(date_from_name(none), None, "{none}");
        }
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(clean_file_name(" a/b:c?.PNG", "png").unwrap(), "a_b_c_.png");
        assert_eq!(clean_file_name("con", "png").unwrap(), "_con.png");
        assert_eq!(clean_file_name("../../evil", "png").unwrap(), "_.._evil.png");
        assert_eq!(clean_file_name("日本", "png").unwrap(), "日本.png");
        assert!(clean_file_name(" .. ", "png").is_err());
    }

    #[test]
    fn claiming_never_overwrites() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.png"), b"precious").unwrap();
        let (p, _) = claim_name(d.path(), "a.png").unwrap();
        assert_eq!(p.file_name().unwrap(), "a (2).png");
        assert_eq!(std::fs::read(d.path().join("a.png")).unwrap(), b"precious");
    }
}
