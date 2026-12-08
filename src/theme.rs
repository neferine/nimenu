use crate::config::Interface;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

/// Colours for the native window, derived from `[interface]` in the config.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub background: Rgb,
    pub text: Rgb,
    pub prompt: Rgb,
    pub separator: Rgb,
    pub selection_bg: Rgb,
    pub selection_fg: Rgb,
    /// Dimmed text for the history autosuggestion ghost.
    pub suggestion: Rgb,
}

impl Theme {
    pub fn from_interface(interface: &Interface) -> Self {
        let background = parse_color(&interface.background_color, Rgb::new(40, 40, 40));
        let text = parse_color(&interface.text_color, Rgb::new(235, 230, 223));
        let selection_bg = parse_color(&interface.selection_bg, Rgb::new(95, 158, 139));
        Self {
            background,
            text,
            prompt: parse_color(&interface.prompt_sign_color, Rgb::new(95, 158, 139)),
            separator: parse_color(&interface.separator_color, Rgb::new(200, 191, 174)),
            selection_bg,
            selection_fg: parse_color(&interface.selection_fg, text),
            suggestion: dim(text, background),
        }
    }
}

/// Blend `fg` towards `bg` so it reads as a faded version of the text
/// (used for the autosuggestion ghost).
fn dim(fg: Rgb, bg: Rgb) -> Rgb {
    let mix = |from: u8, to: u8| ((from as u16 * 45 + to as u16 * 55) / 100) as u8;
    Rgb::new(mix(fg.r, bg.r), mix(fg.g, bg.g), mix(fg.b, bg.b))
}

/// Parse `#RRGGBB`, `RRGGBB`, or a small set of human-friendly names.
pub fn parse_color(value: &str, fallback: Rgb) -> Rgb {
    let value = value.trim();
    if let Some((r, g, b)) = parse_hex(value) {
        return Rgb::new(r, g, b);
    }
    match value
        .to_ascii_lowercase()
        .replace([' ', '-', '_'], "")
        .as_str()
    {
        "black" => Rgb::new(0, 0, 0),
        "white" => Rgb::new(255, 255, 255),
        "red" => Rgb::new(205, 49, 49),
        "green" => Rgb::new(95, 158, 139),
        "blue" => Rgb::new(80, 120, 180),
        "yellow" => Rgb::new(220, 180, 80),
        "gray" | "grey" => Rgb::new(128, 128, 128),
        _ => fallback,
    }
}

fn parse_hex(value: &str) -> Option<(u8, u8, u8)> {
    let value = value.strip_prefix('#').unwrap_or(value);
    if value.len() != 6 || !value.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&value[0..2], 16).ok()?;
    let g = u8::from_str_radix(&value[2..4], 16).ok()?;
    let b = u8::from_str_radix(&value[4..6], 16).ok()?;
    Some((r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_with_and_without_hash() {
        assert_eq!(
            parse_color("#5F9E8B", Rgb::new(0, 0, 0)),
            Rgb::new(95, 158, 139)
        );
        assert_eq!(
            parse_color("EBE6DF", Rgb::new(0, 0, 0)),
            Rgb::new(235, 230, 223)
        );
    }

    #[test]
    fn falls_back_on_unknown_values() {
        assert_eq!(
            parse_color("not-a-color", Rgb::new(1, 2, 3)),
            Rgb::new(1, 2, 3)
        );
    }
}
