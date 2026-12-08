# nimenu — a fast single-row launcher

A fast Rust launcher with a native X11 window: a single horizontal strip
at the top of the screen with an input field on the left and
fuzzy-filtered suggestions to its right. Search desktop applications, or
use DuckDuckGo-style bangs (`!g`, `!ddg`, `!yt`, `!w`, …) for web search
and `!f` / `!d` for in-window file and directory pickers. Typed module
prefixes work in the window and on the CLI too (`app firefox`,
`gg hello there!`, `po reboot` — see Configuration). One-shot arguments
work too (`nimenu '!yt lofi beats'`).

Suggestions are laid out horizontally on the same row:

```
!g google  !ddg duckduckgo  !yt youtube  app firefox  gg hello there!  po reboot  !f files  !d dirs …
```

## Features

- **Native window** — full-width strip at the top of the screen, Iosevka 12.
  No terminal involved.
- **Horizontal suggestions** — every match on one scrolling line, separated
  by `, `. In the default single-row layout the input sits in a fixed-width
  segment on the left (`interface.input_width`, 0 = automatic quarter
  width), followed by a configurable gap (`interface.gap_after_input`, may
  contain divider characters), with the suggestions filling the rest of the
  row — typing never shifts them. A Nerd Font glyph can optionally precede
  each item (`interface.show_icons`, off by default).
- **Bangs** — DuckDuckGo-style shortcuts in the window and on the CLI:
  `!g` Google, `!ddg` DuckDuckGo, `!yt` YouTube, `!w` Wikipedia,
  `!aw` ArchWiki, `!pac` packages, `!aur` AUR, `!gh` GitHub,
  `!dc` dictionary, plus `!f`/`!d` pickers and `!help`. Type `!` to
  filter the list, or type a bang and query directly (`!yt lofi beats`).
- **Modules** — prefix-style `[[modules]]` in TOML for typed dispatch in
  the window and on the CLI: `app firefox` launches an app, `gg hello there!`
  searches, `po reboot` picks a power-menu choice. Type the prefix,
  optionally press `Tab` or just start typing the query, then `Enter`.
- **`app` provider** — indexes your `.desktop` files natively (no `fzf`
  needed), picks a glyph per category, and launches with `Exec` parsing
  (field codes stripped, `Terminal=true` honoured).
- **`po` provider** — fixed choice menus (`reboot`, `shutdown`, …) defined
  right in the config, filtered the same way (type `po reboot`).
- **No config required** — with no config file, the built-in app search,
  bangs and modules are used.
- **Scriptable** — `nimenu '!ddg hello there!'` or `nimenu 'gg hello there!'` dispatches
  immediately without opening the UI; `-d/--dry-run` prints the command
  instead of running it.
- **History autosuggestions** — submitted prompts are remembered
  (`~/.local/state/nimenu/history`, override with `$NIMENU_HISTORY`) and,
  while you type a prefix of an earlier prompt, the rest appears as dim
  ghost text (zsh-style). Accept with `Right` at the end of the line or
  `Ctrl+F`. On by default; turn off with `--no-autosuggest` or
  `general.autosuggest = false` in the config (CLI flag wins), back on
  with `--autosuggest`. Dry runs never record history.

## Install

Requires Rust ≥ 1.88, an X11 session, and a font (Iosevka Nerd Font
recommended; any fontconfig-visible font works).

```sh
cargo build --release --locked
install -Dm755 target/release/nimenu ~/.local/bin/nimenu
mkdir -p ~/.config/nimenu
cp examples/config.toml ~/.config/nimenu/config.toml
```

For a system-wide install, copy the binary to `/usr/local/bin` instead
(with `sudo`) and skip the config copy — a built-in starter config is
used when no config file exists.

## Usage

```sh
nimenu                 # interactive native-window launcher
nimenu '!g rust lang'    # Google search without the UI
nimenu -d '!ddg hello there!'    # print: https://duckduckgo.com/?q=hello%20there%21
nimenu 'gg hello there!'  # module dispatch (also typed in the window)
nimenu -d "po reboot"  # print: sh -c 'systemctl reboot'
nimenu app firefox     # launch the best-matching desktop app
nimenu '!yt lofi beats'  # YouTube search via bang
nimenu '!f'              # in-window file picker
```

### Keybinds

| Key | Action |
| --- | --- |
| `Enter` | Run the selected suggestion / submit |
| `Tab` | Complete the selected suggestion (app name, or arm its bang) |
| `→` at end of line, `Ctrl+F` | Accept the history autosuggestion (ghost text) |
| `Shift+Tab`, `←`, `→`, `Ctrl+P/N` | Move selection |
| `↑`, `↓`, `Home`, `End`, `Ctrl+A/E` | Move cursor (`Ctrl+←/→`: by word) |
| `PageUp`/`PageDown` | Move selection by 10 |
| `Ctrl+Return` | Search the input in the browser instead of launching |
| `Ctrl+W`, `Ctrl+U`, `Ctrl+K` | Delete word / line / to end |
| `Esc`, `Ctrl+C` | Cancel (in a bang/help prompt: back) |

Behaviour notes:

- The window shows desktop apps (clean list, Hidden/NoDisplay filtered).
  Type to fuzzy-filter; `←`/`→` (or `Tab`) move/complete the selection,
  `Enter` launches the highlighted app.
