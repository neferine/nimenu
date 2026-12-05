use crate::config::{Choice, Config, Module};
use std::env;
use std::path::Path;
use std::process::{Command, Stdio};
use urlencoding::encode;

/// What the prompt resolves to before anything is executed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Module {
        index: usize,
        argument: Option<String>,
    },
    Apps {
        index: usize,
        query: String,
    },
    Choices {
        index: usize,
        query: String,
    },
    Print(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub detached: bool,
}

impl CommandSpec {
    pub fn display(&self) -> String {
        std::iter::once(&self.program)
            .chain(self.args.iter())
            .map(|part| shell_quote(part))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Resolve a prompt using the original launcher's dispatch rules.
pub fn resolve(prompt: &str, config: &Config) -> Resolution {
    let first_word = prompt.split_whitespace().next().unwrap_or("");

    if let Some((index, module)) = config.module(first_word) {
        let rest = prompt
            .strip_prefix(first_word)
            .unwrap_or("")
            .trim_start()
            .to_owned();
        if is_apps(module) {
            return Resolution::Apps { index, query: rest };
        }
        if is_choices(module) {
            return Resolution::Choices { index, query: rest };
        }
        if module.with_argument {
            return Resolution::Module {
                index,
                argument: Some(rest),
            };
        }
        if prompt.trim_end() == module.prefix {
            return Resolution::Module {
                index,
                argument: None,
            };
        }
    }

    if prompt.is_empty() {
        return designated(&config.general.empty_module, prompt, config);
    }

    designated(&config.general.default_module, prompt, config)
}

fn designated(prefix: &str, prompt: &str, config: &Config) -> Resolution {
    if prefix.is_empty() {
        return Resolution::Print(prompt.to_owned());
    }
    match config.module(prefix) {
        Some((index, module)) if is_apps(module) => Resolution::Apps {
            index,
            query: prompt.to_owned(),
        },
        Some((index, module)) if is_choices(module) => Resolution::Choices {
            index,
            query: prompt.to_owned(),
        },
        Some((index, _)) => Resolution::Module {
            index,
            argument: Some(prompt.to_owned()),
        },
        None => Resolution::Print(format!(
            "nimenu: `{prefix}` module not found (configured as default/empty module)"
        )),
    }
}

pub fn is_apps(module: &Module) -> bool {
    module
        .kind
        .as_deref()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("apps"))
}

pub fn is_choices(module: &Module) -> bool {
    module
        .kind
        .as_deref()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("choices"))
}

pub fn build_command(
    module: &Module,
    argument: Option<&str>,
    config: &Config,
) -> Result<CommandSpec, String> {
    if module.cmd.trim().is_empty() {
        return Err(format!(
            "module `{}` has no command configured",
            module.prefix
        ));
    }

    let mut command = module.cmd.clone();
    if let Some(argument) = argument {
        let argument = if module.url_encode {
            encode(argument).into_owned()
        } else {
            argument.to_owned()
        };
        command = command.replace("{}", &argument);
    }

    let terminal = module.terminal;
    let mut spec = wrap_command(config, &command, terminal)?;
    spec.detached = terminal || module.unbind_proc;
    Ok(spec)
}

pub fn build_choice_command(
    module: &Module,
    choice: &Choice,
    config: &Config,
) -> Result<CommandSpec, String> {
    let terminal = module.terminal || choice.terminal;
    let mut spec = wrap_command(config, &choice.cmd, terminal)?;
    spec.detached = true;
    Ok(spec)
}

fn wrap_command(config: &Config, command: &str, terminal: bool) -> Result<CommandSpec, String> {
    let (program, mut args) = split_command(&config.general.exec_cmd, "general.exec_cmd")?;
    args.push(command.to_owned());

    if terminal {
        let (terminal_program, mut terminal_args) =
            split_command(&terminal_command(config), "general.terminal_cmd")?;
        let mut full_args = Vec::with_capacity(terminal_args.len() + args.len() + 2);
        full_args.append(&mut terminal_args);
        full_args.push("-e".to_owned());
        full_args.push(program);
        full_args.extend(args);
        return Ok(CommandSpec {
            program: terminal_program,
            args: full_args,
            detached: true,
        });
    }

    Ok(CommandSpec {
        program,
        args,
        detached: false,
    })
}

fn split_command(value: &str, field: &str) -> Result<(String, Vec<String>), String> {
    let mut parts = value.split_whitespace();
    let program = parts
        .next()
        .ok_or_else(|| format!("{field} is empty"))?
        .to_owned();
    let args = parts.map(str::to_owned).collect();
    Ok((program, args))
}

/// Terminals tried, in order, when neither the config nor `$TERMINAL`
/// names one. All of these accept the `-e <command>` form used to wrap
/// terminal programs; terminals with different syntax (kitty, wezterm,
/// gnome-terminal, foot) must be set explicitly via `terminal_cmd`.
pub const AUTO_TERMINALS: &[&str] = &[
    "ghostty",
    "alacritty",
    "xterm",
    "uxterm",
    "st",
    "urxvt",
    "konsole",
    "xfce4-terminal",
];

/// The terminal to use: explicit config first, then `$TERMINAL`, then
/// the first auto-detected terminal installed on `PATH`, then ghostty.
pub fn resolve_terminal(config: &Config) -> String {
    choose_terminal(
        &config.general.terminal_cmd,
        env::var("TERMINAL").ok().as_deref(),
        &on_path,
    )
}

