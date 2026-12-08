//! Persistent history of submitted prompts, used for zsh-style
//! autosuggestions (ghost text completing what the user typed before).
//!
//! The file holds one entry per line, most recent first. Recording is
//! best-effort: any I/O problem simply means no suggestion next time.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Maximum number of entries kept (and therefore loaded).
pub const MAX_HISTORY_ENTRIES: usize = 1000;

#[derive(Debug, Clone, Default)]
pub struct History {
    /// Newest first.
    entries: Vec<String>,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    /// Load history from `path` (most-recent-first format). A missing or
    /// unreadable file yields an empty history.
    pub fn load_from(path: &Path) -> Self {
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut entries: Vec<String> = Vec::new();
        for line in text.lines() {
            let entry = line.trim();
            if entry.is_empty() || entries.iter().any(|seen| seen == entry) {
                continue;
            }
            entries.push(entry.to_owned());
            if entries.len() >= MAX_HISTORY_ENTRIES {
                break;
            }
        }
        Self { entries }
    }

    /// Load from the default history path, if one can be determined.
    pub fn load_default() -> (Self, Option<PathBuf>) {
        match default_path() {
            Some(path) => (Self::load_from(&path), Some(path)),
            None => (Self::default(), None),
        }
    }

    /// Record a submitted prompt: it becomes the newest entry (duplicates
    /// are moved to the front rather than stored twice) and is written
    /// back to `path` when one is given. Empty/whitespace-only and
    /// multi-line entries are ignored. Returns whether anything changed.
    pub fn record(&mut self, entry: &str, path: Option<&Path>) -> bool {
        let entry = entry.trim();
        if entry.is_empty() || entry.contains(['\n', '\r']) {
            return false;
        }
        self.entries.retain(|seen| seen != entry);
        self.entries.insert(0, entry.to_owned());
        self.entries.truncate(MAX_HISTORY_ENTRIES);
        if let Some(path) = path {
            let _ = self.save_to(path);
        }
        true
    }

    /// Convenience: load the default history, record `entry`, save.
    /// Used by the one-shot CLI dispatch path.
    pub fn record_default(entry: &str) {
        let Some(path) = default_path() else {
            return;
        };
        let mut history = Self::load_from(&path);
        history.record(entry, Some(&path));
    }

    fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut text = String::new();
        for entry in &self.entries {
            text.push_str(entry);
            text.push('\n');
        }
        // Write to a sibling temp file then rename, so an interrupted
        // write cannot leave a truncated history behind.
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, path)
    }

    /// The most recent entry that starts with `prefix` (case-insensitively)
    /// and is strictly longer than it — i.e. a ghost completion for the
    /// text typed so far. Exact matches yield `None` (nothing to add).
    pub fn suggest(&self, prefix: &str) -> Option<&str> {
        if prefix.trim().is_empty() {
            return None;
        }
        let needle = prefix.to_lowercase();
        let needle_chars = prefix.chars().count();
        self.entries
            .iter()
            .find(|entry| {
                entry.chars().count() > needle_chars && entry.to_lowercase().starts_with(&needle)
            })
            .map(String::as_str)
    }
}

/// Where the history file lives:
/// `$NIMENU_HISTORY` → `$XDG_STATE_HOME/nimenu/history` →
/// `~/.local/state/nimenu/history`. `None` when no home is known.
pub fn default_path() -> Option<PathBuf> {
    if let Ok(value) = env::var("NIMENU_HISTORY")
        && !value.trim().is_empty()
    {
        return Some(PathBuf::from(value));
    }
    if let Ok(value) = env::var("XDG_STATE_HOME")
        && !value.trim().is_empty()
    {
        return Some(PathBuf::from(value).join("nimenu/history"));
    }
    let home = env::var_os("HOME").filter(|home| !home.is_empty())?;
    Some(PathBuf::from(home).join(".local/state/nimenu/history"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history(entries: &[&str]) -> History {
        History {
            entries: entries.iter().map(|entry| entry.to_string()).collect(),
        }
    }

    #[test]
    fn suggests_most_recent_prefix_match() {
        let history = history(&["gg rust macros", "gg rust", "app firefox"]);
        assert_eq!(history.suggest("gg ru"), Some("gg rust macros"));
        assert_eq!(history.suggest("app fi"), Some("app firefox"));
    }

    #[test]
    fn suggest_is_case_insensitive_but_requires_more_text() {
        let history = history(&["GG Rust"]);
        assert_eq!(history.suggest("gg r"), Some("GG Rust"));
        assert_eq!(
            history.suggest("GG Rust"),
            None,
            "exact match suggests nothing"
        );
        assert_eq!(history.suggest(""), None);
        assert_eq!(history.suggest("   "), None);
        assert_eq!(history.suggest("nomatch"), None);
    }

    #[test]
    fn record_dedups_and_moves_to_front() {
        let mut history = history(&["one", "two", "three"]);
        assert!(history.record("two", None));
        assert_eq!(history.entries, ["two", "one", "three"]);
        assert!(history.record(" four ", None), "entries are trimmed");
        assert_eq!(history.entries[0], "four");
        assert!(!history.record("   ", None));
        assert!(
            !history.record("a\nb", None),
            "multi-line entries are ignored"
        );
    }

    #[test]
    fn record_caps_entries() {
        let mut history = History::new();
        for i in 0..(MAX_HISTORY_ENTRIES + 50) {
            history.record(&format!("entry {i}"), None);
        }
        assert_eq!(history.entries.len(), MAX_HISTORY_ENTRIES);
        assert_eq!(
            history.entries[0],
            format!("entry {}", MAX_HISTORY_ENTRIES + 49)
        );
    }

    #[test]
    fn round_trips_through_a_file() {
        let root = std::env::temp_dir().join(format!("nimenu-history-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let path = root.join("state/nimenu/history");

        let mut history = History::load_from(&path);
        assert!(history.entries.is_empty(), "missing file loads as empty");
        history.record("gg rust", Some(&path));
        history.record("po reboot", Some(&path));

        let loaded = History::load_from(&path);
        assert_eq!(loaded.entries, ["po reboot", "gg rust"]);
        assert_eq!(loaded.suggest("gg r"), Some("gg rust"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn load_skips_blank_lines_and_duplicates() {
        let root = std::env::temp_dir().join(format!("nimenu-history-load-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join("history");
        fs::write(&path, "one\n\n two \ntwo\n").unwrap();
        let loaded = History::load_from(&path);
        assert_eq!(loaded.entries, ["one", "two"]);
        let _ = fs::remove_dir_all(&root);
    }
}
