//! What the search field of the Extensions view and window asks: the `@` filters, the words left
//! over, which groups they list, what Open VSX is asked for them, and what typing `@` suggests. No
//! GPUI here.

/// The filters Glint has, as typed, in the order they are suggested.
pub const FILTERS: &[&str] = &[
    "@installed",
    "@enabled",
    "@disabled",
    "@updates",
    "@popular",
    "@store",
    "@openvsx",
    "@mcp",
    "@registry",
    "@category:",
];

/// The categories the suggestions and the filter menu offer: the ones data from
/// every source can answer.
pub const CATEGORIES: &[&str] = &[
    "themes",
    "snippets",
    "programming languages",
    "formatters",
    "linters",
    MCP_SERVERS,
];

/// The category of connectors: `@category:"mcp servers"` is `@mcp`.
pub const MCP_SERVERS: &str = "mcp servers";

/// The search field, read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// `@installed`.
    pub installed: bool,
    /// `@enabled`.
    pub enabled: bool,
    /// `@disabled`.
    pub disabled: bool,
    /// `@updates`, or `@outdated`.
    pub updates: bool,
    /// `@popular`.
    pub popular: bool,
    /// `@store`: Glint's own store.
    pub store: bool,
    /// `@openvsx`.
    pub openvsx: bool,
    /// `@mcp`, or `@category:"mcp servers"`: only connectors.
    pub mcp: bool,
    /// `@registry`: the MCP Registry's answer alone.
    pub registry: bool,
    /// The `@category:` names, in lower case.
    pub categories: Vec<String>,
    /// The first filter Glint does not have, as typed.
    pub unknown: Option<String>,
    /// What is left, one space between words.
    pub words: String,
}

impl Query {
    /// Reads `text`.
    pub fn parse(text: &str) -> Self {
        let mut query = Self::default();
        let mut words = Vec::new();
        for (start, end) in tokens(text) {
            let token = &text[start..end];
            if !token.starts_with('@') {
                words.push(token);
                continue;
            }
            let lower = token.to_lowercase();
            if let Some(name) = lower.strip_prefix(CATEGORY) {
                let name = name.trim_matches('"').trim().to_string();
                if name == MCP_SERVERS {
                    query.mcp = true;
                } else if !name.is_empty() && !query.categories.contains(&name) {
                    query.categories.push(name);
                }
                continue;
            }
            match lower.as_str() {
                "@installed" => query.installed = true,
                "@enabled" => query.enabled = true,
                "@disabled" => query.disabled = true,
                "@updates" | OUTDATED => query.updates = true,
                "@popular" => query.popular = true,
                "@store" => query.store = true,
                "@openvsx" => query.openvsx = true,
                "@mcp" => query.mcp = true,
                "@registry" => query.registry = true,
                // The last word, still being typed towards a filter, is not
                // one yet.
                _ if end == text.len() && starts_a_filter(&lower) => {}
                _ => {
                    query.unknown.get_or_insert_with(|| token.to_string());
                }
            }
        }
        query.words = words.join(" ");
        query
    }

    /// Whether a filter asks only about what is on this machine: nothing is
    /// sent to Open VSX then.
    pub fn local(&self) -> bool {
        self.installed || self.enabled || self.disabled || self.updates
    }

    /// Whether Glint Store's group of extensions that are not installed is
    /// listed.
    pub fn lists_store(&self) -> bool {
        self.unknown.is_none() && !self.local() && !self.openvsx && !self.popular && !self.registry
    }

    /// What the MCP Registry is asked for its group; `None` when the group is not listed.
    /// `@registry` lists its answer alone: the words, or its first page with nothing typed. `@mcp`
    /// with words typed adds its group after Installed and Glint Store. Plain words never ask it:
    /// thousands of servers would bury the extensions.
    pub fn registry_words(&self) -> Option<String> {
        if self.unknown.is_some() || self.local() {
            return None;
        }
        if self.registry {
            return Some(self.words.clone());
        }
        let only_mcp =
            self.mcp && self.categories.is_empty() && !self.store && !self.openvsx && !self.popular;
        (only_mcp && !self.words.is_empty()).then(|| self.words.clone())
    }

