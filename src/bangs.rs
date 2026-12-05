/// DuckDuckGo-style bang shortcuts: `!g` Google, `!yt` YouTube, and friends.
/// Shared by the native window (suggestions + query prompts) and the
/// one-shot CLI dispatch (`nimenu '!yt lofi beats'`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bang {
    pub token: &'static str,
    pub label: &'static str,
    pub url: &'static str,
    /// Brand logo (SVG from Simple Icons, recoloured greige), if any.
    pub logo: Option<&'static [u8]>,
}

pub const BANGS: &[Bang] = &[
    Bang {
        token: "!g",
        label: "Google",
        url: "https://www.google.com/search?q=",
        logo: Some(include_bytes!("../assets/bangs/google.svg")),
    },
    Bang {
        token: "!ddg",
        label: "DuckDuckGo",
        url: "https://duckduckgo.com/?q=",
        logo: Some(include_bytes!("../assets/bangs/duckduckgo.svg")),
    },
    Bang {
        token: "!yt",
        label: "YouTube",
        url: "https://www.youtube.com/results?search_query=",
        logo: Some(include_bytes!("../assets/bangs/youtube.svg")),
    },
    Bang {
        token: "!w",
        label: "Wikipedia",
        url: "https://en.wikipedia.org/wiki/Special:Search?search=",
        logo: Some(include_bytes!("../assets/bangs/wikipedia.svg")),
    },
    Bang {
        token: "!aw",
        label: "ArchWiki",
        url: "https://wiki.archlinux.org/index.php?search=",
        logo: Some(include_bytes!("../assets/bangs/archlinux.svg")),
    },
    Bang {
        token: "!pac",
        label: "Arch packages",
        url: "https://archlinux.org/packages/?q=",
        logo: Some(include_bytes!("../assets/bangs/archlinux.svg")),
    },
    Bang {
        token: "!aur",
        label: "AUR",
        url: "https://aur.archlinux.org/packages?K=",
        logo: Some(include_bytes!("../assets/bangs/archlinux.svg")),
    },
    Bang {
        token: "!gh",
        label: "GitHub",
        url: "https://github.com/search?q=",
        logo: Some(include_bytes!("../assets/bangs/github.svg")),
    },
    Bang {
        token: "!dc",
        label: "Cambridge dictionary",
        url: "https://dictionary.cambridge.org/dictionary/english/",
        logo: None,
    },
];

/// Entry shown in the list (and in `!help`) for the help screen itself.
pub const HELP_ENTRY: &str = "!help — Show bang help";

pub fn by_token(token: &str) -> Option<&'static Bang> {
    BANGS.iter().find(|bang| bang.token == token)
}

/// Display label used in suggestions, e.g. `!g — Google`.
pub fn entry_label(bang: &Bang) -> String {
    format!("{} — {}", bang.token, bang.label)
}

/// Parse typed input like `!yt lofi beats` (or a bare `!yt`) into
/// `(bang, query)`. The query is empty for a bare bang.
pub fn parse_typed(input: &str) -> Option<(&'static Bang, String)> {
    let token_end = input.find(char::is_whitespace).unwrap_or(input.len());
    let token = &input[..token_end];
    let bang = by_token(token)?;
    let query = input[token_end..].trim().to_owned();
    Some((bang, query))
}

pub fn search_url(bang: &Bang, query: &str) -> String {
    format!("{}{}", bang.url, urlencoding::encode(query))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bang_with_query() {
        let (bang, query) = parse_typed("!yt lofi beats").expect("bang");
        assert_eq!(bang.token, "!yt");
        assert_eq!(query, "lofi beats");
    }

    #[test]
    fn parses_bare_bang_with_empty_query() {
        let (bang, query) = parse_typed("!g").expect("bang");
        assert_eq!(bang.token, "!g");
        assert_eq!(query, "");
    }

    #[test]
    fn rejects_unknown_bangs_and_plain_text() {
        assert!(parse_typed("!nope query").is_none());
        assert!(parse_typed("firefox").is_none());
        assert!(parse_typed("!").is_none());
    }

    #[test]
    fn parses_and_builds_ddg_bang() {
        let (bang, query) = parse_typed("!ddg rust lang").expect("ddg");
        assert_eq!(bang.token, "!ddg");
        assert_eq!(query, "rust lang");
        assert_eq!(
            search_url(bang, &query),
            "https://duckduckgo.com/?q=rust%20lang"
        );
    }

    #[test]
    fn builds_encoded_search_urls() {
        let bang = by_token("!aw").expect("aw");
        assert_eq!(
            search_url(bang, "arch wiki"),
            "https://wiki.archlinux.org/index.php?search=arch%20wiki"
        );
    }
}
