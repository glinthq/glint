//! The owner's rules for what Glint draws (docs/DESIGN.md: "Own components only where shadcn has
//! none", "Dialogs", "Esc closes every layer", the one width of a tooltip, the loader that turns),
//! read from the sources of every crate, so that a new control, popup, tooltip or loader made by
//! hand cannot come in unseen.
//!
//! What stays is in `owner_rules.txt`, with how many and why. More than listed fails, and so does
//! fewer, so that the list only shrinks.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::hand_drawn::{closing, code_of, drawn_by_hand, is_word};

/// What a rule finds in a source. One place may be two of them: a popup is most often a column in
/// a frame, which is a card as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    /// The dimmed layer under a dialog or a picker: the kit's, or painted in the color for it.
    Scrim,
    /// A file with a `DialogCard` that neither has a × (`.on_close(`) nor is a question, which has
    /// none (`.asks()`).
    Cross,
    /// A shadow: a popup's, a menu's.
    Popup,
    /// A filled block 1 px high or wide.
    Line,
    /// Rounded, padded at a side, filled or outlined, not a column.
    Tag,
    /// An outline around an `Input` or a `Textarea`.
    Field,
    /// Rounded, outlined, a column.
    Card,
    /// A click on a `div` without `.cursor_pointer()`.
    Click,
    /// `.cursor_pointer()` outside glint-ui: a `div` to press.
    Pointer,
    /// A file that draws over everything (`deferred(`, `DialogCard`) and registers nothing with Esc.
    Layer,
    /// The kit's tooltip, which has no width limit.
    Tooltip,
    /// The loader's glyph or the kit's spinner, which would stand still.
    Loader,
    /// A component of Glint's own whose doc has no `shadcn:` line with the kit's analogue, or
    /// `none`, and why.
    Unnamed,
}

const KINDS: [(Kind, &str, &str); 13] = [
    (Kind::Scrim, "scrim", "`glint_ui::DialogCard`"),
    (
        Kind::Cross,
        "cross",
        "`.on_close(…)` with what Cancel does, or `.asks()` on a question",
    ),
    (
        Kind::Popup,
        "popup",
        "`glint_kit::menu`, the kit's `Popover` or `HoverCard`",
    ),
    (Kind::Line, "line", "`glint_ui::separator`"),
    (Kind::Tag, "tag", "the kit's `Tag`"),
    (
        Kind::Field,
        "field",
        "the kit's `Input` with `prefix` and `suffix`",
    ),
    (Kind::Card, "card", "`glint_ui::Card`"),
    (
        Kind::Click,
        "click",
        "the kit's `Button` or `glint_ui::IconButton`",
    ),
    (
        Kind::Pointer,
        "pointer",
        "the kit's `Button` or `Link`, or `glint_ui::IconButton`",
    ),
    (Kind::Layer, "layer", "`glint_ui::escape::register`"),
    (
        Kind::Tooltip,
        "tooltip",
        "`glint_ui::tooltip` or `glint_ui::tooltip_element`",
    ),
    (Kind::Loader, "loader", "`glint_ui::spinner`"),
    (
        Kind::Unnamed,
        "unnamed",
        "the kit's component, or say why not in the doc: `/// shadcn: <analogue or none>: why`",
    ),
];

#[test]
fn the_owners_rules_hold_in_every_source() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for krate in std::fs::read_dir(root.join("crates")).unwrap().flatten() {
        collect_rust_files(&krate.path().join("src"), &mut files);
    }
    files.sort();
    assert!(!files.is_empty(), "no sources under {}", root.display());
    let mut listed = parse_list(include_str!("owner_rules.txt"));
    let mut wrong = Vec::new();
    for file in &files {
        let path = file.strip_prefix(&root).unwrap().to_string_lossy();
        let path = path.replace('\\', "/");
        let found = found(&path, &std::fs::read_to_string(file).unwrap());
        for (kind, name, instead) in KINDS {
            let lines = found.iter().filter(|(_, found)| *found == kind);
            let lines: Vec<String> = lines.map(|(line, _)| line.to_string()).collect();
            let allowed = listed.remove(&(path.clone(), kind)).unwrap_or_default();
            if lines.len() > allowed {
                wrong.push(format!(
                    "{path} | {name}: {} (lines {}), {allowed} listed. Use {instead}; if it does \
                     not fit, list it with the reason",
                    lines.len(),
                    lines.join(", ")
                ));
            } else if lines.len() < allowed {
                wrong.push(format!(
                    "{path} | {name}: {}, the list says {allowed}: lower it",
                    lines.len()
                ));
            }
        }
    }
    let gone = listed
        .keys()
        .map(|(path, _)| format!("{path}: no such file"));
    wrong.extend(gone);
    assert!(
        wrong.is_empty(),
        "crates/glint-ui/tests/owner_rules.txt and the sources differ:\n{}",
        wrong.join("\n")
    );
}