    /// Whether only Glint's store's extensions are asked for: `@store`, or `@mcp`
    /// (Open VSX has no connectors).
    pub fn store_only(&self) -> bool {
        self.store || self.mcp
    }

    /// What Open VSX is asked for its group; `None` when the group is not
    /// listed. Empty: its most downloaded themes. `@category:<name>` before the
    /// words filters by category.
    pub fn remote(&self) -> Option<String> {
        // The registry filters by one category at a time.
        if self.unknown.is_some()
            || self.local()
            || self.store_only()
            || self.registry
            || self.categories.len() > 1
        {
            return None;
        }
        let mut category = self.categories.first().map(String::as_str);
        if self.popular {
            // "Popular" is the most downloaded themes.
            if category.is_some_and(|name| name != THEMES) {
                return None;
            }
            category = Some(THEMES);
        }
        Some(match category {
            // The most downloaded themes have the empty key, kept on disk.
            Some(THEMES) if self.words.is_empty() => String::new(),
            Some(name) => {
                let mut key = format!("{CATEGORY}{}", quoted(name));
                if !self.words.is_empty() {
                    key.push(' ');
                    key.push_str(&self.words);
                }
                key
            }
            None => self.words.clone(),
        })
    }
}

const CATEGORY: &str = "@category:";
const THEMES: &str = "themes";
/// VS Code's other name for `@updates`.
const OUTDATED: &str = "@outdated";

/// The ranges of the words of `text`. A quoted category keeps its spaces.
fn tokens(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(skip) = text[at..].find(|c: char| !c.is_whitespace()) {
        let start = at + skip;
        let rest = &text[start..];
        let quote = CATEGORY.len() + 1;
        let quoted = rest.get(..quote).is_some_and(|head| {
            head.ends_with('"') && head[..CATEGORY.len()].eq_ignore_ascii_case(CATEGORY)
        });
        let len = if quoted {
            rest[quote..]
                .find('"')
                .map_or(rest.len(), |close| quote + close + 1)
        } else {
            rest.find(char::is_whitespace).unwrap_or(rest.len())
        };
        at = start + len;
        out.push((start, at));
    }
    out
}

fn starts_a_filter(lower: &str) -> bool {
    FILTERS.iter().any(|filter| filter.starts_with(lower)) || OUTDATED.starts_with(lower)
}

/// `name` as it follows `@category:`.
fn quoted(name: &str) -> String {
    if name.contains(' ') {
        format!("\"{name}\"")
    } else {
        name.to_string()
    }
}

/// `key` of [`Query::remote`] taken apart: the category, if one filters, and
/// the words.
pub fn remote_parts(key: &str) -> (Option<&str>, &str) {
    // Words never start like this: a typed `@category:` is a filter.
    let Some(rest) = key.strip_prefix(CATEGORY) else {
        return (None, key);
    };
    let (category, words) = match rest.strip_prefix('"') {
        Some(rest) => rest.split_once('"').unwrap_or((rest, "")),
        None => rest.split_once(' ').unwrap_or((rest, "")),
    };
    (Some(category), words.trim_start())
}

/// The registry's own spelling of the category `name`.
pub fn registry_category(name: &str) -> String {
    const NAMES: &[&str] = &[
        "AI",
        "Azure",
        "Chat",
        "Data Science",
        "Debuggers",
        "Education",
        "Extension Packs",
        "Formatters",
        "Keymaps",
        "Language Packs",
        "Linters",
        "Machine Learning",
        "Notebooks",
        "Other",
        "Programming Languages",
        "SCM Providers",
        "Snippets",
        "Testing",
        "Themes",
        "Visualization",
    ];
    NAMES
        .iter()
        .find(|known| known.eq_ignore_ascii_case(name))
        .map_or_else(|| name.to_string(), |known| known.to_string())
}

