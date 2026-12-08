mod apps;
mod bangs;
mod config;
mod history;
mod matcher;
mod modules;
mod theme;
mod window;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use apps::AppIndex;
use config::Config;
use history::History;
use matcher::{Entry, Matcher};
use modules::{Resolution, build_choice_command, build_command, execute, resolve};
use window::Action;

#[derive(Debug, Default)]
struct Cli {
    config: Option<PathBuf>,
    prompt: Option<String>,
    dry_run: bool,
    help: bool,
    version: bool,
    /// `Some(true/false)` when `--autosuggest`/`--no-autosuggest` was
    /// given; overrides `general.autosuggest` from the config.
    autosuggest: Option<bool>,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("nimenu: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let cli = parse_cli(env::args().skip(1))?;

    if cli.help {
        println!("{}", help_text());
        return Ok(());
    }
    if cli.version {
        println!("nimenu {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let mut config = Config::load(cli.config.as_deref()).map_err(|error| error.to_string())?;
    if let Some(autosuggest) = cli.autosuggest {
        config.general.autosuggest = autosuggest;
    }

    if let Some(prompt) = cli.prompt.as_deref() {
        return dispatch_prompt(prompt, &config, cli.dry_run);
    }

    match window::run(&config, cli.dry_run)? {
        None => Ok(()),
        Some(Action::Launch(spec)) => {
            if cli.dry_run {
                println!("{}", spec.display());
                Ok(())
            } else {
                execute(&spec)
            }
        }
        Some(Action::Search(url)) => {
            window::open_url(&url, cli.dry_run);
            Ok(())
        }
        Some(Action::OpenPath(path)) => {
            window::open_path(&path, cli.dry_run);
            Ok(())
        }
    }
}

fn parse_cli(args: impl Iterator<Item = String>) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut positionals = Vec::new();
    let mut args = args.peekable();
    let mut options_done = false;

    while let Some(arg) = args.next() {
        if options_done {
            positionals.push(arg);
            continue;
        }
        match arg.as_str() {
            "--" => options_done = true,
            "-h" | "--help" => cli.help = true,
            "-V" | "--version" => cli.version = true,
            "-d" | "--dry-run" => cli.dry_run = true,
            "--autosuggest" => cli.autosuggest = Some(true),
            "--no-autosuggest" => cli.autosuggest = Some(false),
            "-c" | "--config" => {
                let path = args
                    .next()
                    .ok_or_else(|| "--config needs a path".to_owned())?;
                cli.config = Some(PathBuf::from(path));
            }
            value if value.starts_with("--config=") => {
                cli.config = Some(PathBuf::from(value.trim_start_matches("--config=")));
            }
            value if value.starts_with('-') && value != "-" => {
                return Err(format!("unknown option `{value}` (try --help)"));
            }
            _ => positionals.push(arg),
        }
    }

    if !positionals.is_empty() {
        cli.prompt = Some(positionals.join(" "));
    }
    Ok(cli)
}

fn help_text() -> String {
    format!(
        "nimenu {version} — a single-row launcher (native X11 window)

USAGE:
    nimenu [OPTIONS] [PROMPT...]

With no PROMPT, nimenu opens a single-row horizontal launcher window at
the top of the screen: fuzzy app search on the left, suggestions to the
right. With a PROMPT, it dispatches immediately (scripts).

OPTIONS:
    -c, --config <PATH>   Use an alternative config file
    -d, --dry-run         Print the command/URL instead of running it
        --autosuggest     Suggest completions from prompt history (ghost text)
        --no-autosuggest  Turn history autosuggestions off for this run
    -h, --help            Show this help
    -V, --version         Show the version

KEYBINDS:
    Enter                 Launch/run the selected suggestion
    Right/Left            Next/previous suggestion (caret to end);
                          Right at the end of the line / Ctrl+F accepts
                          the history autosuggestion instead
    Up/Down               Move the text cursor
    Tab                   Complete the selected suggestion
    PageUp / PageDown     Move the selection by 10
    Ctrl+Return           Search the input in the browser instead
    Home/End, Ctrl+A/E    Start/end of input (Ctrl+Left/Right: by word)
    Ctrl+U/W/K/D/H        Clear line / delete word / kill to end /
                          delete char / backspace
    Esc / Ctrl+C          Cancel (in a bang/help prompt: back)
    Mouse                 Click selects, double-click runs, wheel moves

BANGS:
    !g Google   !ddg DuckDuckGo   !yt YouTube   !w Wikipedia
    !aw ArchWiki   !pac packages   !aur AUR   !gh GitHub   !dc dictionary
    !f/!fzf find files (fzf)   !d find dirs   !help list bangs
    Type just ! to filter the list to bang suggestions.
    Text matching no app is searched on Google instead.

HISTORY:
    Submitted prompts are kept in ~/.local/state/nimenu/history
    (or $NIMENU_HISTORY) and offered as ghost-text completions while
    typing. Disable with --no-autosuggest or general.autosuggest=false;
    dry runs never record history.",
        version = env!("CARGO_PKG_VERSION")
    )
}

fn dispatch_prompt(prompt: &str, config: &Config, dry_run: bool) -> Result<(), String> {
    if prompt.trim().is_empty() {
        return Ok(());
    }

    // Remember what was submitted so the window can autosuggest it later.
    // Dry runs are previews and never touch the history file.
    if config.general.autosuggest && !dry_run {
        History::record_default(prompt);
    }

    // fzf picker bangs first (they open a terminal, not a search).
    let first = prompt.split_whitespace().next().unwrap_or("");
    let rest = prompt[first.len()..].trim();
    match first {
        "!f" | "!fzf" => {
            window::open_fzf_picker(true, rest, dry_run);
            return Ok(());
        }
        "!d" => {
            window::open_fzf_picker(false, rest, dry_run);
            return Ok(());
        }
        _ => {}
    }

    // Web-search bangs (!g, !yt, ...).
    if let Some((bang, query)) = bangs::parse_typed(prompt) {
        if query.is_empty() {
            return Ok(());
        }
        window::open_url(&bangs::search_url(bang, &query), dry_run);
        return Ok(());
    }

    match resolve(prompt, config) {
        Resolution::Module { index, argument } => {
            let module = &config.modules[index];
            let spec = build_command(module, argument.as_deref(), config)?;
            if dry_run {
                println!("{}", spec.display());
                Ok(())
            } else {
                execute(&spec)
            }
        }
        Resolution::Apps { query, .. } => dispatch_apps(&query, config, dry_run),
        Resolution::Choices { index, query } => dispatch_choices(index, &query, config, dry_run),
        Resolution::Print(text) => {
            println!("{text}");
            Ok(())
        }
    }
}

fn dispatch_apps(query: &str, config: &Config, dry_run: bool) -> Result<(), String> {
    let mut apps = AppIndex::new();
    apps.load();
    let matches = apps.filter(query);
    if matches.is_empty() {
        return Err(format!("no application matches `{query}`"));
    }

    if query.trim().is_empty() {
        for index in matches {
            if let Some(app) = apps.get(index) {
                println!("{}", app.name);
            }
        }
        return Ok(());
    }

    let Some(app) = apps.get(matches[0]) else {
        return Err("application vanished from the index".to_owned());
    };
    let spec = app.command(config)?;
    if dry_run {
        println!("{}", spec.display());
        Ok(())
    } else {
        execute(&spec)
    }
}

fn dispatch_choices(
    index: usize,
    query: &str,
    config: &Config,
    dry_run: bool,
) -> Result<(), String> {
    let Some(module) = config.modules.get(index) else {
        return Err("configured choice module disappeared".to_owned());
    };

    let entries: Vec<Entry> = module
        .choices
        .iter()
        .map(|choice| Entry::new(&choice.label, ""))
        .collect();
    let matcher = Matcher::new(entries);
    let matches = matcher.filter(query);

    if matches.is_empty() {
        return Err(format!("no action matches `{query}`"));
    }

    if query.trim().is_empty() {
        for choice_index in matches {
            if let Some(choice) = module.choices.get(choice_index) {
                println!("{}", choice.label);
            }
        }
        return Ok(());
    }

    let Some(choice) = module.choices.get(matches[0]) else {
        return Err("action vanished from the module".to_owned());
    };
    let spec = build_choice_command(module, choice, config)?;
    if dry_run {
        println!("{}", spec.display());
        Ok(())
    } else {
        execute(&spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Cli {
        parse_cli(args.iter().map(|arg| arg.to_string())).unwrap()
    }

    #[test]
    fn autosuggest_flags_toggle_the_override() {
        assert_eq!(parse(&[]).autosuggest, None);
        assert_eq!(parse(&["--autosuggest"]).autosuggest, Some(true));
        assert_eq!(parse(&["--no-autosuggest"]).autosuggest, Some(false));
        // The last flag wins when both are given.
        assert_eq!(
            parse(&["--autosuggest", "--no-autosuggest"]).autosuggest,
            Some(false)
        );
        assert_eq!(
            parse(&["--no-autosuggest", "--autosuggest"]).autosuggest,
            Some(true)
        );
    }

    #[test]
    fn autosuggest_flags_do_not_swallow_the_prompt() {
        let cli = parse(&["--no-autosuggest", "gg", "rust"]);
        assert_eq!(cli.prompt.as_deref(), Some("gg rust"));
        assert!(parse(&["--", "--autosuggest"]).prompt.as_deref() == Some("--autosuggest"));
    }
}