/// What a rule forbids is found, in a private function and a closure too; what is close to it but
/// is not, and what stands in a comment, a string or a test, is not.
#[test]
fn each_rule_reads_small_sources_as_meant() {
    use Kind::*;
    #[rustfmt::skip]
    let cases: [(&str, &[Kind]); 53] = [
        ("div().size_full().bg(t.surface.scrim)", &[Scrim]),
        ("div().bg(tokens::scrim(cx))", &[Scrim]),
        ("div().bg(cx.theme().overlay)", &[Scrim]),
        ("div().child(DialogOverlay::new())", &[Scrim]),
        ("ws.overlay = None; div().bg(fill)", &[]),
        ("div().shadow(t.shadow.popover.clone())", &[Popup]),
        ("div().h(px(1.)).w_full().bg(t.border.subtle)", &[Line]),
        ("div().w_px().h_full().bg(t.border.subtle)", &[Line]),
        // A gap, not a line.
        ("div().h(px(1.))", &[]),
        ("div().px(px(6.)).rounded(t.radius.sm).bg(c)", &[Tag]),
        ("div().pl_1p5().rounded_full().border_1()", &[Tag]),
        // Padded above and below only.
        ("div().py(px(4.)).pt_1().rounded(r).bg(c)", &[]),
        ("div().rounded(r).border_1().child(div().child(Input::new(&state)))", &[Field]),
        ("div().border_1().rounded(r).child(Textarea::new(&state))", &[Field]),
        ("div().flex().flex_col().rounded(r).border_1()", &[Card]),
        ("v_flex().rounded(r).border_1()", &[Card]),
        ("div().flex_col().rounded(r).border_1().shadow(s)", &[Popup, Card]),
        ("div().id(\"a\").on_click(run)", &[Click]),
        ("div().id(\"a\").cursor_pointer().on_click(run)", &[Pointer]),
        // In a closure that adds to the same element, and one inside another.
        ("div().flex_col().rounded(r).when(framed, |this| this.border_1())", &[Card]),
        ("div().when_some(file, |this, file| this.on_click(open(file)))", &[Click]),
        ("div().flex().child(div().h(px(1.0)).bg(t.border.subtle))", &[Line]),
        // The closure draws another one.
        ("div().flex_col().rounded(r).child(list.map(|row| row.border_1()))", &[]),
        // The kit's own.
        ("Tag::secondary().px(px(6.)).rounded(r).bg(c)", &[]),
        ("glint_ui::Card::new(\"a\").child(div().flex_col())", &[]),
        ("let menu = deferred(anchored().child(x));", &[Layer]),
        ("DialogCard::new(\"ask\", px(440.))", &[Cross, Layer]),
        ("DialogCard::new(\"ask\", px(440.)).on_close(cancel)", &[Layer]),
        ("DialogCard::new(\"ask\", px(440.)).asks()", &[Layer]),
        ("fn deferred_save() {} fn a() { not_deferred(x) }", &[]),
        ("deferred(x); glint_ui::escape::register(cx.weak_entity(), window, cx, close);", &[]),
        ("deferred(x); // glint_ui::escape::register(…)", &[Layer]),
        ("Tooltip::new(\"Copy\")", &[Tooltip]),
        ("Tooltip::element(|_, _| div())", &[Tooltip]),
        ("glint_ui::tooltip(\"Copy\")", &[]),
        ("icon(IconName::LoaderCircle, size, color)", &[Loader]),
        ("icon(IconName::Loader, size, color)", &[Loader]),
        ("use component::spinner::Spinner;", &[Loader]),
        ("glint_ui::spinner(size, color, cx)", &[]),
        ("/// A chip.\n#[derive(IntoElement)]\npub struct Chip;", &[Unnamed]),
        ("/// shadcn:\n#[derive(Clone, IntoElement)]\n#[must_use]\npub(crate) enum Mark { A }", &[Unnamed]),
        ("#[must_use]\n#[derive(IntoElement)]\npub enum Mark { A }", &[Unnamed]),
        ("/// A chip.\n///\n/// shadcn: kit `Tag`: too low.\n#[derive(IntoElement)]\npub struct Chip;", &[]),
        ("/// shadcn: none: the mark.\n#[must_use]\n#[derive(IntoElement)]\npub struct Logo;", &[]),
        ("#[derive(IntoElement)]\nstruct Separator;", &[]),
        ("\"div().shadow_md()\"", &[]),
        ("x // div().shadow_md()", &[]),
        ("/* div().shadow_md() */ div().shadow_md()", &[Popup]),
        ("r#\"div().shadow_md() \" \"#", &[]),
        ("'\"'; let y = '\\''; div().shadow_md()", &[Popup]),
        ("#[cfg(test)]\nmod tests {\n    fn a() { div().shadow_md() }\n}", &[]),
        ("#[cfg(test)]\nuse a::B;\nfn b() { div().shadow_md() }", &[Popup]),
        ("#[cfg(feature = \"test-support\")]\nfn a() { div().shadow_md() }", &[Popup]),
    ];
    for (source, expected) in cases {
        let found = found("crates/a/src/x.rs", source);
        let kinds: Vec<Kind> = found.into_iter().map(|(_, kind)| kind).collect();
        assert_eq!(kinds, expected, "{source}");
    }
    // The line is the one the drawing starts at.
    let below =
        "#[cfg(test)]\nmod tests {\n    fn a() {}\n}\nfn b() {\n    div()\n        .shadow_md()\n}";
    assert_eq!(found("crates/a/src/x.rs", below), [(6, Popup)]);
    // glint-ui is where the things to press are made.
    let pressed = "div().cursor_pointer()";
    assert_eq!(found("crates/glint-ui/src/x.rs", pressed), []);
}

