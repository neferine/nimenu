use serde::Deserialize;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Top-level configuration.
///
/// The module schema intentionally mirrors the predecessor launcher's, so an existing
/// legacy config can be copied over with only additive `icon`/`kind` fields.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct Config {
    pub general: General,
    pub interface: Interface,
    pub window: Window,
    pub modules: Vec<Module>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct General {
    /// Inline viewport height in terminal rows.
    pub height: u16,
    /// Module run when the prompt is empty and no suggestion is selected.
    pub empty_module: String,
    /// Module run when no module prefix matches.
    pub default_module: String,
    /// Module run with Alt+Enter.
    pub alternative_module: String,
    /// Module run with Ctrl+Enter.
    pub control_module: String,
    /// Shell used for module commands, e.g. "sh -c" or "zsh -c".
    pub exec_cmd: String,
    /// Parsed for legacy compatibility. Nimenu currently uses insert mode only.
    pub vi_mode: bool,
    /// Optional terminal command for modules marked `terminal = true`.
    pub terminal_cmd: String,
    /// Key that prints the module cheatsheet (reserved).
    pub cheatsheet_entry: String,
    /// Record submitted prompts in the history file and show zsh-style
    /// ghost-text autosuggestions completing them. The CLI flags
    /// `--autosuggest` / `--no-autosuggest` override this per run.
    pub autosuggest: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Interface {
    /// [top, right, bottom, left]
    pub padding: [u16; 4],
    /// Window background. Rendered explicitly so the palette is terminal-independent.
    pub background_color: String,
    /// Default text colour for the input line.
    pub text_color: String,
    /// Separator between horizontal suggestions.
    pub separator: String,
    pub separator_color: String,
    pub prefix_color: String,
    pub description_color: String,
    pub selection_bg: String,
    pub selection_fg: String,
    pub selection_marker: String,
    pub selection_marker_color: String,
    pub icon_color: String,
    pub hint_color: String,
    pub error_color: String,
    pub empty_text: String,
    /// Show app icons and bang logos next to items (false = text only).
    pub show_icons: bool,
    /// Show the contextual hint on the right of the input line.
    pub show_hint: bool,
    /// Show `selection_marker` before the selected suggestion.
    pub show_selection_marker: bool,
    /// Bold the selected suggestion's text.
    pub selection_bold: bool,
    /// One trailing space after each suggestion (before the separator).
    /// Off gives tight spacing: `google search, app …`.
    pub item_trailing_space: bool,
    /// `"single"` (one row: input left, suggestions right) or
    /// `"double"` (input row, suggestions row below).
    pub layout: String,
    /// Width of the fixed input segment in single layout, in columns.
    /// 0 = automatic (a quarter of the terminal width, minimum 12).
    pub input_width: u16,
    /// Background of the input segment. Empty = `background_color`.
    pub input_bg_color: String,
    /// Optional sign drawn before the input, e.g. `"> "`. Empty for none.
    pub prompt_sign: String,
    pub prompt_sign_color: String,
    /// Text between the input and the first suggestion in single layout.
    pub gap_after_input: String,
    /// Drawn at the left edge of the suggestion strip when items are
    /// scrolled off-screen to the left. Empty disables.
    pub overflow_left: String,
    /// Same, for the right edge.
    pub overflow_right: String,
}

/// Native X11 window settings. Zero/empty means "built-in default"
/// (height_px 31, font looked up via `font_family`). The terminal-era
/// fields are still parsed for compatibility but ignored by the window.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Window {
    /// `xterm`, `ghostty`, `alacritty`, `foot`, `kitty`, or empty for auto.
    pub terminal: String,
    pub font_family: String,
    /// 0 = wrapper default (12).
    pub font_size: u16,
    /// Window width in terminal columns. 0 = terminal default.
    pub width_columns: u16,
    /// Window height in terminal rows. 0 = auto from layout/height.
    pub height_rows: u16,
    /// Ghostty titlebar/decorations. Ignored by other terminals.
    pub decorations: bool,
    /// xterm `-bw` border width in pixels.
    pub border_width: u16,
    /// xterm internal border (padding inside the window, all sides), pixels.
    /// With a 1-row window this is the top+bottom padding around the text:
    /// 25px row + 2×3px = a 31px strip with centred text.
    pub internal_border: u16,
    /// Native X11 window height in pixels. 0 = default (31, bar height).
    pub height_px: u16,
    /// Explicit font file path for the native window. Empty = look the
    /// configured `font_family` up via fontconfig (`fc-match`).
    pub font_path: String,
    /// Screen edge for the strip: `"top"` (default) or `"bottom"`.
    pub position: String,
    /// Ghostty window padding in cells.
    pub padding_x: u16,
    pub padding_y: u16,
    /// Window chrome background; empty uses `interface.background_color`.
    pub background_color: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct Module {
    pub prefix: String,
    pub description: String,
    pub cmd: String,
    pub with_argument: bool,
    pub url_encode: bool,
    pub unbind_proc: bool,
    /// Nerd Font glyph shown before the module. Falls back to a per-prefix default.
    pub icon: String,
    /// Built-in provider: `"apps"` or `"choices"`. `None` runs `cmd` directly.
    pub kind: Option<String>,
    /// Run the command in a new terminal window (for interactive commands).
    pub terminal: bool,
    /// Fixed choices shown for `kind = "choices"` modules.
    pub choices: Vec<Choice>,
}

/// A fixed suggestion for `kind = "choices"` modules (e.g. a power menu).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Choice {
    pub label: String,
    pub cmd: String,
    pub terminal: bool,
    /// Optional Nerd Font glyph; falls back to a generic dot.
    pub icon: String,
}

