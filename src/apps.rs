use fuzzy_matcher::FuzzyMatcher as _;
use fuzzy_matcher::skim::SkimMatcherV2;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::modules::{CommandSpec, resolve_terminal};

/// One desktop application parsed from a `.desktop` file.
#[derive(Debug, Clone)]
pub struct DesktopApp {
    /// Desktop file id (file stem), used for deduplication.
    pub id: String,
    pub name: String,
    pub generic_name: String,
    pub exec: Vec<String>,
    pub terminal: bool,
    /// Lowercase haystack used for matching.
    pub search: String,
    /// Icon name or absolute path from `Icon=`, empty when none declared.
    pub icon_name: String,
}

impl DesktopApp {
    /// Launch this application, wrapping it in a terminal when required.
    pub fn command(&self, config: &Config) -> Result<CommandSpec, String> {
        if self.exec.is_empty() {
            return Err(format!("`{}` has an empty Exec line", self.name));
        }

        let mut program = self.exec[0].clone();
        let mut args = self.exec[1..].to_vec();

        if self.terminal {
            let terminal = resolve_terminal(config);
            let mut split = terminal.split_whitespace();
            let terminal_program = split.next().unwrap_or("ghostty").to_owned();
            let mut terminal_args: Vec<String> = split.map(str::to_owned).collect();
            terminal_args.push("-e".to_owned());
            terminal_args.push(program);
            terminal_args.extend(args);
            program = terminal_program;
            args = terminal_args;
        }

        Ok(CommandSpec {
            program,
            args,
            detached: true,
        })
    }
}

/// A lazily-loaded index of installed desktop applications.
#[derive(Debug, Default)]
pub struct AppIndex {
    apps: Vec<DesktopApp>,
    loaded: bool,
}

impl AppIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.apps = load_desktop_apps();
        self.loaded = true;
    }

    pub fn len(&self) -> usize {
        self.apps.len()
    }

    pub fn apps(&self) -> &[DesktopApp] {
        &self.apps
    }

    pub fn get(&self, index: usize) -> Option<&DesktopApp> {
        self.apps.get(index)
    }

    /// Filter apps by a free-form query. An empty query returns everything.
    pub fn filter(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return (0..self.apps.len()).collect();
        }

        let matcher = SkimMatcherV2::default();
        let mut matches: Vec<(i64, usize)> = self
            .apps
            .iter()
            .enumerate()
            .filter_map(|(index, app)| {
                let name = app.name.to_lowercase();
                let mut score = matcher.fuzzy_match(&name, &query).unwrap_or(i64::MIN);
                score = score.max(matcher.fuzzy_match(&app.search, &query).unwrap_or(i64::MIN));
                if score == i64::MIN {
                    return None;
                }
                // Prefer names that start with the query.
                if name.starts_with(&query) {
                    score = score.saturating_add(10_000);
                }
                Some((score, index))
            })
            .collect();

        matches.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| self.apps[a.1].name.cmp(&self.apps[b.1].name))
        });
        matches.into_iter().map(|(_, index)| index).collect()
    }
}

fn load_desktop_apps() -> Vec<DesktopApp> {
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut apps = Vec::new();

    for directory in application_dirs() {
        collect_from_dir(&directory, 0, &mut seen, &mut apps);
    }

    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    apps
}

fn application_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    if let Some(home) = env::var_os("HOME") {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local/share/applications"));
        dirs.push(home.join(".local/share/flatpak/exports/share/applications"));
    }
    if let Some(data_home) = env::var_os("XDG_DATA_HOME") {
        dirs.push(PathBuf::from(data_home).join("applications"));
    }

    let data_dirs =
        env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".to_owned());
    for root in data_dirs.split(':').filter(|part| !part.is_empty()) {
        dirs.push(Path::new(root).join("applications"));
    }
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));

    let mut unique = Vec::new();
    for dir in dirs {
        if !unique.contains(&dir) {
            unique.push(dir);
        }
    }
    unique
}

fn collect_from_dir(
    directory: &Path,
    depth: usize,
    seen: &mut HashMap<String, ()>,
    apps: &mut Vec<DesktopApp>,
) {
    if depth > 2 {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };

    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_from_dir(&path, depth + 1, seen, apps);
            continue;
        }
        if path.extension().and_then(|value| value.to_str()) != Some("desktop") {
            continue;
        }

        let Some(id) = path
            .file_stem()
            .and_then(|value| value.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        if seen.contains_key(&id) {
            continue;
        }
        if let Some(app) = parse_desktop_file(&path, &id) {
            seen.insert(id, ());
            apps.push(app);
        }
    }
}

struct DesktopEntry {
    values: HashMap<String, String>,
}