/// A line of the list that says no count or no reason, names no kind or repeats another is refused:
/// a typo cannot pass for an allowance. So is a menu row, since every menu is the kit's.
#[test]
fn a_list_line_needs_its_count_and_reason() {
    let read = parse_list("# note\n\ncrates/a/src/x.rs | card | 2 | a preview\n");
    let card = ("crates/a/src/x.rs".to_string(), Kind::Card);
    assert_eq!(read, BTreeMap::from([(card, 2)]));
    for bad in [
        "crates/a/src/x.rs | card | 2 |",
        "crates/a/src/x.rs | card | a preview",
        "crates/a/src/x.rs | box | 2 | why",
        "crates/a/src/x.rs | card | 0 | why",
        "a.rs | card | 2 | why\na.rs | card | 2 | why",
        "a.rs | pointer | 1 | a menu row",
    ] {
        let read = std::panic::catch_unwind(|| parse_list(bad));
        assert!(read.is_err(), "{bad}");
    }
}

/// What the rules find in the source at `path`: (1-based line, kind), in order.
fn found(path: &str, source: &str) -> Vec<(usize, Kind)> {
    let code = code_of(source);
    let line = |at: usize| code[..at].matches('\n').count() + 1;
    let mut found = drawn_by_hand(&code);
    let mut add = |kind: Kind, places: Vec<usize>| {
        found.extend(places.into_iter().map(|at| (line(at), kind)));
    };
    for dimmed in [
        "surface.scrim",
        "tokens::scrim(",
        "DialogOverlay::new(",
        "AlertDialogOverlay::new(",
    ] {
        add(Kind::Scrim, uses(&code, dimmed));
    }
    let mut fills = uses(&code, ".bg(");
    fills.retain(|at| {
        let color = &code[at + ".bg".len()..];
        color[..closing(color)].contains(".overlay")
    });
    add(Kind::Scrim, fills);
    // glint-ui is where the things to press are made.
    if !path.starts_with("crates/glint-ui/") {
        add(Kind::Pointer, uses(&code, ".cursor_pointer()"));
    }
    let cards = uses(&code, "DialogCard::new(");
    let closes = [".on_close(", ".asks()"].map(|call| uses(&code, call));
    if closes.concat().is_empty() {
        add(Kind::Cross, cards.into_iter().take(1).collect());
    }
    if uses(&code, "escape::register(").is_empty() {
        let layers = ["deferred(", "DialogCard::new("].map(|call| uses(&code, call));
        add(
            Kind::Layer,
            layers.concat().into_iter().min().into_iter().collect(),
        );
    }
    for call in ["Tooltip::new(", "Tooltip::element("] {
        add(Kind::Tooltip, uses(&code, call));
    }
    for still in [
        "IconName::Loader",
        "IconName::LoaderCircle",
        "spinner::Spinner",
    ] {
        add(Kind::Loader, uses(&code, still));
    }
    add_unnamed(source, &mut found);
    found.sort();
    found
}