impl Default for General {
    fn default() -> Self {
        Self {
            height: 1,
            empty_module: "app".to_owned(),
            default_module: "gg".to_owned(),
            alternative_module: String::new(),
            control_module: String::new(),
            exec_cmd: "sh -c".to_owned(),
            vi_mode: false,
            terminal_cmd: String::new(), // empty = auto-detect at use site
            cheatsheet_entry: "?".to_owned(),
            autosuggest: true,
        }
    }
}

impl Default for Interface {
    fn default() -> Self {
        Self {
            padding: [0, 0, 0, 1],
            background_color: "#1F5A5C".to_owned(),
            text_color: "#EBE6DF".to_owned(),
            separator: ", ".to_owned(),
            separator_color: "#8EA3A0".to_owned(),
            prefix_color: "#5F9E8B".to_owned(),
            description_color: "#EBE6DF".to_owned(),
            selection_bg: "#EBE6DF".to_owned(),
            selection_fg: "#1F5A5C".to_owned(),
            selection_marker: "▌ ".to_owned(),
            selection_marker_color: "#B95538".to_owned(),
            icon_color: "#C8BFAE".to_owned(),
            hint_color: "#C8BFAE".to_owned(),
            error_color: "#B95538".to_owned(),
            empty_text: "no matches".to_owned(),
            show_icons: true,
            show_hint: true,
            show_selection_marker: true,
            selection_bold: true,
            item_trailing_space: false,
            layout: "single".to_owned(),
            input_width: 0,
            input_bg_color: String::new(),
            prompt_sign: String::new(),
            prompt_sign_color: "#5F9E8B".to_owned(),
            gap_after_input: "    ".to_owned(),
            overflow_left: "‹".to_owned(),
            overflow_right: "›".to_owned(),
        }
    }
}

impl Interface {
    /// True when the two-row layout (input above suggestions) is selected.
    /// Anything other than `"double"` (case-insensitive) is single-row;
    /// unknown values are rejected earlier by `Config::validate`.
    pub fn is_double_layout(&self) -> bool {
        self.layout.trim().eq_ignore_ascii_case("double")
    }
}

