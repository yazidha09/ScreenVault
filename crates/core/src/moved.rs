//! Following the library when its whole folder moves, as the portable copy does on a USB drive that comes
//! back under another letter, or when it is copied to another computer. Paths are kept in full, so those
//! that were inside the old folder are made to point into the new one.

use crate::db::Db;
use crate::error::Result;
use rusqlite::{params, OptionalExtension};
use std::path::{Path, PathBuf, MAIN_SEPARATOR};

/// Where the folder was the last time, in the `settings` table.
const KEY: &str = "root";

/// Remembers `here` as the library's folder and, if it was somewhere else before, moves every path inside
/// that old folder along: screenshots, imports still waiting, and the folders in the settings. All at once,
/// so that an interruption leaves the library as it was. Returns the old folder if it moved.
pub fn follow(db: &Db, here: &Path) -> Result<Option<PathBuf>> {
    let new = here.to_string_lossy().into_owned();
    db.write(|tx| {
        let old: Option<String> = tx.query_row("SELECT value FROM settings WHERE key = ?1", [KEY], |r| r.get(0)).optional()?;
        let old = old.filter(|old| *old != new);
        if let Some(old) = &old {
            let (from, to) = (format!("{old}{MAIN_SEPARATOR}"), format!("{new}{MAIN_SEPARATOR}"));
            // SQLite counts characters, not bytes.
            let length = from.chars().count() as i64;
            for (table, column) in
                [("screenshots", "file_path"), ("screenshots", "source_path"), ("pending_imports", "path"), ("forgotten_sources", "source_path")]
            {
                tx.execute(
                    &format!("UPDATE {table} SET {column} = ?1 || substr({column}, ?2 + 1) WHERE substr({column}, 1, ?2) = ?3"),
                    params![to, length, from],
                )?;
            }
            let json: Option<String> = tx.query_row("SELECT value FROM settings WHERE key = 'app'", [], |r| r.get(0)).optional()?;
            if let Some(mut value) = json.and_then(|j| serde_json::from_str::<serde_json::Value>(&j).ok()) {
                let mut changed = false;
                let mut repoint = |v: &mut serde_json::Value| {
                    if let Some(p) = v.as_str().and_then(|p| inside(p, old, &new)) {
                        *v = p.into();
                        changed = true;
                    }
                };
                for key in ["storageDir", "cacheDir"] {
                    if let Some(v) = value.get_mut(key) {
                        repoint(v);
                    }
                }
                if let Some(folders) = value.get_mut("watchedFolders").and_then(|f| f.as_array_mut()) {
                    folders.iter_mut().for_each(&mut repoint);
                }
                if changed {
                    tx.execute("UPDATE settings SET value = ?1 WHERE key = 'app'", [value.to_string()])?;
                }
            }
        }
        tx.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)", [KEY, &new])?;
        Ok(old.map(PathBuf::from))
    })
}

/// `path` moved from `old` to `new`, if it is `old` itself or inside it.
fn inside(path: &str, old: &str, new: &str) -> Option<String> {
    if path == old {
        return Some(new.to_owned());
    }
    let rest = path.strip_prefix(old)?.strip_prefix(MAIN_SEPARATOR)?;
    Some(format!("{new}{MAIN_SEPARATOR}{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_paths_inside_the_folder_move() {
        let s = MAIN_SEPARATOR;
        let old = format!("E:{s}ScreenVault{s}Data");
        let new = format!("F:{s}Tools{s}SV{s}Data");
        assert_eq!(inside(&old, &old, &new).as_deref(), Some(new.as_str()));
        assert_eq!(inside(&format!("{old}{s}Screenshots"), &old, &new), Some(format!("{new}{s}Screenshots")));
        assert_eq!(inside(&format!("{old}2{s}Screenshots"), &old, &new), None, "a folder that only starts the same");
        assert_eq!(inside(&format!("C:{s}Pictures"), &old, &new), None);
    }
}