/// Where `code` says `words`, not as a part of a longer name.
fn uses(code: &str, words: &str) -> Vec<usize> {
    let more = |c: Option<char>| c.is_some_and(is_word);
    let places = code.match_indices(words).map(|(at, _)| at);
    places
        .filter(|&at| {
            let before = words.starts_with(is_word) && more(code[..at].chars().next_back());
            let after = words.ends_with(is_word) && more(code[at + words.len()..].chars().next());
            !before && !after
        })
        .collect()
}

/// The `pub` and `pub(crate)` types of `source` that derive `IntoElement` and whose doc has no
/// `shadcn:` line with words after it.
fn add_unnamed(source: &str, found: &mut Vec<(usize, Kind)>) {
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    let attribute = |line: &&&str| line.starts_with("#[");
    for (at, line) in lines.iter().enumerate() {
        if !(line.starts_with("#[derive(") && line.contains("IntoElement")) {
            continue;
        }
        // The type comes after the other attributes, the doc is above the first of them.
        let below = at + lines[at..].iter().take_while(attribute).count();
        let above = at - lines[..at].iter().rev().take_while(attribute).count();
        let public = [
            "pub struct ",
            "pub enum ",
            "pub(crate) struct ",
            "pub(crate) enum ",
        ];
        let own = lines
            .get(below)
            .is_some_and(|line| public.iter().any(|start| line.starts_with(start)));
        let mut doc = lines[..above]
            .iter()
            .rev()
            .map_while(|line| line.strip_prefix("///"));
        let says = |line: &str| {
            line.trim()
                .strip_prefix("shadcn:")
                .is_some_and(|why| !why.trim().is_empty())
        };
        if own && !doc.any(says) {
            found.push((below + 1, Kind::Unnamed));
        }
    }
}

/// `path | kind | count | reason` lines. Panics on a line that is not one.
fn parse_list(text: &str) -> BTreeMap<(String, Kind), usize> {
    let mut list = BTreeMap::new();
    let lines = text.lines().map(str::trim);
    for line in lines.filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let parts: Vec<&str> = line.splitn(4, '|').map(str::trim).collect();
        let [path, name, count, reason] = parts[..] else {
            panic!("not `path | kind | count | reason`: {line}");
        };
        let kind = KINDS.iter().find(|(_, known, _)| *known == name);
        let (kind, ..) = kind.unwrap_or_else(|| panic!("not a kind: {line}"));
        let count = count.parse().unwrap_or(0);
        assert!(count > 0, "how many are there? {line}");
        assert!(!reason.is_empty(), "no reason: {line}");
        let menu = *kind == Kind::Pointer && reason.contains("menu row");
        assert!(!menu, "every menu is the kit's: {line}");
        let before = list.insert((path.to_string(), *kind), count);
        assert!(before.is_none(), "listed twice: {line}");
    }
    list
}

fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}