impl Config {
    /// Load a config from an explicit path, or from the standard locations.
    ///
    /// Search order when no path is given:
    /// 1. `$NIMENU_CONFIG`
    /// 2. `$XDG_CONFIG_HOME/nimenu/config.toml`
    ///    (or `$HOME/.config/nimenu/config.toml`)
    /// 3. `/etc/nimenu/config.toml`
    ///
    /// If none of those exist, a built-in starter config is returned so the
    /// launcher is usable immediately after installation. An explicitly
    /// given `--config` path, on the other hand, must exist.
    pub fn load(explicit: Option<&Path>) -> Result<Self, ConfigError> {
        let path = match explicit {
            Some(path) => {
                if !path.exists() {
                    return Err(ConfigError::Read(
                        path.to_path_buf(),
                        "file does not exist".to_owned(),
                    ));
                }
                Some(path.to_path_buf())
            }
            None => candidate_config_paths()
                .into_iter()
                .find(|candidate| candidate.exists()),
        };

        let Some(path) = path else {
            return Ok(Self::builtin());
        };

        let value = load_merged_value(&path)?;
        let text = toml::to_string(&value)
            .map_err(|error| ConfigError::Parse(path.clone(), error.to_string()))?;
        let mut config: Config = toml::from_str(&text)
            .map_err(|error| ConfigError::Parse(path.clone(), error.to_string()))?;
        config.apply_defaults();
        config.validate(&path)?;
        Ok(config)
    }

    /// A small, safe starter config used when no config file exists.
    pub fn builtin() -> Self {
        Self {
            modules: vec![
                Module {
                    prefix: "gg".to_owned(),
                    description: "google search".to_owned(),
                    cmd: "xdg-open 'https://www.google.com/search?q={}'".to_owned(),
                    with_argument: true,
                    url_encode: true,
                    unbind_proc: true,
                    icon: "\u{f0ac}".to_owned(), // globe
                    ..Module::default()
                },
                Module {
                    prefix: "app".to_owned(),
                    description: "desktop programs".to_owned(),
                    kind: Some("apps".to_owned()),
                    icon: "\u{f009}".to_owned(), // th / app grid
                    ..Module::default()
                },
                Module {
                    prefix: "aw".to_owned(),
                    description: "search archwiki".to_owned(),
                    cmd: "xdg-open 'https://wiki.archlinux.org/index.php?search={}'".to_owned(),
                    with_argument: true,
                    url_encode: true,
                    unbind_proc: true,
                    icon: "\u{f02d}".to_owned(), // book
                    ..Module::default()
                },
                Module {
                    prefix: "pac".to_owned(),
                    description: "search packages".to_owned(),
                    cmd: "xdg-open 'https://archlinux.org/packages/?q={}'".to_owned(),
                    with_argument: true,
                    url_encode: true,
                    unbind_proc: true,
                    icon: "\u{f1b2}".to_owned(), // package/cube
                    ..Module::default()
                },
                Module {
                    prefix: "sh".to_owned(),
                    description: "run commands".to_owned(),
                    cmd: "{}".to_owned(),
                    with_argument: true,
                    unbind_proc: true,
                    icon: "\u{f120}".to_owned(), // terminal
                    ..Module::default()
                },
                Module {
                    prefix: "po".to_owned(),
                    description: "power menu".to_owned(),
                    kind: Some("choices".to_owned()),
                    icon: "\u{f011}".to_owned(), // power
                    choices: vec![
                        choice("reboot", "systemctl reboot", "\u{f021}"),
                        choice("shutdown", "systemctl poweroff", "\u{f011}"),
                        choice(
                            "logout",
                            "loginctl terminate-session \"$(loginctl session-status | head -n1 | awk '{print $1}')\"",
                            "\u{f08b}",
                        ),
                        choice("suspend", "systemctl suspend", "\u{f186}"),
                        choice("hibernate", "systemctl hibernate", "\u{f186}"),
                        choice("lock", "loginctl lock-session", "\u{f023}"),
                    ],
                    ..Module::default()
                },
            ],
            ..Self::default()
        }
    }

    fn apply_defaults(&mut self) {
        // Values are already filled by serde defaults; this keeps room for
        // future migrations without making old configs fail to load.
        if self.general.height == 0 {
            self.general.height = if self.interface.is_double_layout() {
                2
            } else {
                1
            };
        }
        if self.general.exec_cmd.trim().is_empty() {
            self.general.exec_cmd = "sh -c".to_owned();
        }
        // terminal_cmd stays empty here: auto-detection ($TERMINAL, then
        // an installed terminal) happens in modules::resolve_terminal.
    }