fn choose_terminal(
    configured: &str,
    env_terminal: Option<&str>,
    on_path: &dyn Fn(&str) -> bool,
) -> String {
    if !configured.trim().is_empty() {
        return configured.trim().to_owned();
    }
    if let Some(value) = env_terminal.filter(|value| !value.trim().is_empty()) {
        return value.trim().to_owned();
    }
    for candidate in AUTO_TERMINALS {
        if on_path(candidate) {
            return (*candidate).to_owned();
        }
    }
    "ghostty".to_owned()
}

fn on_path(name: &str) -> bool {
    let Some(paths) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&paths).any(|dir| is_executable(&dir.join(name)))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

fn terminal_command(config: &Config) -> String {
    resolve_terminal(config)
}

pub fn execute(spec: &CommandSpec) -> Result<(), String> {
    let mut command = Command::new(&spec.program);
    command.args(&spec.args);

    if spec.detached {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        unsafe {
            use std::os::unix::process::CommandExt;
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        command
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("failed to launch `{}`: {error}", spec.display()))
    } else {
        let status = command
            .status()
            .map_err(|error| format!("failed to run `{}`: {error}", spec.display()))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("`{}` exited with status {status}", spec.display()))
        }
    }
}

fn shell_quote(value: &str) -> String {
    if value.is_empty() {
        return "''".to_owned();
    }
    if value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+".contains(c))
    {
        return value.to_owned();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Module;

    fn config() -> Config {
        let mut config = Config::builtin();
        config.general.empty_module = "app".to_owned();
        config.general.default_module = "gg".to_owned();
        config
    }

    #[test]
    fn argument_module_takes_the_rest() {
        let config = config();
        match resolve("gg rust language", &config) {
            Resolution::Module { index, argument } => {
                assert_eq!(config.modules[index].prefix, "gg");
                assert_eq!(argument.as_deref(), Some("rust language"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn app_kind_switches_provider() {
        let config = config();
        match resolve("app fire", &config) {
            Resolution::Apps { index, query } => {
                assert_eq!(config.modules[index].prefix, "app");
                assert_eq!(query, "fire");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn choices_kind_switches_provider() {
        let config = config();
        match resolve("po reboot", &config) {
            Resolution::Choices { index, query } => {
                assert_eq!(config.modules[index].prefix, "po");
                assert_eq!(query, "reboot");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn empty_prompt_uses_empty_module() {
        let config = config();
        match resolve("", &config) {
            Resolution::Apps { index, .. } => assert_eq!(config.modules[index].prefix, "app"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn unknown_prompt_uses_default_module() {
        let config = config();
        match resolve("firefox", &config) {
            Resolution::Module { index, argument } => {
                assert_eq!(config.modules[index].prefix, "gg");
                assert_eq!(argument.as_deref(), Some("firefox"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn no_arg_module_requires_exact_prompt() {
        let mut config = config();
        let module = Module {
            prefix: "noop".to_owned(),
            description: "noop".to_owned(),
            cmd: "true".to_owned(),
            ..Module::default()
        };
        config.modules.push(module);
        let noop_index = config.modules.len() - 1;

        assert_eq!(
            resolve("noop", &config),
            Resolution::Module {
                index: noop_index,
                argument: None
            }
        );
        // Extra text falls through to the default module.
        match resolve("noop now", &config) {
            Resolution::Module { index, argument } => {
                assert_eq!(config.modules[index].prefix, "gg");
                assert_eq!(argument.as_deref(), Some("noop now"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn url_encoding_is_applied() {
        let module = Module {
            prefix: "gg".to_owned(),
            cmd: "xdg-open 'https://example.com?q={}'".to_owned(),
            with_argument: true,
            url_encode: true,
            ..Module::default()
        };
        let spec = build_command(&module, Some("a b&c"), &config()).unwrap();
        assert!(spec.args[1].contains("a%20b%26c"));
    }

    #[test]
    fn terminal_modules_wrap_the_command() {
        let mut config = config();
        config.general.terminal_cmd = "ghostty".to_owned();
        let module = Module {
            prefix: "ht".to_owned(),
            cmd: "htop".to_owned(),
            terminal: true,
            ..Module::default()
        };
        let spec = build_command(&module, None, &config).unwrap();
        assert_eq!(spec.program, "ghostty");
        assert_eq!(spec.args, vec!["-e", "sh", "-c", "htop"]);
        assert!(spec.detached);
    }

    #[test]
    fn terminal_choice_prefers_config_then_env_then_detected() {
        assert_eq!(
            choose_terminal("kitty", Some("alacritty"), &|_| true),
            "kitty"
        );
        assert_eq!(
            choose_terminal("", Some("alacritty"), &|_| true),
            "alacritty"
        );
        assert_eq!(choose_terminal("", None, &|name| name == "xterm"), "xterm");
        assert_eq!(choose_terminal("  ", None, &|_| false), "ghostty");
    }

    #[test]
    fn shell_command_is_not_double_wrapped() {
        let module = Module {
            prefix: "sh".to_owned(),
            cmd: "{}".to_owned(),
            with_argument: true,
            ..Module::default()
        };
        let spec = build_command(&module, Some("echo hi"), &config()).unwrap();
        assert_eq!(spec.program, "sh");
        assert_eq!(spec.args, vec!["-c", "echo hi"]);
    }
}
