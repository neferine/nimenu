use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;

use crate::apps::AppIndex;
use crate::bangs::{self, Bang};
use crate::config::Config;
use crate::history::History;
use crate::modules::{self, CommandSpec};
use crate::theme::{Rgb, Theme};

/// What the window hands back when the user picks something.
pub enum Action {
    Launch(CommandSpec),
    Search(String),
    OpenPath(PathBuf),
}

enum Flow {
    Continue,
    Done(Option<Action>),
}

#[derive(Clone)]
enum Mode {
    Main,
    BangQuery(&'static Bang),
    Help,
    Picker { dirs: bool },
}

#[derive(Clone)]
enum Hit {
    App(usize),
    Bang(&'static Bang),
    FzfFiles,
    FzfDirs,
    Help,
}

#[derive(Clone)]
struct Item {
    hit: Hit,
    label: String,
}

// Keysyms.
const KEY_BACKSPACE: u32 = 0xFF08;
const KEY_TAB: u32 = 0xFF09;
const KEY_LINEFEED: u32 = 0xFF0A;
const KEY_RETURN: u32 = 0xFF0D;
const KEY_ESCAPE: u32 = 0xFF1B;
const KEY_HOME: u32 = 0xFF50;
const KEY_LEFT: u32 = 0xFF51;
const KEY_UP: u32 = 0xFF52;
const KEY_RIGHT: u32 = 0xFF53;
const KEY_DOWN: u32 = 0xFF54;
const KEY_PAGE_UP: u32 = 0xFF55;
const KEY_PAGE_DOWN: u32 = 0xFF56;
const KEY_END: u32 = 0xFF57;
const KEY_KP_ENTER: u32 = 0xFF8D;
const KEY_DELETE: u32 = 0xFFFF;
const KEY_ISO_LEFT_TAB: u32 = 0xFE20;

// ---------------------------------------------------------------------------
// Text rendering (fontdue rasterization into a BGRX pixel buffer)

struct Glyph {
    advance: f32,
    xmin: i32,
    ymin: i32,
    w: u32,
    h: u32,
    alpha: Vec<u8>,
}

struct Renderer {
    font: fontdue::Font,
    px: f32,
    cache: HashMap<char, Glyph>,
    cap_height: f32,
}

impl Renderer {
    fn new(font: fontdue::Font, px: f32) -> Self {
        let (m, _) = font.rasterize('M', px);
        let cap_height = (m.ymin + m.height as i32) as f32;
        Self {
            font,
            px,
            cache: HashMap::new(),
            cap_height,
        }
    }

    fn glyph(&mut self, ch: char) -> &Glyph {
        if !self.cache.contains_key(&ch) {
            let (metrics, bitmap) = self.font.rasterize(ch, self.px);
            self.cache.insert(
                ch,
                Glyph {
                    advance: metrics.advance_width,
                    xmin: metrics.xmin,
                    ymin: metrics.ymin,
                    w: metrics.width as u32,
                    h: metrics.height as u32,
                    alpha: bitmap,
                },
            );
        }
        self.cache.get(&ch).expect("just inserted")
    }

    fn advance(&mut self, ch: char) -> f32 {
        self.glyph(ch).advance
    }