    fn validate(&self, path: &Path) -> Result<(), ConfigError> {
        match self.window.position.trim().to_ascii_lowercase().as_str() {
            "" | "top" | "bottom" => {}
            other => {
                return Err(ConfigError::Invalid(
                    path.to_path_buf(),
                    format!("window.position is `{other}` (expected \"top\" or \"bottom\")"),
                ));
            }
        }

        match self.interface.layout.trim().to_ascii_lowercase().as_str() {
            "" | "single" | "double" => {}
            other => {
                return Err(ConfigError::Invalid(
                    path.to_path_buf(),
                    format!("interface.layout is `{other}` (expected \"single\" or \"double\")"),
                ));
            }
        }

        let mut seen = std::collections::HashSet::new();
        for module in &self.modules {
            if module.prefix.trim().is_empty() {
                return Err(ConfigError::Invalid(
                    path.to_path_buf(),
                    "a module has an empty `prefix`".to_owned(),
                ));
            }
            if !seen.insert(module.prefix.clone()) {
                return Err(ConfigError::Invalid(
                    path.to_path_buf(),
                    format!("duplicate module prefix `{}`", module.prefix),
                ));
            }
            if module.kind.as_deref() == Some("choices") && module.choices.is_empty() {
                return Err(ConfigError::Invalid(
                    path.to_path_buf(),
                    format!("module `{}` has no choices", module.prefix),
                ));
            }
        }
        Ok(())
    }

    pub fn module(&self, prefix: &str) -> Option<(usize, &Module)> {
        self.modules
            .iter()
            .enumerate()
            .find(|(_, module)| module.prefix == prefix)
    }
}

/// All paths consulted, in priority order, when no `--config` is given.
pub fn candidate_config_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();

    if let Ok(value) = env::var("NIMENU_CONFIG")
        && !value.trim().is_empty()
    {
        paths.push(PathBuf::from(value));
    }
    if let Ok(value) = env::var("XDG_CONFIG_HOME")
        && !value.trim().is_empty()
    {
        paths.push(PathBuf::from(value).join("nimenu/config.toml"));
    }
    if let Some(home) = env::var_os("HOME").filter(|home| !home.is_empty()) {
        paths.push(PathBuf::from(home).join(".config/nimenu/config.toml"));
    }

    paths.push(PathBuf::from("/etc/nimenu/config.toml"));
    paths
}

fn choice(label: &str, cmd: &str, icon: &str) -> Choice {
    Choice {
        label: label.to_owned(),
        cmd: cmd.to_owned(),
        terminal: false,
        icon: icon.to_owned(),
    }
}

/// Load a config file as a TOML value, expanding any `include` /
/// `includes` directives. Included files are merged in listed order,
/// then the including file merges over them: scalar/table keys from
/// the including file win, while `modules` arrays are concatenated.
fn load_merged_value(path: &Path) -> Result<toml::Value, ConfigError> {
    merged_value(path, &mut Vec::new(), 0)
}

fn merged_value(
    path: &Path,
    visiting: &mut Vec<PathBuf>,
    depth: usize,
) -> Result<toml::Value, ConfigError> {
    if depth > 16 {
        return Err(ConfigError::Invalid(
            path.to_path_buf(),
            "include nesting too deep (possible cycle)".to_owned(),
        ));
    }
    let canonical = fs::canonicalize(path)
        .map_err(|error| ConfigError::Read(path.to_path_buf(), error.to_string()))?;
    if visiting.contains(&canonical) {
        return Err(ConfigError::Invalid(
            path.to_path_buf(),
            format!("include cycle detected at {}", path.display()),
        ));
    }
    visiting.push(canonical);

    let text = fs::read_to_string(path)
        .map_err(|error| ConfigError::Read(path.to_path_buf(), error.to_string()))?;
    let mut table: toml::Table = toml::from_str(&text)
        .map_err(|error| ConfigError::Parse(path.to_path_buf(), error.to_string()))?;

    let mut includes = Vec::new();
    for key in ["include", "includes"] {
        if let Some(value) = table.remove(key) {
            includes.extend(include_paths(value, path)?);
        }
    }

    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut merged = toml::Value::Table(Default::default());
    for include in &includes {
        let include_path = resolve_include_path(include, base_dir);
        let included = merged_value(&include_path, visiting, depth + 1)?;
        merge_overlay(&mut merged, included);
    }
    merge_overlay(&mut merged, toml::Value::Table(table));

    visiting.pop();
    Ok(merged)
}

