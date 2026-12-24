//! Local error journal.
//!
//! Only error categories and technical error messages are written here (engine and
//! player messages, file paths, exit codes). The text the user wants to hear is never
//! written to the journal, and nothing is sent anywhere.

use crate::config::home_dir;
use crate::error::{ErrorCategory, VoiceError, VoiceResult};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The journal is rotated to `<name>.1` when it grows beyond this size.
const MAX_JOURNAL_BYTES: u64 = 1024 * 1024;
/// Longest detail kept for one entry.
const MAX_DETAIL_CHARS: usize = 2000;

/// `$XDG_STATE_HOME/nexoravoice/nexoravoice.log`, or `~/.local/state/...` by default.
pub fn journal_path() -> VoiceResult<PathBuf> {
    let base = match std::env::var_os("XDG_STATE_HOME") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => home_dir()?.join(".local").join("state"),
    };
    Ok(base.join("nexoravoice").join("nexoravoice.log"))
}

/// Appends one entry for `category` to the default journal and returns its path.
pub fn append_error(category: ErrorCategory, detail: &str) -> VoiceResult<PathBuf> {
    let path = journal_path()?;
    append_error_to(&path, category, detail)?;
    Ok(path)
}

/// Appends one entry for `err` if its category is journaled. Returns the journal path.
pub fn journal_error(err: &VoiceError) -> Option<PathBuf> {
    let category = err.category();
    if !category.is_journaled() {
        return None;
    }
    append_error(category, &err.to_string()).ok()
}

pub fn append_error_to(path: &Path, category: ErrorCategory, detail: &str) -> VoiceResult<()> {
    let io_err = |context: &str, e: std::io::Error| VoiceError::Io {
        context: context.to_string(),
        message: e.to_string(),
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| io_err("Не удалось создать папку журнала", e))?;
    }
    let too_big = fs::metadata(path)
        .map(|m| m.len() > MAX_JOURNAL_BYTES)
        .unwrap_or(false);
    if too_big {
        let _ = fs::rename(path, path.with_extension("log.1"));
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // One journal line per entry: multi-line details are joined with " | ".
    let joined = detail
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" | ");
    let detail: String = joined.chars().take(MAX_DETAIL_CHARS).collect();
    let line = format!("[{stamp}] {category:?}: {detail}\n");
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| io_err("Не удалось открыть журнал", e))?;
    file.write_all(line.as_bytes())
        .map_err(|e| io_err("Не удалось записать журнал", e))
}