    fn text_width(&mut self, text: &str) -> f32 {
        let mut width = 0.0;
        for ch in text.chars() {
            width += self.advance(ch);
        }
        width
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_glyph(
        &mut self,
        buf: &mut [u8],
        buf_w: u32,
        buf_h: u32,
        pen_x: f32,
        baseline: f32,
        ch: char,
        fg: Rgb,
    ) -> f32 {
        let g = self.glyph(ch);
        let advance = g.advance;
        let start_x = pen_x as i32 + g.xmin;
        let start_y = baseline as i32 - g.ymin - g.h as i32;
        for row in 0..g.h {
            let y = start_y + row as i32;
            if y < 0 || y as u32 >= buf_h {
                continue;
            }
            for col in 0..g.w {
                let a = g.alpha[(row * g.w + col) as usize] as u32;
                if a == 0 {
                    continue;
                }
                let x = start_x + col as i32;
                if x < 0 || x as u32 >= buf_w {
                    continue;
                }
                blend_px(buf, buf_w, x, y, fg, a);
            }
        }
        advance
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        buf: &mut [u8],
        buf_w: u32,
        buf_h: u32,
        mut pen_x: f32,
        baseline: f32,
        text: &str,
        fg: Rgb,
    ) -> f32 {
        for ch in text.chars() {
            pen_x += self.draw_glyph(buf, buf_w, buf_h, pen_x, baseline, ch, fg);
        }
        pen_x
    }
}

fn blend_px(buf: &mut [u8], buf_w: u32, x: i32, y: i32, fg: Rgb, alpha: u32) {
    if x < 0 || y < 0 {
        return;
    }
    let idx = ((y as u32 * buf_w + x as u32) * 4) as usize;
    if idx + 2 >= buf.len() {
        return;
    }
    let inv = 255 - alpha;
    buf[idx] = ((fg.b as u32 * alpha + buf[idx] as u32 * inv) / 255) as u8;
    buf[idx + 1] = ((fg.g as u32 * alpha + buf[idx + 1] as u32 * inv) / 255) as u8;
    buf[idx + 2] = ((fg.r as u32 * alpha + buf[idx + 2] as u32 * inv) / 255) as u8;
}

#[allow(clippy::too_many_arguments)]
fn fill_rect(buf: &mut [u8], buf_w: u32, buf_h: u32, x: i32, y: i32, w: i32, h: i32, color: Rgb) {
    for row in y..y + h {
        if row < 0 || row as u32 >= buf_h {
            continue;
        }
        for col in x..x + w {
            if col < 0 || col as u32 >= buf_w {
                continue;
            }
            let idx = ((row as u32 * buf_w + col as u32) * 4) as usize;
            buf[idx] = color.b;
            buf[idx + 1] = color.g;
            buf[idx + 2] = color.r;
            buf[idx + 3] = 255;
        }
    }
}

fn fill_all(buf: &mut [u8], color: Rgb) {
    for i in (0..buf.len()).step_by(4) {
        buf[i] = color.b;
        buf[i + 1] = color.g;
        buf[i + 2] = color.r;
        buf[i + 3] = 255;
    }
}

// ---------------------------------------------------------------------------
// Bang logos (SVG rasterized once at startup, drawn scaled into the strip)

struct LogoImage {
    w: u32,
    h: u32,
    /// Premultiplied RGBA pixels (tiny-skia layout).
    rgba: Vec<u8>,
}

const LOGO_TARGET_H: u32 = 18;
const LOGO_GAP: f32 = 6.0;

fn load_logos() -> Vec<Option<LogoImage>> {
    bangs::BANGS
        .iter()
        .map(|bang| bang.logo.and_then(|svg| render_svg(svg, LOGO_TARGET_H)))
        .collect()
}

/// Rasterize an SVG into a premultiplied RGBA image fitting `target_h`
/// pixels tall (width follows the SVG aspect ratio).
fn render_svg(svg: &[u8], target_h: u32) -> Option<LogoImage> {
    let text = std::str::from_utf8(svg).ok()?;
    let tree = usvg::Tree::from_str(text, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let scale = target_h as f32 / size.height().max(size.width()).max(0.001);
    let w = (size.width() * scale).round().max(1.0) as u32;
    let h = (size.height() * scale).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    let mut pixmap_mut = pixmap.as_mut();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap_mut,
    );
    Some(LogoImage {
        w,
        h,
        rgba: pixmap.data().to_vec(),
    })
}

/// Decode a raster icon file (PNG/JPEG) scaled to fit a 36px box.
fn decode_raster_icon(bytes: &[u8]) -> Option<LogoImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = img.thumbnail(36, 36).to_rgba8();
    Some(LogoImage {
        w: img.width(),
        h: img.height(),
        rgba: img.into_raw(),
    })
}

/// Resolve an `Icon=` value to an image file on disk, if one exists.
fn resolve_icon_path(icon_name: &str) -> Option<PathBuf> {
    let icon_name = icon_name.trim();
    if icon_name.is_empty() {
        return None;
    }
    let as_path = Path::new(icon_name);
    if as_path.is_absolute() && as_path.exists() {
        return Some(as_path.to_path_buf());
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local/share/icons"));
        dirs.push(home.join(".local/share/flatpak/exports/share/icons"));
    }
    dirs.push(PathBuf::from("/usr/share/icons"));
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/icons"));
    const SIZES: &[&str] = &[
        "48x48", "64x64", "32x32", "24x24", "128x128", "256x256", "scalable",
    ];
    for dir in &dirs {
        for size in SIZES {
            for ext in ["png", "svg"] {
                let candidate = dir
                    .join("hicolor")
                    .join(size)
                    .join("apps")
                    .join(format!("{icon_name}.{ext}"));
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
        // Any installed icon theme (Adwaita, Breeze, ...), not just hicolor.
        if let Ok(themes) = std::fs::read_dir(dir) {
            for theme in themes.flatten() {
                let theme = theme.path();
                if !theme.is_dir() {
                    continue;
                }
                for size in SIZES {
                    for ext in ["png", "svg"] {
                        let candidate = theme
                            .join(size)
                            .join("apps")
                            .join(format!("{icon_name}.{ext}"));
                        if candidate.exists() {
                            return Some(candidate);
                        }
                    }
                }
            }
        }
    }
    for ext in ["png", "svg", "xpm"] {
        let candidate = PathBuf::from("/usr/share/pixmaps").join(format!("{icon_name}.{ext}"));
        if candidate.exists() {
            return Some(candidate);
        }
    }
    // Last resort: recursive search (non-standard theme layouts like
    // AdwaitaLegacy/48x48/legacy/). Prefer 48x48, then PNG over SVG.
    for dir in &dirs {
        let mut found: Vec<PathBuf> = Vec::new();
        collect_icon_candidates(dir, icon_name, 4, &mut found);
        if !found.is_empty() {
            found.sort_by_key(|path| {
                let text = path.to_string_lossy().to_lowercase();
                let size_rank = if text.contains("48x48") {
                    0
                } else if text.contains("64x64") {
                    1
                } else if text.contains("32x32") {
                    2
                } else if text.contains("scalable") {
                    3
                } else {
                    4
                };
                let ext_rank = if text.ends_with(".png") { 0 } else { 1 };
                (size_rank, ext_rank)
            });
            return found.into_iter().next();
        }
    }
    None
}

fn collect_icon_candidates(dir: &Path, icon_name: &str, depth: u8, out: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_icon_candidates(&path, icon_name, depth - 1, out);
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n == format!("{icon_name}.png") || n == format!("{icon_name}.svg"))
        {
            out.push(path);
        }
    }
}

/// Load decoded icons for every app (parallel to the app index).
fn load_app_icons(apps: &AppIndex) -> Vec<Option<LogoImage>> {
    apps.apps()
        .iter()
        .map(|app| {
            let path = resolve_icon_path(&app.icon_name)?;
            let bytes = std::fs::read(&path).ok()?;
            let is_svg = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
            if is_svg {
                render_svg(&bytes, 36)
            } else {
                decode_raster_icon(&bytes)
            }
        })
        .collect()
}

fn draw_logo(buf: &mut [u8], bw: u32, bh: u32, x: f32, y: f32, img: &LogoImage) {
    if img.w == 0 || img.h == 0 {
        return;
    }
    // Fit inside a LOGO_TARGET_H square box, centred in the column.
    let scale = (LOGO_TARGET_H as f32 / img.h as f32).min(LOGO_TARGET_H as f32 / img.w as f32);
    let target_w = ((img.w as f32) * scale).round().max(1.0) as u32;
    let target_h = ((img.h as f32) * scale).round().max(1.0) as u32;
    let offset_x = (LOGO_TARGET_H.saturating_sub(target_w) / 2) as i32;
    let offset_y = (LOGO_TARGET_H.saturating_sub(target_h) / 2) as i32;
    for dy in 0..target_h {
        let sy = (dy as f32 / scale) as u32;
        for dx in 0..target_w {
            let sx = (dx as f32 / scale) as u32;
            let si = ((sy * img.w + sx) * 4) as usize;
            if si + 3 >= img.rgba.len() {
                continue;
            }
            let a = img.rgba[si + 3] as u32;
            if a == 0 {
                continue;
            }
            let px = x as i32 + offset_x + dx as i32;
            let py = y as i32 + offset_y + dy as i32;
            if px < 0 || py < 0 || px as u32 >= bw || py as u32 >= bh {
                continue;
            }
            let idx = ((py as u32 * bw + px as u32) * 4) as usize;
            if idx + 2 >= buf.len() {
                continue;
            }
            // Premultiplied source over destination: out = src + dst*(1-a).
            let inv = 255 - a;
            buf[idx] = (img.rgba[si + 2] as u32 + buf[idx] as u32 * inv / 255).min(255) as u8;
            buf[idx + 1] =
                (img.rgba[si + 1] as u32 + buf[idx + 1] as u32 * inv / 255).min(255) as u8;
            buf[idx + 2] = (img.rgba[si] as u32 + buf[idx + 2] as u32 * inv / 255).min(255) as u8;
        }
    }
}

// ---------------------------------------------------------------------------
// Font loading

fn load_font(cfg: &Config) -> Result<fontdue::Font, String> {
    let path = find_font_path(cfg)
        .ok_or_else(|| "cannot find the configured font file (font_path / fc-match)".to_owned())?;
    let bytes =
        std::fs::read(&path).map_err(|e| format!("cannot read font {}: {e}", path.display()))?;
    fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
        .map_err(|e| format!("cannot parse font {}: {e}", path.display()))
}

fn find_font_path(cfg: &Config) -> Option<PathBuf> {
    if !cfg.window.font_path.trim().is_empty() {
        let p = PathBuf::from(cfg.window.font_path.trim());
        if p.exists() {
            return Some(p);
        }
    }
    // Ask fontconfig for the configured family.
    if let Ok(out) = Command::new("fc-match")
        .args(["-f", "%{file}", &cfg.window.font_family])
        .output()
        && let Ok(text) = String::from_utf8(out.stdout)
    {
        let candidate = PathBuf::from(text.trim());
        if candidate.exists() {
            return Some(candidate);
        }
    }
    const FALLBACKS: &[&str] = &[
        "/usr/share/fonts/TTF/IosevkaNerdFont-Regular.ttf",
        "/usr/share/fonts/TTF/IosevkaNerdFontMono-Regular.ttf",
        "/usr/share/fonts/TTF/IosevkaNerdFont-Italic.ttf",
    ];
    FALLBACKS.iter().map(PathBuf::from).find(|p| p.exists())
}

// ---------------------------------------------------------------------------
// The window app

struct App {
    conn: RustConnection,
    win: Window,
    gc: Gcontext,
    screen_w: u16,
    screen_h: u16,
    bottom: bool,
    cfg: Config,
    theme: Theme,
    renderer: Renderer,
    apps: AppIndex,
    history: History,
    history_path: Option<PathBuf>,
    /// Record submitted input to the history file (autosuggest on and
    /// not a dry run).
    record_history: bool,
    logos: Vec<Option<LogoImage>>,
    app_logos: Vec<Option<LogoImage>>,
    keymap: HashMap<(u8, u8), u32>,
    matcher: SkimMatcherV2,
    line_height: u16,
    height_px: u16,
    left_pad: f32,
    right_pad: f32,
    space_advance: f32,
    mode: Mode,
    input: Vec<char>,
    cursor: usize,
    items: Vec<Item>,
    picker_entries: Vec<PathBuf>,
    picker_filtered: Vec<PathBuf>,
    picker_ranges: Vec<(f32, f32, usize)>,
    picker_scroll: usize,
    home_dir: PathBuf,
    selection: usize,
    item_ranges: Vec<(f32, f32, usize)>,
    help_ranges: Vec<(f32, f32, usize)>,
    last_click: Option<(Instant, usize)>,
    last_input_x: f32,
    last_input_scroll: f32,
    mapped: bool,
}

pub fn run(cfg: &Config, dry_run: bool) -> Result<Option<Action>, String> {
    let (conn, screen_num) = RustConnection::connect(None)
        .map_err(|e| format!("cannot connect to X11 (is DISPLAY set?): {e}"))?;
    let setup = conn.setup();
    let screen = &setup.roots[screen_num];
    let screen_w = screen.width_in_pixels;
    let screen_h = screen.height_in_pixels;
    let bottom = cfg.window.position.trim().eq_ignore_ascii_case("bottom");
    let line_height = if cfg.window.height_px > 0 {
        cfg.window.height_px
    } else {
        31
    }
    .max(8);
    let font_pt = if cfg.window.font_size > 0 {
        cfg.window.font_size as f32
    } else {
        12.0
    };
    let font = load_font(cfg)?;
    let mut renderer = Renderer::new(font, font_pt * 96.0 / 72.0);
    let space_advance = renderer.advance(' ');
    let left_cols = cfg.interface.padding[3] as f32;
    let right_cols = cfg.interface.padding[1] as f32;
    let left_pad = (left_cols * space_advance).max(space_advance);
    let right_pad = (right_cols * space_advance).max(space_advance);

    let win = conn
        .generate_id()
        .map_err(|e| format!("cannot allocate window id: {e}"))?;
    let theme = Theme::from_interface(&cfg.interface);
    let bg_pixel = alloc_color(
        &conn,
        screen.default_colormap,
        theme.background.r as u16 * 257,
        theme.background.g as u16 * 257,
        theme.background.b as u16 * 257,
    )
    .map_err(|e| format!("cannot allocate bg color: {e}"))?
    .reply()
    .map_err(|e| format!("cannot allocate bg color: {e}"))?
    .pixel;
    let aux = CreateWindowAux::new()
        .override_redirect(1)
        .background_pixel(bg_pixel)
        .event_mask(
            EventMask::KEY_PRESS
                | EventMask::BUTTON_PRESS
                | EventMask::EXPOSURE
                | EventMask::FOCUS_CHANGE
                | EventMask::VISIBILITY_CHANGE,
        );
    create_window(
        &conn,
        0,
        win,
        screen.root,
        0,
        window_y(screen_h, line_height, bottom),
        screen_w,
        line_height,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &aux,
    )
    .map_err(|e| format!("cannot create window: {e}"))?
    .check()
    .map_err(|e| format!("cannot create window: {e}"))?;

    let gc = conn
        .generate_id()
        .map_err(|e| format!("cannot allocate gc id: {e}"))?;
    create_gc(&conn, gc, win, &CreateGCAux::new())
        .map_err(|e| format!("cannot create gc: {e}"))?
        .check()
        .map_err(|e| format!("cannot create gc: {e}"))?;

    map_window(&conn, win).map_err(|e| format!("cannot map window: {e}"))?;
    let _ = conn.flush();

    // Sync with the server so the map is processed before grabbing the
    // keyboard (grabbing an unmapped window fails). A round-trip request
    // guarantees all prior requests (including the map) have been handled.
    if let Ok(cookie) = get_window_attributes(&conn, win) {
        let _ = cookie.reply();
    }

    // Grab the keyboard (retry briefly, in case another client
    // holds it momentarily).
    let mut grabbed = false;
    let mut last_status = GrabStatus::SUCCESS;
    for _ in 0..500 {
        match grab_keyboard(&conn, false, win, 0u32, GrabMode::ASYNC, GrabMode::ASYNC) {
            Ok(cookie) => {
                if let Ok(reply) = cookie.reply() {
                    last_status = reply.status;
                    if reply.status == GrabStatus::SUCCESS {
                        grabbed = true;
                        break;
                    }
                }
            }
            Err(_) => break,
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    if !grabbed {
        let _ = destroy_window(&conn, win);
        return Err(format!(
            "cannot grab the keyboard (status: {last_status:?})"
        ));
    }

    let _ = configure_window(
        &conn,
        win,
        &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
    );
    let _ = conn.flush();
    if std::env::var_os("NIMENU_DEBUG").is_some() {
        eprintln!("nimenu: window {win:#x} {screen_w}x{line_height} mapped and grabbed");
    }

    let keymap = build_keymap(&conn, setup.min_keycode, setup.max_keycode);
    let mut apps = AppIndex::new();
    apps.load();

    let app_logos = load_app_icons(&apps);

    let (history, history_path) = if cfg.general.autosuggest {
        History::load_default()
    } else {
        (History::new(), None)
    };

    let mut app = App {
        conn,
        win,
        gc,
        screen_w,
        screen_h,
        bottom,
        cfg: cfg.clone(),
        theme: Theme::from_interface(&cfg.interface),
        renderer,
        apps,
        history,
        history_path,
        record_history: cfg.general.autosuggest && !dry_run,
        logos: load_logos(),
        app_logos,
        keymap,
        matcher: SkimMatcherV2::default(),
        line_height,
        height_px: line_height,
        left_pad,
        right_pad,
        space_advance,
        mode: Mode::Main,
        picker_entries: Vec::new(),
        picker_filtered: Vec::new(),
        picker_ranges: Vec::new(),
        picker_scroll: 0,
        home_dir: std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/")),
        input: Vec::new(),
        cursor: 0,
        items: Vec::new(),
        selection: 0,
        item_ranges: Vec::new(),
        help_ranges: Vec::new(),
        last_click: None,
        last_input_x: 0.0,
        last_input_scroll: 0.0,
        mapped: true,
    };
    app.refilter();

    let result = app.event_loop();

    let _ = ungrab_keyboard(&app.conn, 0u32);
    let _ = unmap_window(&app.conn, app.win);
    let _ = destroy_window(&app.conn, app.win);
    let _ = app.conn.flush();
    result
}

fn build_keymap(
    conn: &RustConnection,
    min_keycode: Keycode,
    max_keycode: Keycode,
) -> HashMap<(u8, u8), u32> {
    let mut map = HashMap::new();
    let count = max_keycode - min_keycode + 1;
    let reply_opt = match get_keyboard_mapping(conn, min_keycode, count) {
        Ok(cookie) => cookie.reply().ok(),
        Err(_) => None,
    };
    if let Some(reply) = reply_opt {
        let per = reply.keysyms_per_keycode.max(1) as usize;
        for (i, ks) in reply.keysyms.iter().enumerate() {
            let keycode = min_keycode + (i / per) as u8;
            map.insert((keycode, (i % per) as u8), *ks);
        }
    }
    map
}

impl App {
    fn keysym(&self, keycode: u8, shifted: bool) -> u32 {
        let level = u8::from(shifted);
        self.keymap
            .get(&(keycode, level))
            .copied()
            .or_else(|| self.keymap.get(&(keycode, 0)).copied())
            .unwrap_or(0)
    }

    fn input_text(&self) -> String {
        self.input.iter().collect()
    }

    fn set_height(&mut self, rows: u16) {
        self.height_px = self.line_height * rows.max(1);
        let _ = configure_window(
            &self.conn,
            self.win,
            &ConfigureWindowAux::new()
                .y(window_y(self.screen_h, self.height_px, self.bottom) as i32)
                .height(self.height_px as u32),
        );
        let _ = self.conn.flush();
    }

    fn event_loop(&mut self) -> Result<Option<Action>, String> {
        loop {
            self.draw().map_err(|e| format!("cannot draw: {e}"))?;
            let event = self
                .conn
                .wait_for_event()
                .map_err(|e| format!("cannot read X events: {e}"))?;
            match event {
                Event::MapNotify(_) => {
                    self.mapped = true;
                }
                Event::KeyPress(ev) => match self.on_key(ev.detail, ev.state) {
                    Flow::Continue => {}
                    Flow::Done(action) => return Ok(action),
                },
                Event::ButtonPress(ev) => {
                    if let Some(action) = self.on_button(ev.detail, ev.event_x, ev.event_y) {
                        return Ok(Some(action));
                    }
                }
                Event::FocusOut(_) if self.mapped => {
                    return Ok(None);
                }
                _ => {}
            }
        }
    }

    // -- filtering ----------------------------------------------------------

    fn refilter(&mut self) {
        self.items.clear();
        self.selection = 0;
        match self.mode {
            Mode::BangQuery(_) => {}
            Mode::Help => self.refilter_help(),
            Mode::Main => self.refilter_main(),
            Mode::Picker { .. } => self.refilter_picker(),
        }
    }

    fn refilter_main(&mut self) {
        let query = self.input_text();
        if query.starts_with('!') {
            // Bang suggestions only.
            let mut scored: Vec<(i64, usize, Item)> = Vec::new();
            let mut order = 0usize;
            let push_scored = |label: String,
                               hit: Hit,
                               order: usize,
                               scored: &mut Vec<(i64, usize, Item)>,
                               matcher: &SkimMatcherV2| {
                if query == "!" {
                    scored.push((0, order, Item { hit, label }));
                } else if let Some(score) = matcher.fuzzy_match(&label, &query) {
                    scored.push((score, order, Item { hit, label }));
                }
            };
            for bang in bangs::BANGS {
                let label = bangs::entry_label(bang);
                push_scored(label, Hit::Bang(bang), order, &mut scored, &self.matcher);
                order += 1;
            }
            for (label, hit) in [
                ("!f — Find files (fzf)", Hit::FzfFiles),
                ("!d — Find dirs (yazi)", Hit::FzfDirs),
            ] {
                push_scored(label.to_owned(), hit, order, &mut scored, &self.matcher);
                order += 1;
            }
            push_scored(
                bangs::HELP_ENTRY.to_owned(),
                Hit::Help,
                order,
                &mut scored,
                &self.matcher,
            );
            if query != "!" {
                scored.sort_by_key(|entry| std::cmp::Reverse(entry.0));
            }
            self.items = scored.into_iter().map(|(_, _, item)| item).collect();
            return;
        }

        // `app firefox`: filter apps by the rest after the prefix.
        let query = match apps_prefix_rest(&query, &self.cfg) {
            Some(rest) => rest,
            None => query,
        };

        if query.is_empty() {
            self.items = (0..self.apps.len())
                .filter_map(|index| {
                    self.apps.get(index).map(|app| Item {
                        hit: Hit::App(index),
                        label: app.name.clone(),
                    })
                })
                .collect();
            // !help is always listed (last), even before any '!' is typed.
            self.items.push(Item {
                hit: Hit::Help,
                label: bangs::HELP_ENTRY.to_owned(),
            });
            return;
        }

        let lower = query.to_lowercase();
        let mut scored: Vec<(i64, usize, Item)> = Vec::new();
        for index in 0..self.apps.len() {
            let Some(app) = self.apps.get(index) else {
                continue;
            };
            let name_lower = app.name.to_lowercase();
            if let Some(score) = self.matcher.fuzzy_match(&name_lower, &lower) {
                scored.push((
                    score,
                    index,
                    Item {
                        hit: Hit::App(index),
                        label: app.name.clone(),
                    },
                ));
            } else if self
                .matcher
                .fuzzy_match(&app.generic_name.to_lowercase(), &lower)
                .is_some()
            {
                scored.push((
                    i64::MIN / 2,
                    index,
                    Item {
                        hit: Hit::App(index),
                        label: app.name.clone(),
                    },
                ));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        self.items = scored.into_iter().map(|(_, _, item)| item).collect();
        // Append !help only when the query actually matches it (typing
        // "google" should not surface bang entries at all).
        if self
            .matcher
            .fuzzy_match(&bangs::HELP_ENTRY.to_lowercase(), &lower)
            .is_some()
        {
            self.items.push(Item {
                hit: Hit::Help,
                label: bangs::HELP_ENTRY.to_owned(),
            });
        }
    }

    fn enter_picker(&mut self, dirs: bool, initial_query: &str) {
        self.picker_entries = collect_picker_entries(&self.home_dir, dirs);
        self.mode = Mode::Picker { dirs };
        self.input = initial_query.chars().collect();
        self.cursor = self.input.len();
        self.items.clear();
        self.selection = 0;
        self.picker_scroll = 0;
        self.set_height(1 + PICKER_VISIBLE_ROWS as u16);
        self.refilter();
    }

    fn refilter_picker(&mut self) {
        let query = self.input_text().to_lowercase();
        self.picker_scroll = 0;
        if query.is_empty() {
            self.picker_filtered = self.picker_entries.clone();
            return;
        }
        let mut scored: Vec<(i64, PathBuf)> = Vec::new();
        for path in &self.picker_entries {
            let display = display_path(&self.home_dir, path).to_lowercase();
            if let Some(score) = self.matcher.fuzzy_match(&display, &query) {
                scored.push((score, path.clone()));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        self.picker_filtered = scored.into_iter().map(|(_, path)| path).collect();
    }

    fn refilter_help(&mut self) {
        let query = self.input_text().to_lowercase();
        let mut scored: Vec<(i64, usize, Item)> = Vec::new();
        for (order, bang) in bangs::BANGS.iter().enumerate() {
            let label = bangs::entry_label(bang);
            if query.is_empty() {
                scored.push((
                    0,
                    order,
                    Item {
                        hit: Hit::Bang(bang),
                        label,
                    },
                ));
            } else if let Some(score) = self.matcher.fuzzy_match(&label.to_lowercase(), &query) {
                scored.push((
                    score,
                    order,
                    Item {
                        hit: Hit::Bang(bang),
                        label,
                    },
                ));
            }
        }
        if !query.is_empty() {
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        }
        self.items = scored.into_iter().map(|(_, _, item)| item).collect();
    }

    fn selected_item(&self) -> Option<&Item> {
        self.items.get(self.selection)
    }

    fn move_selection(&mut self, delta: isize) {
        let active_len = if matches!(self.mode, Mode::Picker { .. }) {
            self.picker_filtered.len()
        } else {
            self.items.len()
        };
        if active_len == 0 {
            return;
        }
        let len = active_len as isize;
        self.selection = (self.selection as isize + delta).rem_euclid(len) as usize;
    }

    // -- editing ------------------------------------------------------------

    fn insert_char(&mut self, ch: char) {
        self.input.insert(self.cursor, ch);
        self.cursor += 1;
        self.refilter();
    }

    fn backspace(&mut self) {
        if self.cursor > 0 {
            self.input.remove(self.cursor - 1);
            self.cursor -= 1;
            self.refilter();
        }
    }

    fn delete_char(&mut self) {
        if self.cursor < self.input.len() {
            self.input.remove(self.cursor);
            self.refilter();
        }
    }

    fn delete_word(&mut self) {
        let start = word_start(&self.input, self.cursor);
        if start < self.cursor {
            self.input.drain(start..self.cursor);
            self.cursor = start;
            self.refilter();
        }
    }

    fn clear_line(&mut self) {
        if !self.input.is_empty() {
            self.input.clear();
            self.cursor = 0;
            self.refilter();
        }
    }

    // -- activation ---------------------------------------------------------

    fn search_action(&self, url: String) -> Action {
        Action::Search(url)
    }

    fn google_action(&self, query: &str) -> Action {
        Action::Search(format!(
            "https://www.google.com/search?q={}",
            urlencoding::encode(query)
        ))
    }

    fn enter_bang_query(&mut self, bang: &'static Bang) {
        self.mode = Mode::BangQuery(bang);
        self.input.clear();
        self.cursor = 0;
        self.items.clear();
        self.selection = 0;
        self.set_height(1);
    }

    fn enter_help(&mut self) {
        self.mode = Mode::Help;
        self.input.clear();
        self.cursor = 0;
        self.refilter_help();
        let rows = (self.items.len() + 1).max(1) as u16;
        self.set_height(rows);
    }

    fn back_to_main(&mut self) {
        self.mode = Mode::Main;
        self.input.clear();
        self.cursor = 0;
        self.set_height(1);
        self.refilter();
    }

    /// Dispatch a module-prefixed Main input (`gg rust`, `po reboot`)
    /// like the CLI prompt would. Apps-kind returns None: the caller
    /// falls through to the selected app (filtered by the rest).
    fn module_action(&self, input: &str) -> Option<Action> {
        match modules::resolve(input, &self.cfg) {
            modules::Resolution::Module { index, argument } => {
                let module = self.cfg.modules.get(index)?;
                modules::build_command(module, argument.as_deref(), &self.cfg)
                    .ok()
                    .map(Action::Launch)
            }
            modules::Resolution::Choices { index, query } => {
                let module = self.cfg.modules.get(index)?;
                let lower = query.to_lowercase();
                let mut best: Option<(i64, &crate::config::Choice)> = None;
                for choice in &module.choices {
                    if let Some(score) = self
                        .matcher
                        .fuzzy_match(&choice.label.to_lowercase(), &lower)
                        && best.is_none_or(|(best_score, _)| score > best_score)
                    {
                        best = Some((score, choice));
                    }
                }
                let (_, choice) = best?;
                modules::build_choice_command(module, choice, &self.cfg)
                    .ok()
                    .map(Action::Launch)
            }
            modules::Resolution::Apps { .. } | modules::Resolution::Print(_) => None,
        }
    }

    // -- history autosuggestions -------------------------------------------

    /// The string a history entry must start with to be suggested for the
    /// current mode/input, when autosuggestions apply: enabled, caret at
    /// the end of the line, and in Main or BangQuery mode.
    fn history_prefix(&self) -> Option<String> {
        if !self.cfg.general.autosuggest || self.cursor != self.input.len() {
            return None;
        }
        match &self.mode {
            Mode::Main => Some(self.input_text()),
            Mode::BangQuery(bang) => {
                let query = self.input_text();
                if query.is_empty() {
                    None
                } else {
                    Some(format!("{} {}", bang.token, query))
                }
            }
            Mode::Help | Mode::Picker { .. } => None,
        }
    }

    /// Only the part after the typed prefix — the ghost text to draw.
    fn autosuggestion_suffix(&self) -> Option<String> {
        let prefix = self.history_prefix()?;
        let entry = self.history.suggest(&prefix)?;
        Some(suggestion_suffix(entry, &prefix))
    }

    /// Replace the input with the autosuggestion. Returns false when
    /// there is nothing to accept.
    fn accept_autosuggestion(&mut self) -> bool {
        let Some(prefix) = self.history_prefix() else {
            return false;
        };
        let Some(entry) = self.history.suggest(&prefix).map(str::to_owned) else {
            return false;
        };
        self.input = match &self.mode {
            // The editable text omits the bang token already shown as
            // the prompt sign.
            Mode::BangQuery(bang) => suggestion_suffix(&entry, &format!("{} ", bang.token))
                .chars()
                .collect(),
            _ => entry.chars().collect(),
        };
        self.cursor = self.input.len();
        self.refilter();
        true
    }

    /// The history entry to record if the current input is submitted,
    /// for modes where the input line is a query (not Help/Picker).
    fn history_candidate(&self) -> Option<String> {
        if !self.record_history {
            return None;
        }
        match &self.mode {
            Mode::Main => Some(self.input_text()),
            Mode::BangQuery(bang) => Some(format!("{} {}", bang.token, self.input_text())),
            Mode::Help | Mode::Picker { .. } => None,
        }
    }

    fn activate(&mut self, force_search: bool) -> Flow {
        let candidate = self.history_candidate();
        let flow = self.activate_inner(force_search);
        // Only an actual submission (not a mode transition such as
        // entering a bang prompt) goes into the history.
        if matches!(flow, Flow::Done(Some(_)))
            && let Some(entry) = candidate
        {
            self.history.record(&entry, self.history_path.as_deref());
        }
        flow
    }

    fn activate_inner(&mut self, force_search: bool) -> Flow {
        match self.mode.clone() {
            Mode::Picker { .. } => {
                let _ = force_search;
                return match self.picker_filtered.get(self.selection).cloned() {
                    Some(path) => Flow::Done(Some(Action::OpenPath(path))),
                    None => Flow::Continue,
                };
            }
            Mode::BangQuery(token) => {
                let query = self.input_text();
                let query = query.trim();
                if query.is_empty() {
                    return Flow::Continue;
                }
                return Flow::Done(Some(self.search_action(bangs::search_url(token, query))));
            }
            Mode::Help => {
                if let Some(Item {
                    hit: Hit::Bang(bang),
                    ..
                }) = self.selected_item().cloned()
                {
                    self.enter_bang_query(bang);
                }
                return Flow::Continue;
            }
            Mode::Main => {}
        }

        let input = self.input_text();

        if force_search {
            if let Some((bang, query)) = bangs::parse_typed(&input) {
                if query.is_empty() {
                    self.enter_bang_query(bang);
                    return Flow::Continue;
                }
                return Flow::Done(Some(self.search_action(bangs::search_url(bang, &query))));
            }
            let q = input.trim();
            if q.is_empty() {
                return Flow::Done(None);
            }
            return Flow::Done(Some(self.google_action(q)));
        }

        // Typed fzf bangs: "!fzf notes", "!f notes", "!d docs" open the
        // in-window picker with the rest as its initial query.
        if let Some(rest) = strip_token_prefix(&input, &["!fzf", "!f"]) {
            self.enter_picker(false, &rest);
            return Flow::Continue;
        }
        if let Some(rest) = strip_token_prefix(&input, &["!d"]) {
            self.enter_picker(true, &rest);
            return Flow::Continue;
        }

        // Typed bang with a query: "!yt lofi beats".
        if let Some((bang, query)) = bangs::parse_typed(&input) {
            if query.is_empty() {
                self.enter_bang_query(bang);
                return Flow::Continue;
            }
            return Flow::Done(Some(self.search_action(bangs::search_url(bang, &query))));
        }

        // Module-prefixed input ("gg rust", "po reboot") dispatches
        // like the CLI prompt instead of launching an app or falling
        // back to a Google search. Apps-kind ("app firefox") falls
        // through to the selected app, filtered by the rest above.
        if module_prefix_rest(&input, &self.cfg).is_some()
            && !matches!(
                modules::resolve(&input, &self.cfg),
                modules::Resolution::Apps { .. }
            )
        {
            return match self.module_action(&input) {
                Some(action) => Flow::Done(Some(action)),
                None => Flow::Continue,
            };
        }

        match self.selected_item().cloned() {
            Some(Item {
                hit: Hit::App(index),
                ..
            }) => {
                match self
                    .apps
                    .get(index)
                    .and_then(|app| app.command(&self.cfg).ok())
                {
                    Some(spec) => Flow::Done(Some(Action::Launch(spec))),
                    None => Flow::Continue,
                }
            }
            Some(Item {
                hit: Hit::Bang(bang),
                ..
            }) => {
                self.enter_bang_query(bang);
                Flow::Continue
            }
            Some(Item {
                hit: Hit::FzfFiles, ..
            }) => {
                self.enter_picker(false, "");
                Flow::Continue
            }
            Some(Item {
                hit: Hit::FzfDirs, ..
            }) => {
                self.enter_picker(true, "");
                Flow::Continue
            }
            Some(Item { hit: Hit::Help, .. }) => {
                self.enter_help();
                Flow::Continue
            }
            None => {
                let q = input.trim();
                if q.is_empty() {
                    Flow::Done(None)
                } else {
                    Flow::Done(Some(self.google_action(q)))
                }
            }
        }
    }

    fn complete(&mut self) {
        match self.mode {
            Mode::Picker { .. } => {
                self.activate(false);
            }
            Mode::BangQuery(_) => {
                self.accept_autosuggestion();
            }
            Mode::Help => {
                if let Some(Item {
                    hit: Hit::Bang(bang),
                    ..
                }) = self.selected_item().cloned()
                {
                    self.enter_bang_query(bang);
                }
            }
            Mode::Main => {
                let Some(item) = self.selected_item().cloned() else {
                    // Nothing to complete from the list: fall back to
                    // accepting the history autosuggestion, if any.
                    self.accept_autosuggestion();
                    return;
                };
                match item.hit {
                    Hit::App(_) => {
                        self.input = item.label.chars().collect();
                        self.cursor = self.input.len();
                        self.refilter();
                    }
                    Hit::Bang(bang) => {
                        self.enter_bang_query(bang);
                    }
                    Hit::FzfFiles => {
                        self.enter_picker(false, "");
                    }
                    Hit::FzfDirs => {
                        self.enter_picker(true, "");
                    }
                    Hit::Help => self.enter_help(),
                }
            }
        }
    }

    fn on_escape(&mut self) -> Flow {
        match self.mode {
            Mode::Main => Flow::Done(None),
            Mode::BangQuery(_) | Mode::Help | Mode::Picker { .. } => {
                self.back_to_main();
                Flow::Continue
            }
        }
    }

    fn on_left(&mut self) {
        match self.mode {
            Mode::Main | Mode::Help | Mode::Picker { .. } => {
                self.move_selection(-1);
                if !matches!(self.mode, Mode::Help) {
                    self.cursor = self.input.len();
                }
            }
            Mode::BangQuery(_) => {
                self.cursor = self.cursor.saturating_sub(1);
            }
        }
    }

    fn on_right(&mut self) {
        // At the end of the line, Right accepts the history
        // autosuggestion (zsh-style) instead of moving the selection.
        if self.cursor == self.input.len() && self.accept_autosuggestion() {
            return;
        }
        match self.mode {
            Mode::Main | Mode::Help | Mode::Picker { .. } => {
                self.move_selection(1);
                if !matches!(self.mode, Mode::Help) {
                    self.cursor = self.input.len();
                }
            }
            Mode::BangQuery(_) => {
                self.cursor = (self.cursor + 1).min(self.input.len());
            }
        }
    }

    fn on_up(&mut self) {
        match self.mode {
            Mode::Help | Mode::Picker { .. } => self.move_selection(-1),
            _ => {
                self.cursor = self.cursor.saturating_sub(1);
            }
        }
    }

    fn on_down(&mut self) {
        match self.mode {
            Mode::Help | Mode::Picker { .. } => self.move_selection(1),
            _ => {
                self.cursor = (self.cursor + 1).min(self.input.len());
            }
        }
    }

    fn on_key(&mut self, keycode: u8, state: KeyButMask) -> Flow {
        let control = state.contains(KeyButMask::CONTROL);
        let alt = state.contains(KeyButMask::MOD1);
        let shift = state.contains(KeyButMask::SHIFT);
        let ks0 = self.keysym(keycode, false);
        let ks = self.keysym(keycode, shift);

        match ks0 {
            KEY_ESCAPE => return self.on_escape(),
            KEY_RETURN | KEY_KP_ENTER | KEY_LINEFEED => {
                return self.activate(control || shift);
            }
            KEY_TAB => {
                if shift {
                    self.move_selection(-1);
                } else if matches!(self.mode, Mode::Picker { .. }) {
                    return self.activate(false);
                } else {
                    self.complete();
                }
                return Flow::Continue;
            }
            KEY_ISO_LEFT_TAB => {
                self.move_selection(-1);
                return Flow::Continue;
            }
            KEY_BACKSPACE => {
                self.backspace();
                return Flow::Continue;
            }
            KEY_DELETE => {
                self.delete_char();
                return Flow::Continue;
            }
            KEY_HOME => {
                self.cursor = 0;
                return Flow::Continue;
            }
            KEY_END => {
                self.cursor = self.input.len();
                return Flow::Continue;
            }
            KEY_LEFT => {
                if control || alt {
                    self.cursor = word_start(&self.input, self.cursor);
                } else {
                    self.on_left();
                }
                return Flow::Continue;
            }
            KEY_RIGHT => {
                if control || alt {
                    self.cursor = word_end(&self.input, self.cursor);
                } else {
                    self.on_right();
                }
                return Flow::Continue;
            }
            KEY_UP => {
                self.on_up();
                return Flow::Continue;
            }
            KEY_DOWN => {
                self.on_down();
                return Flow::Continue;
            }
            KEY_PAGE_UP => {
                self.move_selection(-10);
                return Flow::Continue;
            }
            KEY_PAGE_DOWN => {
                self.move_selection(10);
                return Flow::Continue;
            }
            _ => {}
        }

        if control {
            if let Some(ch) = keysym_to_char(ks) {
                match ch.to_ascii_lowercase() {
                    'a' => self.cursor = 0,
                    'e' => self.cursor = self.input.len(),
                    'u' => self.clear_line(),
                    'w' => self.delete_word(),
                    'k' => {
                        self.input.truncate(self.cursor);
                        self.refilter();
                    }
                    'd' => self.delete_char(),
                    'h' => self.backspace(),
                    'f' => {
                        self.accept_autosuggestion();
                    }
                    'n' => self.move_selection(1),
                    'p' => self.move_selection(-1),
                    'c' => return Flow::Done(None),
                    _ => {}
                }
            }
            return Flow::Continue;
        }
        if alt {
            return Flow::Continue;
        }
        if let Some(ch) = keysym_to_char(ks) {
            self.insert_char(ch);
        }
        Flow::Continue
    }

    fn on_button(&mut self, button: u8, x: i16, y: i16) -> Option<Action> {
        match button {
            4 => {
                self.move_selection(-1);
                None
            }
            5 => {
                self.move_selection(1);
                None
            }
            1 => {
                let fx = x as f32;
                let fy = y as f32;
                if matches!(self.mode, Mode::Picker { .. }) {
                    let hit = self
                        .picker_ranges
                        .iter()
                        .find(|&&(y0, y1, _)| fy >= y0 && fy < y1)
                        .map(|&(_, _, idx)| idx);
                    if let Some(index) = hit {
                        self.selection = index;
                        let now = Instant::now();
                        let is_double = matches!(
                            self.last_click,
                            Some((t, clicked)) if clicked == index
                                && now.duration_since(t) < Duration::from_millis(450)
                        );
                        if is_double {
                            self.last_click = None;
                            return match self.activate(false) {
                                Flow::Done(action) => action,
                                Flow::Continue => None,
                            };
                        }
                        self.last_click = Some((now, index));
                    }
                    return None;
                }
                if matches!(self.mode, Mode::Help) {
                    let hit = self
                        .help_ranges
                        .iter()
                        .find(|&&(y0, y1, _)| fy >= y0 && fy < y1)
                        .map(|&(_, _, idx)| idx);
                    if let Some(index) = hit {
                        self.selection = index;
                        return match self.activate(false) {
                            Flow::Done(action) => action,
                            Flow::Continue => None,
                        };
                    }
                    return None;
                }
                if let Some(&(_, _, index)) = self
                    .item_ranges
                    .iter()
                    .find(|&&(x0, x1, _)| fx >= x0 && fx < x1)
                {
                    self.selection = index;
                    let now = Instant::now();
                    let is_double = matches!(
                        self.last_click,
                        Some((t, clicked)) if clicked == index
                            && now.duration_since(t) < Duration::from_millis(450)
                    );
                    if is_double {
                        self.last_click = None;
                        return match self.activate(false) {
                            Flow::Done(action) => action,
                            Flow::Continue => None,
                        };
                    }
                    self.last_click = Some((now, index));
                    return None;
                }
                // Click in the input area: place the caret.
                self.cursor = self.caret_at(fx);
                self.last_click = None;
                None
            }
            _ => None,
        }
    }

    fn caret_at(&mut self, fx: f32) -> usize {
        let rel = fx - self.last_input_x + self.last_input_scroll;
        if rel <= 0.0 {
            return 0;
        }
        let mut acc = 0.0f32;
        let input = self.input.clone();
        for (i, ch) in input.iter().enumerate() {
            acc += self.renderer.advance(*ch);
            if rel < acc {
                return i;
            }
        }
        self.input.len()
    }

    // -- drawing ------------------------------------------------------------

    fn baseline_for(&self, row_top: f32) -> f32 {
        row_top + (self.line_height as f32 + self.renderer.cap_height) / 2.0
    }

    fn draw(&mut self) -> Result<(), String> {
        let w = self.screen_w as u32;
        let h = self.height_px as u32;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        fill_all(&mut buf, self.theme.background);
        match self.mode.clone() {
            Mode::Main => self.draw_main(&mut buf, w),
            Mode::BangQuery(bang) => self.draw_query(&mut buf, w, bang),
            Mode::Help => self.draw_help(&mut buf, w),
            Mode::Picker { dirs } => self.draw_picker(&mut buf, w, dirs),
        }
        let _ = configure_window(
            &self.conn,
            self.win,
            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        );
        put_image(
            &self.conn,
            ImageFormat::Z_PIXMAP,
            self.win,
            self.gc,
            w as u16,
            h as u16,
            0,
            0,
            0,
            24,
            &buf,
        )
        .map_err(|e| format!("put_image: {e}"))?
        .check()
        .map_err(|e| format!("put_image: {e}"))?;
        self.conn.flush().map_err(|e| format!("flush: {e}"))?;
        Ok(())
    }

    /// Draw the input text (with caret) starting at `start_x`; returns the
    /// visible end x. Records origin/scroll for mouse caret placement.
    fn draw_input(
        &mut self,
        buf: &mut [u8],
        bw: u32,
        x0: f32,
        baseline: f32,
        row_top: f32,
        limit_x: f32,
    ) -> f32 {
        let bh = self.height_px as u32;
        self.last_input_x = x0;
        let text: String = self.input.iter().collect();
        let total_w = self.renderer.text_width(&text);
        let avail = (limit_x - x0).max(0.0);
        let caret_rel: f32 = self.input[..self.cursor]
            .iter()
            .map(|c| self.renderer.advance(*c))
            .sum();
        let mut scroll = 0.0f32;
        if caret_rel >= avail && avail > 0.0 {
            scroll = caret_rel - avail + self.space_advance;
        }
        self.last_input_scroll = scroll;

        // History autosuggestion ghost (only when the caret is at the
        // end, where the suffix continues the typed text).
        let suggestion = self.autosuggestion_suffix();

        // Text (clipped per-pixel by the draw helpers).
        let mut pen = x0 - scroll;
        for ch in text.chars() {
            pen += self
                .renderer
                .draw_glyph(buf, bw, bh, pen, baseline, ch, self.theme.text);
        }

        // Ghost suffix, dimmed, clipped at the input segment edge.
        if let Some(suffix) = &suggestion {
            let mut ghost_pen = pen;
            for ch in suffix.chars() {
                if ghost_pen >= limit_x {
                    break;
                }
                ghost_pen += self.renderer.draw_glyph(
                    buf,
                    bw,
                    bh,
                    ghost_pen,
                    baseline,
                    ch,
                    self.theme.suggestion,
                );
            }
        }

        // Caret block.
        let caret_x = x0 + caret_rel - scroll;
        let caret_ch = self
            .input
            .get(self.cursor)
            .copied()
            .or_else(|| suggestion.as_ref().and_then(|suffix| suffix.chars().next()))
            .unwrap_or(' ');
        let caret_w = self.renderer.advance(caret_ch).max(2.0);
        let cap = self.renderer.cap_height;
        let cy = row_top + (self.line_height as f32 - cap) / 2.0;
        fill_rect(
            buf,
            bw,
            bh,
            caret_x as i32,
            cy as i32,
            caret_w.ceil() as i32,
            cap.ceil() as i32,
            self.theme.text,
        );
        if self.cursor < self.input.len() {
            let c = self.input[self.cursor];
            self.renderer
                .draw_glyph(buf, bw, bh, caret_x, baseline, c, self.theme.background);
        } else if let Some(c) = suggestion.as_ref().and_then(|suffix| suffix.chars().next()) {
            // Caret sits on the first ghost character, like a character
            // under the caret in the middle of the line.
            self.renderer
                .draw_glyph(buf, bw, bh, caret_x, baseline, c, self.theme.background);
        }

        x0 + (total_w - scroll).min(avail)
    }

    /// End x of the fixed input segment that starts at `start_x`.
    fn segment_end(&self, start_x: f32) -> f32 {
        let want = segment_width_px(
            self.cfg.interface.input_width,
            self.screen_w,
            self.space_advance,
        );
        let max_seg = (self.screen_w as f32 - start_x - self.right_pad).max(0.0);
        start_x + want.min(max_seg)
    }

    fn item_logo<'a>(&'a self, item: &Item) -> Option<&'a LogoImage> {
        if !self.cfg.interface.show_icons {
            return None;
        }
        match &item.hit {
            Hit::App(index) => self.app_logos.get(*index).and_then(|logo| logo.as_ref()),
            Hit::Bang(bang) => {
                let index = bangs::BANGS.iter().position(|b| b.token == bang.token)?;
                self.logos.get(index).and_then(|logo| logo.as_ref())
            }
            _ => None,
        }
    }

    fn draw_main(&mut self, buf: &mut [u8], bw: u32) {
        let bh = self.height_px as u32;
        let baseline = self.baseline_for(0.0);
        let limit_x = bw as f32 - self.right_pad;
        let seg_end = self.segment_end(self.left_pad);
        let _input_end = self.draw_input(buf, bw, self.left_pad, baseline, 0.0, seg_end);

        self.item_ranges.clear();
        if self.items.is_empty() {
            return;
        }
        // Gap between the input segment and the item list (may contain
        // divider characters); at least one space so they never touch.
        let gap = &self.cfg.interface.gap_after_input;
        let gap_w = self.renderer.text_width(gap).max(self.space_advance);
        if !gap.is_empty() {
            self.renderer
                .draw_text(buf, bw, bh, seg_end, baseline, gap, self.theme.separator);
        }
        let items_x = seg_end + gap_w;
        if items_x >= limit_x {
            return;
        }
        let avail = limit_x - items_x;

        // Item widths (logo column when present + label; one space
        // between items).
        let mut widths: Vec<f32> = Vec::with_capacity(self.items.len());
        for item in &self.items {
            let mut w = self.renderer.text_width(&item.label);
            if self.item_logo(item).is_some() {
                w += LOGO_TARGET_H as f32 + LOGO_GAP;
            }
            widths.push(w);
        }
        let total: f32 = widths.iter().sum::<f32>()
            + self.space_advance * (widths.len().saturating_sub(1)) as f32;

        // Scroll so the selected item is visible.
        let (mut sel_start, mut sel_end) = (0.0f32, 0.0f32);
        {
            let mut acc = 0.0f32;
            for (i, w) in widths.iter().enumerate() {
                if i == self.selection {
                    sel_start = acc;
                    sel_end = acc + w;
                    break;
                }
                acc += w + self.space_advance;
            }
        }
        let mut scroll = 0.0f32;
        if sel_end > avail {
            scroll = sel_end - avail;
        }
        if sel_start < scroll {
            scroll = sel_start;
        }

        let mut pen = items_x - scroll;
        for (index, item) in self.items.clone().iter().enumerate() {
            let label_w = widths[index];
            let x0 = pen;
            let x1 = pen + label_w;
            if x1 > items_x && x0 < items_x + avail {
                let selected = index == self.selection;
                if selected {
                    fill_rect(
                        buf,
                        bw,
                        bh,
                        x0.max(items_x) as i32,
                        0,
                        (x1.min(items_x + avail) - x0.max(items_x)).ceil() as i32,
                        self.line_height as i32,
                        self.theme.selection_bg,
                    );
                }
                let text_x = if let Some(logo) = self.item_logo(item) {
                    draw_logo(
                        buf,
                        bw,
                        bh,
                        x0,
                        (self.line_height as f32 - LOGO_TARGET_H as f32) / 2.0,
                        logo,
                    );
                    x0 + LOGO_TARGET_H as f32 + LOGO_GAP
                } else {
                    x0
                };
                self.draw_label(buf, bw, baseline, text_x, item, selected);
                self.item_ranges
                    .push((x0.max(items_x), x1.min(items_x + avail), index));
            }
            pen = x1 + self.space_advance;
        }

        // Overflow arrows.
        if scroll > 0.0 {
            self.draw_arrow(buf, bw, items_x, baseline, '<');
        }
        if scroll + avail < total {
            self.draw_arrow(buf, bw, items_x + avail - self.space_advance, baseline, '>');
        }
    }

    fn draw_arrow(&mut self, buf: &mut [u8], bw: u32, x: f32, baseline: f32, arrow: char) {
        let bh = self.height_px as u32;
        fill_rect(
            buf,
            bw,
            bh,
            x as i32,
            0,
            self.space_advance.ceil() as i32,
            self.line_height as i32,
            self.theme.background,
        );
        self.renderer
            .draw_glyph(buf, bw, bh, x, baseline, arrow, self.theme.separator);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_label(
        &mut self,
        buf: &mut [u8],
        bw: u32,
        baseline: f32,
        x0: f32,
        item: &Item,
        selected: bool,
    ) {
        let bh = self.height_px as u32;
        let fg = if selected {
            self.theme.selection_fg
        } else {
            self.theme.text
        };
        self.renderer
            .draw_text(buf, bw, bh, x0, baseline, &item.label, fg);
    }

    fn draw_query(&mut self, buf: &mut [u8], bw: u32, bang: &'static Bang) {
        let baseline = self.baseline_for(0.0);
        let prompt = format!("{} ", bang.token);
        let prompt_w = self.renderer.text_width(&prompt);
        self.renderer.draw_text(
            buf,
            bw,
            self.height_px as u32,
            self.left_pad,
            baseline,
            &prompt,
            self.theme.prompt,
        );
        let seg_end = self.segment_end(self.left_pad);
        self.draw_input(buf, bw, self.left_pad + prompt_w, baseline, 0.0, seg_end);
    }

    fn draw_picker(&mut self, buf: &mut [u8], bw: u32, dirs: bool) {
        let bh = self.height_px as u32;
        let total_rows = 1 + PICKER_VISIBLE_ROWS;
        let prompt_row = if self.bottom {
            (total_rows - 1) as f32
        } else {
            0.0
        };
        let prompt_top = prompt_row * self.line_height as f32;
        let prompt = if dirs { "dirs> " } else { "files> " };
        let prompt_w = self.renderer.text_width(prompt);
        let baseline0 = self.baseline_for(prompt_top);
        self.renderer.draw_text(
            buf,
            bw,
            bh,
            self.left_pad,
            baseline0,
            prompt,
            self.theme.prompt,
        );
        let seg_end = self.segment_end(self.left_pad);
        self.draw_input(
            buf,
            bw,
            self.left_pad + prompt_w,
            baseline0,
            prompt_top,
            seg_end,
        );

        if self.selection < self.picker_scroll {
            self.picker_scroll = self.selection;
        } else if self.selection >= self.picker_scroll + PICKER_VISIBLE_ROWS {
            self.picker_scroll = self.selection - PICKER_VISIBLE_ROWS + 1;
        }

        self.picker_ranges.clear();
        let limit_x = bw as f32 - self.right_pad;
        let avail_w = (limit_x - self.left_pad).max(0.0);
        for (pos, path) in self
            .picker_filtered
            .iter()
            .skip(self.picker_scroll)
            .take(PICKER_VISIBLE_ROWS)
            .enumerate()
        {
            let index = self.picker_scroll + pos;
            let row_index = if self.bottom {
                (PICKER_VISIBLE_ROWS - 1 - pos) as f32
            } else {
                (pos + 1) as f32
            };
            let row_top = row_index * self.line_height as f32;
            let baseline = self.baseline_for(row_top);
            let selected = index == self.selection;
            if selected {
                fill_rect(
                    buf,
                    bw,
                    bh,
                    0,
                    row_top as i32,
                    bw as i32,
                    self.line_height as i32,
                    self.theme.selection_bg,
                );
            }
            let display = display_path(&self.home_dir, path);
            let shown = truncate_to_width(&mut self.renderer, &display, avail_w);
            self.renderer.draw_text(
                buf,
                bw,
                bh,
                self.left_pad,
                baseline,
                &shown,
                if selected {
                    self.theme.selection_fg
                } else {
                    self.theme.text
                },
            );
            self.picker_ranges
                .push((row_top, row_top + self.line_height as f32, index));
        }
    }

    fn draw_help(&mut self, buf: &mut [u8], bw: u32) {
        let bh = self.height_px as u32;
        // Prompt row (bottom row when anchored at the bottom edge, with
        // entries stacked above it).
        let total_rows = (self.items.len() + 1) as f32;
        let prompt_row = if self.bottom { total_rows - 1.0 } else { 0.0 };
        let prompt_top = prompt_row * self.line_height as f32;
        let prompt = "!help ";
        let prompt_w = self.renderer.text_width(prompt);
        let baseline0 = self.baseline_for(prompt_top);
        self.renderer.draw_text(
            buf,
            bw,
            bh,
            self.left_pad,
            baseline0,
            prompt,
            self.theme.prompt,
        );
        let seg_end = self.segment_end(self.left_pad);
        self.draw_input(
            buf,
            bw,
            self.left_pad + prompt_w,
            baseline0,
            prompt_top,
            seg_end,
        );

        self.help_ranges.clear();
        for (i, item) in self.items.clone().iter().enumerate() {
            let row_index = if self.bottom {
                total_rows - 2.0 - i as f32
            } else {
                i as f32 + 1.0
            };
            let row_top = row_index * self.line_height as f32;
            let baseline = self.baseline_for(row_top);
            let selected = i == self.selection;
            if selected {
                fill_rect(
                    buf,
                    bw,
                    bh,
                    0,
                    row_top as i32,
                    bw as i32,
                    self.line_height as i32,
                    self.theme.selection_bg,
                );
            }
            if let Some(logo) = self.item_logo(item) {
                draw_logo(
                    buf,
                    bw,
                    bh,
                    self.left_pad,
                    row_top + (self.line_height as f32 - LOGO_TARGET_H as f32) / 2.0,
                    logo,
                );
            }
            self.draw_label(
                buf,
                bw,
                baseline,
                self.left_pad + LOGO_TARGET_H as f32 + LOGO_GAP,
                item,
                selected,
            );
            self.help_ranges
                .push((row_top, row_top + self.line_height as f32, i));
        }
    }
}

/// The part of a history `entry` beyond the typed `prefix` (by chars,
/// since a case-insensitive prefix match can differ in byte length).
fn suggestion_suffix(entry: &str, prefix: &str) -> String {
    entry.chars().skip(prefix.chars().count()).collect()
}

/// Width of the fixed input segment: `input_width` columns when set,
/// otherwise a quarter of the screen width.
fn segment_width_px(input_width_cols: u16, screen_w: u16, space_advance: f32) -> f32 {
    if input_width_cols > 0 {
        input_width_cols as f32 * space_advance
    } else {
        screen_w as f32 / 4.0
    }
}

/// Y coordinate of the window's top edge for a strip of the given
/// height anchored at the top (0) or bottom of the screen.
fn window_y(screen_h: u16, height: u16, bottom: bool) -> i16 {
    if bottom {
        screen_h.saturating_sub(height) as i16
    } else {
        0
    }
}

fn word_start(input: &[char], cursor: usize) -> usize {
    let mut index = cursor;
    while index > 0 && input[index - 1].is_whitespace() {
        index -= 1;
    }
    while index > 0 && !input[index - 1].is_whitespace() {
        index -= 1;
    }
    index
}

fn word_end(input: &[char], cursor: usize) -> usize {
    let mut index = cursor;
    while index < input.len() && input[index].is_whitespace() {
        index += 1;
    }
    while index < input.len() && !input[index].is_whitespace() {
        index += 1;
    }
    index
}

fn keysym_to_char(ks: u32) -> Option<char> {
    match ks {
        0x20..=0x7E => char::from_u32(ks),
        0xA0..=0xFF => char::from_u32(ks),
        0x0100_0000..=0x0110_FFFF => char::from_u32(ks - 0x0100_0000),
        _ => None,
    }
}

const PICKER_VISIBLE_ROWS: usize = 10;
const PICKER_MAX_ENTRIES: usize = 8000;
const PICKER_PRUNED: &[&str] = &[
    ".cache",
    ".git",
    "node_modules",
    "target",
    ".rustup",
    ".cargo",
];

/// Collect files (or directories) under `home` for the in-window picker,
/// pruning cache/build/vendor trees. Sorted by path, capped.
fn collect_picker_entries(home: &Path, dirs_only: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk_picker(home, dirs_only, &mut out);
    out.sort();
    out.truncate(PICKER_MAX_ENTRIES);
    out
}

fn walk_picker(dir: &Path, dirs_only: bool, out: &mut Vec<PathBuf>) {
    if out.len() >= PICKER_MAX_ENTRIES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= PICKER_MAX_ENTRIES {
            return;
        }
        if PICKER_PRUNED.contains(&entry.file_name().to_string_lossy().as_ref()) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        let is_dir = file_type.is_dir();
        if dirs_only {
            if is_dir {
                out.push(path.clone());
            }
        } else if !is_dir {
            out.push(path.clone());
        }
        if is_dir {
            walk_picker(&path, dirs_only, out);
        }
    }
}

/// "~/sub/file.txt" style display for paths under home.
fn display_path(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rel) if rel.as_os_str().is_empty() => "~".to_owned(),
        Ok(rel) => format!("~/{}", rel.display()),
        Err(_) => path.display().to_string(),
    }
}

/// Shorten `text` from the left (with an ellipsis) until it fits `max_w`.
fn truncate_to_width(renderer: &mut Renderer, text: &str, max_w: f32) -> String {
    if renderer.text_width(text) <= max_w {
        return text.to_owned();
    }
    let ellipsis_w = renderer.advance('…');
    let mut kept = String::new();
    let mut width = ellipsis_w;
    for ch in text.chars().rev() {
        let adv = renderer.advance(ch);
        if width + adv > max_w {
            break;
        }
        kept.push(ch);
        width += adv;
    }
    let mut out = String::from("…");
    out.extend(kept.chars().rev());
    out
}

/// Open a picked path: yazi in a terminal for directories when available,
/// otherwise the default handler (xdg-open). Prints the path in dry-run.
pub fn open_path(path: &Path, dry_run: bool) {
    if dry_run {
        println!("{}", path.display());
        return;
    }
    if path.is_dir()
        && let Some(yazi) = which("yazi")
    {
        run_in_terminal(Path::new(&yazi), &path.to_string_lossy());
        return;
    }
    let _ = Command::new("xdg-open")
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Open a search URL (or print it in dry-run mode).
pub fn open_url(url: &str, dry_run: bool) {
    if dry_run {
        println!("{url}");
        return;
    }
    let _ = Command::new("xdg-open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// If `input` starts with one of `tokens` followed by whitespace (or is
/// exactly the token), return the trimmed rest.
fn strip_token_prefix(input: &str, tokens: &[&str]) -> Option<String> {
    for token in tokens {
        if input == *token {
            return Some(String::new());
        }
        if let Some(rest) = input.strip_prefix(token)
            && rest.starts_with(char::is_whitespace)
        {
            return Some(rest.trim().to_owned());
        }
    }
    None
}

/// If `input` starts with an apps-kind module prefix followed by
/// whitespace (`app firefox`), return the rest to filter apps by.
fn apps_prefix_rest(input: &str, config: &Config) -> Option<String> {
    let first = input.split_whitespace().next()?;
    let (_, module) = config.module(first)?;
    if !modules::is_apps(module) {
        return None;
    }
    let rest = input.strip_prefix(first)?;
    if rest.is_empty() || !rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some(rest.trim_start().to_owned())
}

/// If `input` starts with a known module prefix and a non-empty rest
/// (`gg rust`, `po reboot`), return the module index and the rest.
fn module_prefix_rest(input: &str, config: &Config) -> Option<(usize, String)> {
    let first = input.split_whitespace().next()?;
    let (index, _) = config.module(first)?;
    let rest = input.strip_prefix(first)?.trim();
    if rest.is_empty() {
        return None;
    }
    Some((index, rest.to_owned()))
}

/// Open the fzf file/dir picker in a themed terminal (used by the
/// `!f`/`!fzf`/`!d` bangs, both interactive and via the CLI prompt).
pub fn open_fzf_picker(files: bool, query: &str, dry_run: bool) {
    let name = if files { "fzf-files" } else { "fzf-dirs" };
    if dry_run {
        println!("{name}: {query}");
        return;
    }
    let bin = helper_path(name);
    run_in_terminal(&bin, query);
}

fn helper_path(name: &str) -> PathBuf {
    if let Some(home) = std::env::var_os("HOME") {
        let candidate = PathBuf::from(home).join(".local/bin").join(name);
        if candidate.exists() {
            return candidate;
        }
    }
    PathBuf::from(name)
}

fn which(cmd: &str) -> Option<String> {
    for candidate in [
        format!("/usr/sbin/{cmd}"),
        format!("/usr/bin/{cmd}"),
        format!("/usr/local/bin/{cmd}"),
    ] {
        if Path::new(&candidate).exists() {
            return Some(candidate);
        }
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(cmd);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

fn run_in_terminal(bin: &Path, query: &str) {
    let mut term = std::env::var("TERMINAL")
        .ok()
        .filter(|t| !t.trim().is_empty());
    if term.is_none() {
        for candidate in modules::AUTO_TERMINALS {
            if let Some(found) = which(candidate) {
                term = Some(found);
                break;
            }
        }
    }
    let Some(term) = term else { return };
    let mut cmd = Command::new(&term);
    match Path::new(&term)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
    {
        "ghostty" => {
            cmd.args([
                "--class=com.example.fzf",
                "--background=#282828",
                "--foreground=#EBE6DF",
                "--font-family=Iosevka Nerd Font",
                "--font-size=12",
                "-e",
            ]);
        }
        "xterm" => {
            cmd.args([
                "-class",
                "com.example.fzf",
                "-T",
                "fzf",
                "-fa",
                "Iosevka Nerd Font",
                "-fs",
                "12",
                "-bg",
                "#282828",
                "-fg",
                "#EBE6DF",
                "-e",
            ]);
        }
        _ => {
            cmd.arg("-e");
        }
    }
    let _ = cmd
        .arg(bin)
        .arg(query)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_width_uses_columns_when_configured() {
        assert_eq!(segment_width_px(36, 1920, 9.0), 324.0);
    }

    #[test]
    fn segment_width_defaults_to_quarter_screen() {
        assert_eq!(segment_width_px(0, 1920, 9.0), 480.0);
    }

    #[test]
    fn suggestion_suffix_drops_the_typed_prefix() {
        assert_eq!(suggestion_suffix("gg rust macros", "gg ru"), "st macros");
        assert_eq!(suggestion_suffix("!yt lofi beats", "!yt "), "lofi beats");
        assert_eq!(
            suggestion_suffix("héllo", "hé"),
            "llo",
            "char-based, not byte-based"
        );
        assert_eq!(suggestion_suffix("gg", "gg"), "");
    }

    #[test]
    fn window_y_anchors_top_and_bottom() {
        assert_eq!(window_y(1080, 31, false), 0);
        assert_eq!(window_y(1080, 31, true), 1049);
        assert_eq!(window_y(1080, 279, true), 801);
    }

    #[test]
    fn apps_prefix_rest_only_for_apps_modules_with_space() {
        let cfg = Config::builtin();
        assert_eq!(
            apps_prefix_rest("app firefox", &cfg).as_deref(),
            Some("firefox")
        );
        assert_eq!(apps_prefix_rest("app ", &cfg).as_deref(), Some(""));
        assert_eq!(apps_prefix_rest("app", &cfg), None);
        assert_eq!(apps_prefix_rest("firefox", &cfg), None);
        assert_eq!(apps_prefix_rest("gg rust", &cfg), None);
        assert_eq!(apps_prefix_rest("applesauce", &cfg), None);
    }

    #[test]
    fn module_prefix_rest_requires_known_prefix_and_rest() {
        let cfg = Config::builtin();
        assert!(module_prefix_rest("gg rust", &cfg).is_some());
        assert!(module_prefix_rest("po reboot", &cfg).is_some());
        assert!(module_prefix_rest("app firefox", &cfg).is_some());
        assert_eq!(module_prefix_rest("gg", &cfg), None);
        assert_eq!(module_prefix_rest("gg ", &cfg), None);
        assert_eq!(module_prefix_rest("firefox", &cfg), None);
    }

    #[test]
    fn picker_collects_files_and_dirs_pruning_caches() {
        let root = std::env::temp_dir().join(format!("nimenu-picker-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sub/inner")).unwrap();
        std::fs::create_dir_all(root.join(".cache")).unwrap();
        std::fs::write(root.join("a.txt"), "").unwrap();
        std::fs::write(root.join("sub/b.rs"), "").unwrap();
        std::fs::write(root.join(".cache/c.txt"), "").unwrap();

        let files = collect_picker_entries(&root, false);
        assert!(files.iter().any(|p| p.ends_with("a.txt")));
        assert!(files.iter().any(|p| p.ends_with("b.rs")));
        assert!(!files.iter().any(|p| p.to_string_lossy().contains(".cache")));

        let dirs = collect_picker_entries(&root, true);
        assert!(dirs.iter().any(|p| p.ends_with("inner")));
        assert!(!dirs.iter().any(|p| p.to_string_lossy().contains(".cache")));

        let _ = std::fs::remove_dir_all(&root);
    }
}