fn include_paths(value: toml::Value, path: &Path) -> Result<Vec<String>, ConfigError> {
    match value {
        toml::Value::String(single) => Ok(vec![single]),
        toml::Value::Array(items) => {
            let mut paths = Vec::new();
            for item in items {
                match item {
                    toml::Value::String(item) => paths.push(item),
                    _ => {
                        return Err(ConfigError::Invalid(
                            path.to_path_buf(),
                            "`include` entries must be strings".to_owned(),
                        ));
                    }
                }
            }
            Ok(paths)
        }
        _ => Err(ConfigError::Invalid(
            path.to_path_buf(),
            "`include` must be a string or an array of strings".to_owned(),
        )),
    }
}

fn resolve_include_path(raw: &str, base_dir: &Path) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        return path.to_path_buf();
    }
    if let Some(rest) = raw.strip_prefix("~/")
        && let Ok(home) = env::var("HOME")
    {
        return Path::new(&home).join(rest);
    }
    base_dir.join(path)
}

fn merge_overlay(base: &mut toml::Value, overlay: toml::Value) {
    merge_overlay_key(base, overlay, "");
}

fn merge_overlay_key(base: &mut toml::Value, overlay: toml::Value, key: &str) {
    match (base, overlay) {
        (toml::Value::Table(base_table), toml::Value::Table(overlay_table)) => {
            for (overlay_key, overlay_value) in overlay_table {
                match base_table.get_mut(&overlay_key) {
                    Some(existing) => merge_overlay_key(existing, overlay_value, &overlay_key),
                    None => {
                        base_table.insert(overlay_key, overlay_value);
                    }
                }
            }
        }
        (toml::Value::Array(base_array), toml::Value::Array(overlay_array)) if key == "modules" => {
            base_array.extend(overlay_array);
        }
        (slot, overlay) => *slot = overlay,
    }
}

#[derive(Debug)]
pub enum ConfigError {
    Read(PathBuf, String),
    Parse(PathBuf, String),
    Invalid(PathBuf, String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(path, error) => write!(f, "cannot read {}: {error}", path.display()),
            Self::Parse(path, error) => write!(f, "cannot parse {}: {error}", path.display()),
            Self::Invalid(path, error) => write!(f, "invalid {}: {error}", path.display()),
        }
    }
}

impl std::error::Error for ConfigError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_compatible_module_fields() {
        let text = r#"
            [general]
            empty_module = "app"