impl DesktopEntry {
    fn parse(text: &str) -> Self {
        let mut values = HashMap::new();
        let mut in_entry = false;

        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                in_entry = line == "[Desktop Entry]";
                continue;
            }
            if !in_entry {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            values.insert(key.trim().to_owned(), value.trim().to_owned());
        }

        Self { values }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// Prefer `Key[en]`, then `Key[en_US]`, then the unlocalised `Key`.
    fn localized(&self, key: &str) -> Option<&str> {
        for candidate in ["en", "en_US", "en_GB"] {
            let full = format!("{key}[{candidate}]");
            if let Some(value) = self.values.get(&full)
                && !value.is_empty()
            {
                return Some(value);
            }
        }
        self.get(key).filter(|value| !value.is_empty())
    }

    fn truthy(&self, key: &str) -> bool {
        self.get(key)
            .is_some_and(|value| value.eq_ignore_ascii_case("true"))
    }

    fn has_desktop(&self) -> bool {
        if self.truthy("Hidden") || self.truthy("NoDisplay") {
            return false;
        }
        if let Some(entry_type) = self.get("Type")
            && !entry_type.is_empty()
            && !entry_type.eq_ignore_ascii_case("Application")
        {
            return false;
        }
        if let Some(only) = self.get("OnlyShowIn")
            && !only.is_empty()
            && !session_matches(only)
        {
            return false;
        }
        if let Some(not_show) = self.get("NotShowIn")
            && !not_show.is_empty()
            && session_matches(not_show)
        {
            return false;
        }
        true
    }
}

fn session_matches(list: &str) -> bool {
    let current = env::var("XDG_CURRENT_DESKTOP")
        .or_else(|_| env::var("DESKTOP_SESSION"))
        .unwrap_or_default()
        .to_uppercase();
    if current.is_empty() {
        return false;
    }
    list.split(';').any(|entry| {
        let entry = entry.trim().to_uppercase();
        !entry.is_empty() && (entry == current || current.split(':').any(|part| part == entry))
    })
}

fn parse_desktop_file(path: &Path, id: &str) -> Option<DesktopApp> {
    let text = fs::read_to_string(path).ok()?;
    let entry = DesktopEntry::parse(&text);
    if !entry.has_desktop() {
        return None;
    }

    let name = entry.localized("Name")?.trim().to_owned();
    if name.is_empty() {
        return None;
    }
    let exec = parse_exec(entry.get("Exec")?);
    if exec.is_empty() {
        return None;
    }

    let generic_name = entry.localized("GenericName").unwrap_or("").to_owned();
    let categories = entry.get("Categories").unwrap_or("").to_owned();
    let keywords = entry.get("Keywords").unwrap_or("").to_owned();
    let terminal = entry.truthy("Terminal");

    let search = format!(
        "{} {} {} {}",
        name.to_lowercase(),
        generic_name.to_lowercase(),
        categories.to_lowercase(),
        keywords.to_lowercase()
    );

    Some(DesktopApp {
        id: id.to_owned(),
        name,
        generic_name,
        exec,
        terminal,
        search,
        icon_name: entry.get("Icon").unwrap_or("").trim().to_owned(),
    })
}

/// Split a desktop `Exec` value into arguments and drop field codes.
fn parse_exec(exec: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut has_token = false;
    let mut chars = exec.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '\'' if !in_double => {
                in_single = !in_single;
                has_token = true;
            }
            '"' if !in_single => {
                in_double = !in_double;
                has_token = true;
            }
            '\\' if !in_single => {
                if let Some(next) = chars.next() {
                    current.push(next);
                    has_token = true;
                }
            }
            c if c.is_whitespace() && !in_single && !in_double => {
                if has_token {
                    tokens.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        tokens.push(current);
    }

    tokens
        .into_iter()
        .filter(|token| !is_field_code(token))
        .map(|token| token.replace("%%", "%"))
        .filter(|token| !token.is_empty())
        .collect()
}

fn is_field_code(token: &str) -> bool {
    matches!(
        token,
        "%f" | "%F" | "%u" | "%U" | "%d" | "%D" | "%n" | "%N" | "%i" | "%c" | "%k" | "%v" | "%m"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_exec_arguments() {
        let tokens = parse_exec("\"/usr/bin/firefox\" --new-window %u");
        assert_eq!(tokens, vec!["/usr/bin/firefox", "--new-window"]);
    }

    #[test]
    fn strips_field_codes() {
        assert_eq!(
            parse_exec("nvim %F"),
            vec!["nvim"],
            "field codes should be removed"
        );
    }

    #[test]
    fn handles_desktop_entry_sections() {
        let entry = DesktopEntry::parse(
            "[Desktop Entry]\nName=Firefox\nExec=firefox %u\n[Desktop Action new]\nName=New\n",
        );
        assert_eq!(entry.get("Name"), Some("Firefox"));
        assert_eq!(entry.get("Exec"), Some("firefox %u"));
    }
}