/// What to suggest for `text` while its last word is a filter being typed:
/// the whole filters, or categories, that start like it. Empty otherwise.
pub fn suggestions(text: &str) -> Vec<String> {
    let Some((start, end)) = tokens(text).pop() else {
        return Vec::new();
    };
    let lower = text[start..end].to_lowercase();
    if end != text.len() || !lower.starts_with('@') {
        return Vec::new();
    }
    let found: Vec<String> = match lower.strip_prefix(CATEGORY) {
        Some(typed) => {
            let typed = typed.trim_start_matches('"');
            CATEGORIES
                .iter()
                .filter(|name| name.starts_with(typed.trim_end_matches('"')))
                .map(|name| format!("{CATEGORY}{}", quoted(name)))
                .collect()
        }
        None => FILTERS
            .iter()
            .filter(|filter| filter.starts_with(&lower))
            .map(|filter| filter.to_string())
            .collect(),
    };
    // A filter typed whole needs no suggestion.
    found
        .into_iter()
        .filter(|suggestion| *suggestion != lower || suggestion == CATEGORY)
        .collect()
}

/// `text` with the filter being typed replaced by `suggestion`.
pub fn complete(text: &str, suggestion: &str) -> String {
    let start = tokens(text).pop().map_or(text.len(), |(start, _)| start);
    let space = if suggestion.ends_with(':') { "" } else { " " };
    format!("{}{suggestion}{space}", &text[..start])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The filters `query` has, as they are typed.
    fn filters(query: &Query) -> String {
        let has = [
            (query.installed, "@installed"),
            (query.enabled, "@enabled"),
            (query.disabled, "@disabled"),
            (query.updates, "@updates"),
            (query.popular, "@popular"),
            (query.store, "@store"),
            (query.openvsx, "@openvsx"),
            (query.mcp, "@mcp"),
            (query.registry, "@registry"),
        ];
        let names: Vec<&str> = has.iter().filter(|(on, _)| *on).map(|(_, n)| *n).collect();
        names.join(" ")
    }

    /// Typed text, its filters, its categories, its words, and the filter Glint does not have.
    #[test]
    fn the_field_is_read_into_filters_and_words() {
        const NONE: &[&str] = &[];
        for (typed, has, categories, words, unknown) in [
            (
                "  @installed  dark  @category:themes one ",
                "@installed",
                &["themes"][..],
                "dark one",
                None,
            ),
            ("@Enabled", "@enabled", NONE, "", None),
            ("@disabled ", "@disabled", NONE, "", None),
            ("@updates ", "@updates", NONE, "", None),
            ("@outdated ", "@updates", NONE, "", None),
            ("@popular ", "@popular", NONE, "", None),
            ("@store ", "@store", NONE, "", None),
            ("@openvsx ", "@openvsx", NONE, "", None),
            ("@mcp linear", "@mcp", NONE, "linear", None),
            ("@REGISTRY git hub", "@registry", NONE, "git hub", None),
            // A quoted category keeps its spaces, also while it is typed; the connectors' is `@mcp`.
            (
                "@category:\"Programming Languages\" go",
                "",
                &["programming languages"],
                "go",
                None,
            ),
            (
                "@category:\"programming lang",
                "",
                &["programming lang"],
                "",
                None,
            ),
            (
                "@CATEGORY:\"MCP Servers\" issues",
                "@mcp",
                NONE,
                "issues",
                None,
            ),
            ("a@b.c", "", NONE, "a@b.c", None),
            ("@recommended ", "", NONE, "", Some("@recommended")),
            ("@sort:name x", "", NONE, "x", Some("@sort:name")),
            ("@insta ", "", NONE, "", Some("@insta")),
            ("@zz", "", NONE, "", Some("@zz")),
            // The last word, still being typed towards a filter, is not one yet.
            ("@insta", "", NONE, "", None),
            ("@", "", NONE, "", None),
            ("@category:", "", NONE, "", None),
        ] {
            let query = Query::parse(typed);
            assert_eq!(filters(&query), has, "{typed}");
            assert_eq!(query.categories, categories, "{typed}");
            assert_eq!(query.words, words, "{typed}");
            assert_eq!(query.unknown.as_deref(), unknown, "{typed}");
        }
    }

    /// Which groups are listed besides Installed, and with what: Glint Store's, Open VSX's (its
    /// category and the words it is sent) and the MCP Registry's. What is on this machine asks
    /// nobody.
    #[test]
    fn each_source_is_asked_for_what_it_can_answer() {
        for (typed, store, open_vsx, registry) in [
            // The most downloaded themes have no category and no words.
            ("", true, Some((None, "")), None),
            ("@category:themes ", true, Some((None, "")), None),
            ("@popular ", false, Some((None, "")), None),
            ("@openvsx ", false, Some((None, "")), None),
            ("dracula", true, Some((None, "dracula")), None),
            ("@openvsx one dark", false, Some((None, "one dark")), None),
            ("@popular nord", false, Some((Some("Themes"), "nord")), None),
            (
                "@category:linters ",
                true,
                Some((Some("Linters"), "")),
                None,
            ),
            (
                "@category:\"programming languages\" go lang",
                true,
                Some((Some("Programming Languages"), "go lang")),
                None,
            ),
            (
                "@category:\"scm providers\" ",
                true,
                Some((Some("SCM Providers"), "")),
                None,
            ),
            (
                "@category:made-up x",
                true,
                Some((Some("made-up"), "x")),
                None,
            ),
            // Open VSX filters by one category, its popular ones are themes, and no extension
            // is of both.
            ("@category:themes @category:snippets ", true, None, None),
            ("@popular @category:snippets ", false, None, None),
            ("@store @openvsx ", false, None, None),
            ("@store weather", true, None, None),
            ("@recommended weather", false, None, None),
            // Connectors are in Glint Store; with words, the registry is asked too.
            ("@mcp ", true, None, None),
            ("@mcp weather", true, None, Some("weather")),
            (
                "@category:\"mcp servers\" weather",
                true,
                None,
                Some("weather"),
            ),
            ("@registry ", false, None, Some("")),
            ("@registry weather", false, None, Some("weather")),
        ] {
            let query = Query::parse(typed);
            assert!(!query.local(), "{typed}");
            assert_eq!(query.lists_store(), store, "{typed}");
            let key = query.remote();
            let asked = key.as_deref().map(|key| {
                let (category, words) = remote_parts(key);
                (category.map(registry_category), words)
            });
            let asked = asked
                .as_ref()
                .map(|(category, words)| (category.as_deref(), *words));
            assert_eq!(asked, open_vsx, "{typed}");
            assert_eq!(query.registry_words().as_deref(), registry, "{typed}");
        }
        for typed in [
            "@installed",
            "@enabled x",
            "@disabled",
            "@updates ",
            "@installed @category:themes",
            "@installed @openvsx",
            "@mcp @installed weather",
            "@registry @installed",
        ] {
            let query = Query::parse(typed);
            assert!(query.local(), "{typed}");
            assert!(!query.lists_store(), "{typed}");
            assert_eq!(query.remote(), None, "{typed}");
            assert_eq!(query.registry_words(), None, "{typed}");
        }
    }

    #[test]
    fn typing_an_at_suggests_filters_and_categories() {
        assert_eq!(suggestions("@"), FILTERS);
        assert_eq!(suggestions("@category:").len(), CATEGORIES.len());
        for (typed, suggested) in [
            ("dark @in", "@installed"),
            ("@o", "@openvsx"),
            ("@m", "@mcp"),
            ("@r", "@registry"),
            ("@category:s", "@category:snippets"),
            ("@category:m", "@category:\"mcp servers\""),
            (
                "@category:\"programming l",
                "@category:\"programming languages\"",
            ),
        ] {
            assert_eq!(suggestions(typed), [suggested], "{typed}");
        }
        // Finished, with nothing left to add, and no filter.
        for typed in ["@installed ", "@installed", "dark", ""] {
            assert!(suggestions(typed).is_empty(), "{typed}");
        }

        for (typed, taken, text) in [
            ("dark @in", "@installed", "dark @installed "),
            // Its name follows.
            ("@", "@category:", "@category:"),
            (
                "x @category:\"programming l",
                "@category:\"programming languages\"",
                "x @category:\"programming languages\" ",
            ),
        ] {
            assert_eq!(complete(typed, taken), text);
        }
    }
}