- Typing `!` filters the list to bang entries (`!g — Google`,
  `!ddg — DuckDuckGo`, …); picking one opens its query prompt in the
  same window. Typing a bang plus a query directly (`!yt lofi beats`)
  works too, as does `!help`. `!f`/`!fzf` and `!d` open in-window
  file/dir pickers instead of a terminal. Text matching no app is
  searched on Google instead.
- Module prefixes typed in the window (`app firefox`, `gg hello there!`,
  `po reboot`) dispatch like the CLI prompt (`nimenu app firefox`);
  `app …` filters the app list by the rest of the line.

## Native X11 window

`nimenu` draws its own override-redirect window at the top of the screen
: full width, no WM decorations or resize rules needed, it
overlaps the i3bar while open and disappears on Esc/selection. Text is
rasterized directly from the font file, so padding and height behave
exactly as configured — no terminal in between.

Window settings live in the `[window]` section of the config (see
Configuration): `height_px` (default 31, matching a typical i3bar),
`font_family` / `font_size` (points), and `font_path` to point at a
specific font file (default: looked up via `fc-match`). For i3, just
bind the binary — no `for_window` rule required:

```
bindsym $mod+n exec --no-startup-id nimenu
```

The legacy terminal-window keys (`height_rows`, `width_columns`,
`internal_border`, `decorations`, `terminal`) are still parsed for
compatibility but ignored in native mode. Wayland is not supported yet
(X11 only).

## Configuration

Search order: `$NIMENU_CONFIG` → `$XDG_CONFIG_HOME/nimenu/config.toml`
(or `~/.config/nimenu/config.toml`) → `/etc/nimenu/config.toml` → built-in
defaults. A complete, annotated example is in
[`examples/config.toml`](examples/config.toml); copy it to
`~/.config/nimenu/config.toml` and edit.

Split-out files: an `include = "modules.toml"` line (or
`includes = [...]`) in config.toml merges another config file, resolved
relative to the including file (included files may include others;
cycles are an error). Included `[[modules]]` are appended to this
file's modules; for other settings this file wins over included ones.
Handy for keeping all module definitions in a separate `modules.toml`.

Legacy config files work as a starting point: the `[[modules]]` fields
`prefix`, `description`, `cmd`, `with_argument`, `url_encode` and
`unbind_proc` mean the same thing. Nimenu adds `icon`, `kind`
(`"apps"` / `"choices"`), `terminal`, and `[[modules.choices]]`.

```toml
[general]
height = 1              # terminal rows for the strip (1 = single layout)
empty_module = "app"    # Enter on empty input
default_module = "gg"   # unknown input goes here
exec_cmd = "sh -c"
terminal_cmd = ""            # empty = auto-detect terminal
autosuggest = true           # history ghost suggestions (default on)

[interface]
layout = "single"            # "single" (one row) or "double" (two rows)
input_width = 0              # input segment columns in single layout (0 = auto)
gap_after_input = "    "      # spacing/divider between input and suggestions
selection_marker = "▌ "        # shown before the selected item
separator = ", "               # between horizontal suggestions
# show_icons = false           # Nerd Font glyphs (off by default)
# show_hint = true             # hint on the right of the input line
# show_selection_marker = true # ▌ before the selected item
# selection_bold = true        # bold selected text

[[modules]]
description = "google search"
prefix = "gg"
cmd = "xdg-open 'https://www.google.com/search?q={}'"
with_argument = true
url_encode = true
unbind_proc = true
icon = "\uF0AC"

[[modules]]
description = "desktop programs"
prefix = "app"
kind = "apps"                  # native .desktop index, no fzf needed
icon = "\uF009"

[[modules]]
description = "power menu"
prefix = "po"
kind = "choices"
icon = "\uF011"

[[modules.choices]]
label = "reboot"
cmd = "systemctl reboot"
icon = "\uF021"
```

Module commands run through `general.exec_cmd` (default `sh -c`) with `{}`
replaced by the (optionally URL-encoded) argument. `unbind_proc = true`
detaches the process (`setsid`) so GUI apps outlive the launcher window.
`terminal = true` wraps the command in `general.terminal_cmd -e …` for
interactive programs. `--config <path>` or the `NIMENU_CONFIG`
environment variable overrides the config file location.

With `autosuggest` on (the default), every submitted prompt — typed in
the window or given as a one-shot CLI argument — is stored in
`~/.local/state/nimenu/history` (most recent first, duplicates moved to
the front, capped at 1000; `$NIMENU_HISTORY` or `$XDG_STATE_HOME`
override the location). While typing, the newest entry starting with
what you've typed is shown as dim ghost text after the caret; press
`Right` (caret at end) or `Ctrl+F` to accept it whole. `--autosuggest` /
`--no-autosuggest` override `general.autosuggest` for a single run;
with autosuggestions off nothing is recorded either. `-d/--dry-run`
never records.

## Icons

Icons are **off by default**. Set `interface.show_icons = true` to show one
Nerd Font glyph per suggestion: the module's `icon` (or a per-prefix
default), or for desktop apps a glyph chosen from the app's `Categories`
(browser, terminal, editor, music, …). Real `.desktop` icon images via the
kitty graphics protocol are planned as a later opt-in — the glyph is
expected to be present in any Nerd Font.

## Development

```sh
cargo test                 # unit tests (config, matching, dispatch, apps)
cargo build --release
install -Dm755 target/release/nimenu ~/.local/bin/nimenu # local install
```

## License

MIT — see [LICENSE](LICENSE).