            [[modules]]
            description = "google search"
            prefix = "gg"
            cmd = "xdg-open https://example.com?q={}"
            with_argument = true
            url_encode = true
            unbind_proc = true
            icon = "X"
        "#;
        let config: Config = toml::from_str(text).unwrap();
        assert_eq!(config.modules.len(), 1);
        assert_eq!(config.modules[0].prefix, "gg");
        assert!(config.modules[0].with_argument);
        assert!(config.modules[0].url_encode);
        assert_eq!(config.modules[0].icon, "X");
        assert_eq!(config.general.empty_module, "app");
        // Legacy-only fields are ignored.
        assert_eq!(config.general.height, 1);
    }

    #[test]
    fn interface_defaults_have_icons_on() {
        let interface = Interface::default();
        assert!(interface.show_icons);
        assert!(interface.show_hint);
        assert!(interface.show_selection_marker);
        assert!(interface.selection_bold);
        assert!(!interface.item_trailing_space);
        assert!(!interface.is_double_layout(), "single row is the default");
        assert_eq!(interface.layout, "single");
        assert_eq!(interface.input_width, 0);
        assert_eq!(interface.input_bg_color, "");
        assert_eq!(interface.prompt_sign, "");
        assert_eq!(interface.overflow_right, "›");
    }

    #[test]
    fn autosuggest_defaults_on_and_parses_off() {
        assert!(General::default().autosuggest);
        let config: Config = toml::from_str("[general]\nautosuggest = false\n").unwrap();
        assert!(!config.general.autosuggest);
    }

    #[test]
    fn double_layout_is_recognised_case_insensitively() {
        let interface = Interface {
            layout: "Double".to_owned(),
            ..Interface::default()
        };
        assert!(interface.is_double_layout());
    }

    #[test]
    fn validate_rejects_unknown_position() {
        let mut config = Config::builtin();
        config.window.position = "left".to_owned();
        let error = config.validate(Path::new("test.toml")).unwrap_err();
        assert!(error.to_string().contains("top"), "{error}");
    }

    #[test]
    fn validate_rejects_unknown_layout() {
        let mut config = Config::builtin();
        config.interface.layout = "grid".to_owned();
        let error = config.validate(Path::new("test.toml")).unwrap_err();
        assert!(error.to_string().contains("single"), "{error}");
    }

    #[test]
    fn builtin_config_has_unique_prefixes() {
        let config = Config::builtin();
        let mut seen = std::collections::HashSet::new();
        for module in &config.modules {
            assert!(seen.insert(module.prefix.clone()));
        }
    }

    #[test]
    fn shipped_example_config_parses_and_validates() {
        let text = include_str!("../examples/config.toml");
        let config: Config = toml::from_str(text).expect("example config must parse");
        config
            .validate(Path::new("examples/config.toml"))
            .expect("example config must validate");

        let prefixes: Vec<&str> = config
            .modules
            .iter()
            .map(|module| module.prefix.as_str())
            .collect();
        for expected in ["gg", "app", "po", "sh", "aw", "pac", "aur", "dc"] {
            assert!(prefixes.contains(&expected), "missing module {expected}");
        }

        let power = config
            .modules
            .iter()
            .find(|module| module.prefix == "po")
            .expect("power menu module");
        assert!(
            power.choices.iter().any(|choice| choice.label == "reboot"),
            "power menu should offer reboot"
        );
    }

    #[test]
    fn include_merges_modules_from_sibling_file() {
        let root = std::env::temp_dir().join(format!("nimenu-include-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("modules.toml"),
            r#"
            [general]
            default_module = "po"

            [[modules]]
            description = "power menu"
            prefix = "po"
            kind = "choices"

            [[modules.choices]]
            label = "reboot"
            cmd = "systemctl reboot"
            "#,
        )
        .unwrap();
        fs::write(
            root.join("config.toml"),
            r#"
            include = "modules.toml"

            [general]
            height = 2
            default_module = "gg"

            [[modules]]
            description = "google search"
            prefix = "gg"
            cmd = "xdg-open 'https://example.com?q={}'"
            with_argument = true
            "#,
        )
        .unwrap();

        let cfg = Config::load(Some(&root.join("config.toml"))).expect("merged config");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(cfg.general.height, 2);
        // The including file wins over the included one for scalars.
        assert_eq!(cfg.general.default_module, "gg");
        // Modules from both files are present.
        assert_eq!(cfg.modules.len(), 2);
        assert!(cfg.module("po").is_some());
        assert!(cfg.module("gg").is_some());
    }

    #[test]
    fn include_missing_file_is_an_error() {
        let root =
            std::env::temp_dir().join(format!("nimenu-include-missing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("config.toml"), "include = \"nope.toml\"\n").unwrap();
        let result = Config::load(Some(&root.join("config.toml")));
        let _ = fs::remove_dir_all(&root);
        assert!(result.is_err(), "missing include must be an error");
    }

    #[test]
    fn include_cycle_is_an_error() {
        let root =
            std::env::temp_dir().join(format!("nimenu-include-cycle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.toml"), "include = \"b.toml\"\n").unwrap();
        fs::write(root.join("b.toml"), "include = \"a.toml\"\n").unwrap();
        let error = Config::load(Some(&root.join("a.toml"))).unwrap_err();
        let _ = fs::remove_dir_all(&root);
        assert!(error.to_string().contains("cycle"), "got: {error}");
    }

    #[test]
    fn rejects_duplicate_prefixes() {
        let mut config = Config::builtin();
        config.modules.push(config.modules[0].clone());
        let error = config.validate(Path::new("test.toml")).unwrap_err();
        assert!(error.to_string().contains("duplicate"));
    }
}
