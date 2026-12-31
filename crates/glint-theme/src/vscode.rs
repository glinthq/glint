//! VS Code color themes as Glint themes.
//!
//! A VS Code theme names colors for the workbench (`colors`: `editor.background`,
//! `sideBar.background`, `list.activeSelectionBackground`, …) and for tokens
//! (`tokenColors`: rules whose TextMate scope selectors pick a foreground).
//! [`theme`] starts from the Nova theme of the same look and puts each color
//! where Glint uses it; what the VS Code theme does not say stays Nova's for
//! the interface, and takes the editor's foreground for tokens (as VS Code
//! does).
//!
//! Tokens: each Glint highlight category stands for typical TextMate scopes
//! (a function name is `entity.name.function`); the theme's rules are matched
//! against them the way VS Code matches: a selector applies when it is the
//! scope or a dot-prefix of it, the most specific selector wins, and a later
//! rule wins a tie. A selector with a parent (`source.rust keyword`) applies
//! only when no plain selector does.

use std::collections::HashMap;

pub use gpui_kit::Hsla;
use gpui_kit::Rgba;

use crate::shadcn::{alpha, color, mix};
use crate::{Appearance, SyntaxColors, Theme, hex};

/// A token rule of a theme (`tokenColors`).
#[derive(Clone, Debug, PartialEq)]
pub struct TokenRule {
    /// Its scope selectors (`keyword.control`, `source.rust entity.name`).
    pub selectors: Vec<String>,
    /// Its foreground.
    pub foreground: Option<Hsla>,
}

/// A VS Code color theme, read (see `glint-extensions`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct VsCodeTheme {
    /// Its name.
    pub name: String,
    /// Light or dark.
    pub appearance: Option<Appearance>,
    /// Workbench colors by key.
    pub colors: HashMap<String, Hsla>,
    /// Token rules, in order.
    pub token_rules: Vec<TokenRule>,
    /// Semantic token colors by selector (`function`, `variable.readonly`).
    pub semantic: HashMap<String, Hsla>,
}

impl VsCodeTheme {
    /// A theme from colors as VS Code writes them (`#rgb`, `#rgba`,
    /// `#rrggbb`, `#rrggbbaa`); a color that cannot be read is left out.
    /// `light`: whether the theme is light, when it says.
    pub fn from_text<'a>(
        name: &str,
        light: Option<bool>,
        colors: impl IntoIterator<Item = (&'a str, &'a str)>,
        rules: impl IntoIterator<Item = (Vec<String>, Option<&'a str>)>,
        semantic: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        let parse = |(key, value): (&str, &str)| Some((key.to_string(), color(value)?));
        VsCodeTheme {
            name: name.to_string(),
            appearance: light.map(|light| {
                if light {
                    Appearance::Light
                } else {
                    Appearance::Dark
                }
            }),
            colors: colors.into_iter().filter_map(parse).collect(),
            token_rules: rules
                .into_iter()
                .map(|(selectors, foreground)| TokenRule {
                    selectors,
                    foreground: foreground.and_then(color),
                })
                .collect(),
            semantic: semantic.into_iter().filter_map(parse).collect(),
        }
    }
}

/// `top` painted over `bottom` (either may be translucent).
pub fn over(bottom: Hsla, top: Hsla) -> Hsla {
    if top.a >= 1. {
        return top;
    }
    let (b, o) = (Rgba::from(bottom), Rgba::from(top));
    let a = o.a + b.a * (1. - o.a);
    if a <= 0. {
        return bottom;
    }
    let channel = |bc: f32, oc: f32| (oc * o.a + bc * b.a * (1. - o.a)) / a;
    Rgba {
        r: channel(b.r, o.r),
        g: channel(b.g, o.g),
        b: channel(b.b, o.b),
        a,
    }
    .into()
}

/// The Glint theme of `vs`.
pub fn theme(vs: &VsCodeTheme) -> Theme {
    let appearance = vs.appearance.unwrap_or(Appearance::Dark);
    let mut t = match appearance {
        Appearance::Dark => Theme::dark(),
        Appearance::Light => Theme::light(),
    };
    t.name = vs.name.clone().into();
    let get = |key: &str| vs.colors.get(key).copied();
    let first = |keys: &[&str]| keys.iter().find_map(|key| get(key));

    // Surfaces.
    let editor = get("editor.background");
    let panel = first(&["sideBar.background", "panel.background"]).or(editor);
    if let Some(editor) = editor.or(panel) {
        t.surface.editor = editor;
        t.editor.background = editor;
        t.editor.gutter = get("editorGutter.background").unwrap_or(editor);
    }
    if let Some(panel) = panel {
        t.surface.panel = over(t.surface.panel, panel);
        // The page under the islands is darker than they are (as Nova's): the
        // theme's title bar, tab strip or activity bar when one is, else the
        // panel darkened.
        let panel = t.surface.panel;
        let black = hex(0x000000);
        t.surface.canvas = [
            "titleBar.activeBackground",
            "editorGroupHeader.tabsBackground",
            "activityBar.background",
        ]
        .iter()
        .filter_map(|key| get(key))
        .map(|canvas| over(panel, canvas))
        .find(|canvas| canvas.l < panel.l - 0.015)
        .unwrap_or_else(|| match appearance {
            Appearance::Dark => mix(panel, black, 0.3),
            Appearance::Light => mix(panel, black, 0.04),
        });
    }
    let foreground = first(&["editor.foreground", "foreground"]);
    if let Some(elevated) = first(&[
        "editorWidget.background",
        "quickInput.background",
        "menu.background",
        "editorSuggestWidget.background",
    ]) {
        t.surface.elevated = over(t.surface.panel, elevated);
    } else if panel.is_some() {
        t.surface.elevated = t.surface.panel;
    }
    if let Some(hover) = get("list.hoverBackground") {
        t.surface.hover = hover;
        t.surface.elevated_hover = over(t.surface.elevated, hover);
    } else if let Some(foreground) = foreground {
        t.surface.hover = alpha(foreground, 0.06);
        t.surface.elevated_hover = over(t.surface.elevated, t.surface.hover);
    }
    if let Some(focus) = first(&["quickInputList.focusBackground", "list.focusBackground"]) {
        t.surface.elevated_hover = over(t.surface.elevated, focus);
    }
    if let Some(selected) = first(&[
        "list.activeSelectionBackground",
        "list.inactiveSelectionBackground",
    ]) {
        t.surface.selected = selected;
    }
    if let Some(selected) = first(&[
        "list.inactiveSelectionBackground",
        "list.activeSelectionBackground",
    ]) {
        t.surface.selected_inactive = selected;
    }
    if let Some(foreground) = foreground {
        t.surface.active = alpha(foreground, 0.1);
    }

    // Borders. An island's outline is a widget's border, not the line VS Code
    // draws between editor groups or above the panel (`panel.border`,
    // `editorGroup.border`: Dracula's are purple).
    if let Some(border) = first(&[
        "sideBar.border",
        "editorWidget.border",
        "widget.border",
        "contrastBorder",
    ]) {
        t.border.subtle = border;
        t.border.divider = border;
    } else if let Some(foreground) = foreground {
        t.border.subtle = alpha(foreground, 0.1);
        t.border.divider = alpha(foreground, 0.08);
    }
    if let Some(strong) = first(&["input.border", "dropdown.border", "contrastBorder"]) {
        t.border.strong = strong;
    } else if let Some(foreground) = foreground {
        t.border.strong = alpha(foreground, 0.18);
    }
    if let Some(focus) = get("focusBorder") {
        t.border.focus = focus;
    }

    // Text.
    if let Some(foreground) = foreground {
        t.text.primary = foreground;
        t.text.secondary = get("foreground").unwrap_or(foreground);
        let ground = t.surface.panel;
        t.text.muted =
            get("descriptionForeground").unwrap_or_else(|| mix(foreground, ground, 0.35));
        t.text.faint = first(&["disabledForeground", "editorLineNumber.foreground"])
            .unwrap_or_else(|| mix(foreground, ground, 0.55));
    }
    if let Some(matched) = first(&[
        "list.highlightForeground",
        "editorSuggestWidget.highlightForeground",
    ]) {
        t.text.matched = matched;
    }

    // Accent.
    if let Some(accent) = first(&[
        "activityBarBadge.background",
        "progressBar.background",
        "focusBorder",
        "button.background",
        "editorCursor.foreground",
    ]) {
        let accent = Hsla { a: 1., ..accent };
        t.accent.primary = accent;
        t.accent.secondary = accent;
        t.accent.soft = alpha(accent, 0.15);
        t.accent.glow = alpha(accent, 0.12);
        t.accent.fill = get("button.background").unwrap_or(accent);
        for glow in &mut t.shadow.glow {
            glow.color = alpha(accent, 0.12);
        }
    }
    if let Some(on) = first(&["button.foreground", "activityBarBadge.foreground"]) {
        t.accent.on_fill = on;
        t.text.on_accent = on;
    }

    // Status and git.
    let set = |slot: &mut Hsla, keys: &[&str]| {
        if let Some(color) = first(keys) {
            *slot = color;
        }
    };
    set(
        &mut t.status.error,
        &[
            "editorError.foreground",
            "errorForeground",
            "terminal.ansiRed",
        ],
    );
    set(
        &mut t.status.warning,
        &["editorWarning.foreground", "terminal.ansiYellow"],
    );
    set(
        &mut t.status.info,
        &["editorInfo.foreground", "terminal.ansiBlue"],
    );
    set(
        &mut t.status.hint,
        &["editorHint.foreground", "editorInfo.foreground"],
    );
    set(
        &mut t.status.success,
        &[
            "testing.iconPassed",
            "terminal.ansiGreen",
            "gitDecoration.addedResourceForeground",
        ],
    );
    set(
        &mut t.git.added,
        &[
            "gitDecoration.addedResourceForeground",
            "editorGutter.addedBackground",
        ],
    );
    set(
        &mut t.git.modified,
        &[
            "gitDecoration.modifiedResourceForeground",
            "editorGutter.modifiedBackground",
        ],
    );
    set(
        &mut t.git.deleted,
        &[
            "gitDecoration.deletedResourceForeground",
            "editorGutter.deletedBackground",
        ],
    );
    set(
        &mut t.git.untracked,
        &["gitDecoration.untrackedResourceForeground"],
    );
    set(
        &mut t.git.ignored,
        &["gitDecoration.ignoredResourceForeground"],
    );
    set(
        &mut t.git.conflict,
        &["gitDecoration.conflictingResourceForeground"],
    );

    // The editor.
    set(&mut t.editor.line_number, &["editorLineNumber.foreground"]);
    t.editor.line_number_active =
        first(&["editorLineNumber.activeForeground"]).unwrap_or(t.text.primary);
    set(
        &mut t.editor.current_line,
        &["editor.lineHighlightBackground"],
    );
    if let Some(caret) = get("editorCursor.foreground") {
        t.editor.caret_top = caret;
        t.editor.caret_bottom = caret;
    }
    set(&mut t.editor.selection, &["editor.selectionBackground"]);
    t.editor.selection_inactive = get("editor.inactiveSelectionBackground")
        .unwrap_or_else(|| alpha(t.editor.selection, t.editor.selection.a * 0.6));
    set(
        &mut t.editor.word_highlight,
        &[
            "editor.wordHighlightBackground",
            "editor.selectionHighlightBackground",
        ],
    );
    set(
        &mut t.editor.find_match,
        &["editor.findMatchHighlightBackground"],
    );
    set(
        &mut t.editor.find_match_active,
        &["editor.findMatchBackground"],
    );
    set(
        &mut t.editor.bracket_match,
        &["editorBracketMatch.background"],
    );
    // Linked tag names are filled in the box's hue. A theme that colours the box but not
    // linked names gets its box's hue at Nova's strength, not Nova's emerald in a gray box.
    t.editor.linked_editing = get("editor.linkedEditingBackground").unwrap_or_else(|| {
        if get("editorBracketMatch.background").is_some() {
            Hsla {
                a: t.editor.linked_editing.a,
                ..t.editor.bracket_match
            }
        } else {
            t.editor.linked_editing
        }
    });
    set(
        &mut t.editor.indent_guide,
        &[
            "editorIndentGuide.background1",
            "editorIndentGuide.background",
        ],
    );
    set(
        &mut t.editor.indent_guide_active,
        &[
            "editorIndentGuide.activeBackground1",
            "editorIndentGuide.activeBackground",
        ],
    );
    set(&mut t.editor.whitespace, &["editorWhitespace.foreground"]);
    set(
        &mut t.editor.hint,
        &["editorInlayHint.foreground", "editorCodeLens.foreground"],
    );
    set(
        &mut t.editor.scrollbar_thumb,
        &["scrollbarSlider.background"],
    );
    set(
        &mut t.editor.scrollbar_thumb_hover,
        &["scrollbarSlider.hoverBackground"],
    );
    set(
        &mut t.editor.diff_added,
        &[
            "diffEditor.insertedLineBackground",
            "diffEditor.insertedTextBackground",
        ],
    );
    set(
        &mut t.editor.diff_added_word,
        &["diffEditor.insertedTextBackground"],
    );
    set(
        &mut t.editor.diff_deleted,
        &[
            "diffEditor.removedLineBackground",
            "diffEditor.removedTextBackground",
        ],
    );
    set(
        &mut t.editor.diff_deleted_word,
        &["diffEditor.removedTextBackground"],
    );

    // The terminal.
    t.terminal.background =
        first(&["terminal.background", "panel.background"]).unwrap_or(t.surface.panel);
    t.terminal.foreground = get("terminal.foreground").unwrap_or(t.text.primary);
    t.terminal.cursor = first(&["terminalCursor.foreground", "editorCursor.foreground"])
        .unwrap_or(t.terminal.cursor);
    set(
        &mut t.terminal.selection,
        &["terminal.selectionBackground", "editor.selectionBackground"],
    );
    set(
        &mut t.terminal.selection_inactive,
        &[
            "terminal.inactiveSelectionBackground",
            "editor.inactiveSelectionBackground",
        ],
    );
    const ANSI: [&str; 8] = [
        "Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "White",
    ];
    for (index, name) in ANSI.iter().enumerate() {
        if let Some(color) = get(&format!("terminal.ansi{name}")) {
            t.terminal.normal[index] = color;
        }
        if let Some(color) = get(&format!("terminal.ansiBright{name}")) {
            t.terminal.bright[index] = color;
        }
    }

    t.syntax = syntax(vs, t.text.primary);
    t.shadcn = crate::ShadcnColors::of(&t);
    t
}

/// What a selector says about `scope`: its specificity, if it applies.
fn specificity(selector: &str, scope: &str) -> Option<usize> {
    (scope == selector
        || scope
            .strip_prefix(selector)
            .is_some_and(|rest| rest.starts_with('.')))
    .then(|| selector.split('.').count())
}

/// The color the rules give `scope`: the most specific plain selector (a later
/// rule wins a tie); a selector with a parent only when no plain one applies.
fn rule_color(rules: &[TokenRule], scope: &str) -> Option<Hsla> {
    let mut best: Option<(usize, usize, Hsla)> = None;
    let mut parented: Option<(usize, usize, Hsla)> = None;
    for (index, rule) in rules.iter().enumerate() {
        let Some(color) = rule.foreground else {
            continue;
        };
        for selector in &rule.selectors {
            if selector.contains(" - ") || selector.contains('-') && selector.starts_with('-') {
                continue;
            }
            let (target, slot) = match selector.rsplit_once(' ') {
                Some((_, last)) => (last, &mut parented),
                None => (selector.as_str(), &mut best),
            };
            if let Some(weight) = specificity(target, scope)
                && slot.is_none_or(|(w, i, _)| (weight, index) >= (w, i))
            {
                *slot = Some((weight, index, color));
            }
        }
    }
    best.or(parented).map(|(_, _, color)| color)
}

/// The first of `scopes` the rules color.
fn first_rule(rules: &[TokenRule], scopes: &[&str]) -> Option<Hsla> {
    scopes.iter().find_map(|scope| rule_color(rules, scope))
}

fn syntax(vs: &VsCodeTheme, foreground: Hsla) -> SyntaxColors {
    let rules = &vs.token_rules;
    // A rule without a scope sets the default foreground.
    let text = rules
        .iter()
        .rev()
        .find(|rule| rule.selectors.is_empty())
        .and_then(|rule| rule.foreground)
        .or_else(|| vs.colors.get("editor.foreground").copied())
        .unwrap_or(foreground);
    let semantic = |keys: &[&str]| keys.iter().find_map(|key| vs.semantic.get(*key).copied());
    let pick = |scopes: &[&str]| first_rule(rules, scopes);

    let comment = pick(&["comment.line", "comment.block", "comment"]).unwrap_or(text);
    let keyword = pick(&[
        "keyword.other",
        "storage.type",
        "storage.modifier",
        "keyword",
    ])
    .unwrap_or(text);
    let function = pick(&[
        "entity.name.function",
        "support.function",
        "meta.function-call.generic",
    ])
    .or_else(|| semantic(&["function"]))
    .unwrap_or(text);
    let r#type = pick(&["entity.name.type", "support.type", "entity.name.class"])
        .or_else(|| semantic(&["type", "class"]))
        .unwrap_or(text);
    let variable = pick(&["variable.other.readwrite", "variable.other", "variable"])
        .or_else(|| semantic(&["variable"]))
        .unwrap_or(text);
    let constant = pick(&["variable.other.constant", "constant.other", "constant"])
        .or_else(|| semantic(&["variable.readonly", "enumMember"]))
        .unwrap_or(text);
    let string = pick(&["string.quoted.double", "string"]).unwrap_or(text);
    let punctuation = pick(&[
        "punctuation.separator.delimiter",
        "punctuation.terminator",
        "punctuation",
    ])
    .unwrap_or(text);
    SyntaxColors {
        text,
        comment,
        doc_comment: pick(&["comment.block.documentation", "comment.line.documentation"])
            .unwrap_or(comment),
        keyword,
        control: pick(&["keyword.control"]).unwrap_or(keyword),
        function,
        method: pick(&[
            "entity.name.function.member",
            "entity.name.function.method",
            "meta.method-call",
        ])
        .or_else(|| semantic(&["method"]))
        .unwrap_or(function),
        macro_: pick(&[
            "entity.name.function.macro",
            "entity.name.macro",
            "support.function.macro",
        ])
        .or_else(|| semantic(&["macro"]))
        .unwrap_or(function),
        r#type,
        builtin_type: pick(&[
            "support.type.primitive",
            "storage.type.primitive",
            "support.type.builtin",
        ])
        .unwrap_or(r#type),
        constructor: pick(&[
            "entity.name.function.constructor",
            "entity.name.type.class",
            "entity.name.class",
        ])
        .unwrap_or(r#type),
        variable,
        variable_builtin: pick(&["variable.language.this", "variable.language"]).unwrap_or(keyword),
        parameter: pick(&["variable.parameter"])
            .or_else(|| semantic(&["parameter"]))
            .unwrap_or(variable),
        property: pick(&[
            "variable.other.property",
            "variable.other.object.property",
            "support.variable.property",
            "meta.object-literal.key",
            "variable.other.member",
        ])
        .or_else(|| semantic(&["property"]))
        .unwrap_or(variable),
        constant,
        number: pick(&["constant.numeric.decimal", "constant.numeric"]).unwrap_or(constant),
        boolean: pick(&["constant.language.boolean", "constant.language"]).unwrap_or(constant),
        string,
        string_escape: pick(&["constant.character.escape"]).unwrap_or(string),
        string_special: pick(&["string.regexp", "string.other"]).unwrap_or(string),
        character: pick(&["constant.character", "string.quoted.single"]).unwrap_or(string),
        operator: pick(&["keyword.operator"]).unwrap_or(punctuation),
        punctuation,
        punctuation_bracket: pick(&[
            "punctuation.section.braces",
            "punctuation.definition.block",
            "meta.brace",
        ])
        .unwrap_or(punctuation),
        attribute: pick(&[
            "entity.other.attribute-name",
            "meta.attribute",
            "meta.decorator",
            "entity.name.function.decorator",
        ])
        .unwrap_or(text),
        namespace: pick(&[
            "entity.name.namespace",
            "entity.name.module",
            "entity.name.type.module",
        ])
        .or_else(|| semantic(&["namespace"]))
        .unwrap_or(r#type),
        label: pick(&["entity.name.label"]).unwrap_or(text),
        tag: pick(&["entity.name.tag"]).unwrap_or(keyword),
        link: pick(&["markup.underline.link", "string.other.link"]).unwrap_or(string),
        emphasis: pick(&["markup.italic", "markup.bold"]).unwrap_or(text),
        title: pick(&["markup.heading", "entity.name.section"]).unwrap_or(keyword),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(selectors: &[&str], color: u32) -> TokenRule {
        TokenRule {
            selectors: selectors.iter().map(|s| s.to_string()).collect(),
            foreground: Some(hex(color)),
        }
    }

    /// Dracula, in part.
    fn dracula() -> VsCodeTheme {
        let colors = [
            ("editor.background", 0x282A36),
            ("editor.foreground", 0xF8F8F2),
            ("sideBar.background", 0x21222C),
            ("activityBarBadge.background", 0xBD93F9),
            ("editorLineNumber.foreground", 0x6272A4),
            ("terminal.ansiRed", 0xFF5555),
            ("gitDecoration.modifiedResourceForeground", 0x8BE9FD),
        ]
        .into_iter()
        .map(|(key, color)| (key.to_string(), hex(color)))
        .collect();
        VsCodeTheme {
            name: "Dracula".into(),
            appearance: Some(Appearance::Dark),
            colors,
            token_rules: vec![
                rule(&["comment", "punctuation.definition.comment"], 0x6272A4),
                rule(&["keyword", "storage.type", "storage.modifier"], 0xFF79C6),
                rule(&["entity.name.function", "support.function"], 0x50FA7B),
                rule(&["string"], 0xF1FA8C),
                rule(&["constant.numeric", "constant.language"], 0xBD93F9),
                rule(&["variable.parameter"], 0xFFB86C),
                rule(&["source.rust keyword.control"], 0x111111),
                rule(&["entity.name.type", "support.class"], 0x8BE9FD),
            ],
            semantic: HashMap::new(),
        }
    }

    #[test]
    fn a_vs_code_theme_colors_glint_and_keeps_the_rest() {
        let mut vs = dracula();
        for (key, color) in [
            ("panel.border", 0xBD93F9),
            ("titleBar.activeBackground", 0x21222C),
            ("editorGroupHeader.tabsBackground", 0x191A21),
        ] {
            vs.colors.insert(key.into(), hex(color));
        }
        let t = theme(&vs);
        assert_eq!(t.name.as_ref(), "Dracula");
        assert_eq!(t.appearance, Appearance::Dark);
        for (what, color, wanted) in [
            (
                "the first background darker than the panel",
                t.surface.canvas,
                0x191A21,
            ),
            ("the panel", t.surface.panel, 0x21222C),
            ("the editor", t.editor.background, 0x282A36),
            ("text", t.text.primary, 0xF8F8F2),
            ("the accent", t.accent.primary, 0xBD93F9),
            ("line numbers", t.editor.line_number, 0x6272A4),
            ("the terminal's red", t.terminal.normal[1], 0xFF5555),
            ("an error, in the ANSI red", t.status.error, 0xFF5555),
            ("a modified file", t.git.modified, 0x8BE9FD),
        ] {
            assert_eq!(color, hex(wanted), "{what}");
        }
        let outline = t.border.subtle;
        assert_ne!(
            outline,
            hex(0xBD93F9),
            "islands are not outlined in panel.border"
        );

        // What a theme does not say stays Glint's own, in the look the theme is for.
        let light = theme(&VsCodeTheme {
            name: "Plain Light".into(),
            appearance: Some(Appearance::Light),
            ..VsCodeTheme::default()
        });
        let nova = Theme::light();
        assert_eq!(light.appearance, Appearance::Light);
        assert_eq!(light.surface.panel, nova.surface.panel);
        assert_eq!(light.accent.primary, nova.accent.primary);
        assert_eq!(
            light.syntax.keyword, nova.text.primary,
            "no rules: the foreground"
        );
    }

    #[test]
    fn tokens_take_the_most_specific_rule() {
        let s = theme(&dracula()).syntax;
        assert_eq!(s.text, hex(0xF8F8F2));
        assert_eq!(s.comment, hex(0x6272A4));
        assert_eq!(
            s.doc_comment,
            hex(0x6272A4),
            "a documentation comment is a comment"
        );
        assert_eq!(s.keyword, hex(0xFF79C6));
        // `keyword.control` has only a parented rule (`source.rust …`): the
        // plain `keyword` rule wins.
        assert_eq!(s.control, hex(0xFF79C6));
        assert_eq!(s.function, hex(0x50FA7B));
        assert_eq!(s.method, hex(0x50FA7B), "a method is a function");
        assert_eq!(s.string, hex(0xF1FA8C));
        assert_eq!(s.number, hex(0xBD93F9));
        assert_eq!(s.boolean, hex(0xBD93F9));
        assert_eq!(s.parameter, hex(0xFFB86C));
        assert_eq!(s.r#type, hex(0x8BE9FD));
        assert_eq!(s.punctuation, hex(0xF8F8F2), "no rule: the foreground");
    }

    #[test]
    fn colors_as_vs_code_writes_them() {
        let vs = VsCodeTheme::from_text(
            "Night",
            Some(false),
            [
                ("editor.background", "#101010"),
                ("editor.foreground", "#eee"),
                ("focusBorder", "#3388ff80"),
                ("bad", "not a color"),
            ],
            [
                (vec!["keyword".to_string()], Some("#ff0000")),
                (Vec::new(), None),
            ],
            [("function", "#00ff00"), ("x", "nope")],
        );
        assert_eq!(vs.appearance, Some(Appearance::Dark));
        assert_eq!(vs.colors["editor.background"], hex(0x101010));
        assert_eq!(vs.colors["editor.foreground"], hex(0xEEEEEE));
        assert!((vs.colors["focusBorder"].a - 0.5).abs() < 0.01);
        assert!(!vs.colors.contains_key("bad"));
        assert_eq!(vs.token_rules[0].foreground, Some(hex(0xFF0000)));
        assert_eq!(vs.token_rules[1].foreground, None);
        assert_eq!(vs.semantic.len(), 1);
    }

    #[test]
    fn selectors_match_by_dot_prefix_and_a_later_rule_wins_a_tie() {
        let rules = vec![
            rule(&["keyword"], 0x000001),
            rule(&["keyword.control"], 0x000002),
            rule(&["keyword"], 0x000003),
            rule(&["source.js keyword.operator"], 0x000004),
        ];
        assert_eq!(
            rule_color(&rules, "keyword.control.flow"),
            Some(hex(0x000002))
        );
        assert_eq!(rule_color(&rules, "keyword.other"), Some(hex(0x000003)));
        assert_eq!(rule_color(&rules, "keywords"), None, "not a dot prefix");
        assert_eq!(rule_color(&rules, "keyword.operator"), Some(hex(0x000003)));
        assert_eq!(
            rule_color(&rules[3..], "keyword.operator.new"),
            Some(hex(0x000004))
        );
    }

    #[test]
    fn linked_editing_background_fills_linked_names() {
        let mut vs = dracula();
        assert_eq!(
            theme(&vs).editor.linked_editing,
            Theme::dark().editor.linked_editing,
            "not set: Nova's"
        );
        vs.colors.insert(
            "editor.linkedEditingBackground".into(),
            crate::hexa(0xFF79C64D),
        );
        assert_eq!(theme(&vs).editor.linked_editing, crate::hexa(0xFF79C64D));
        // Only the box set: the fill takes the box's hue, at Nova's strength.
        let mut vs = dracula();
        vs.colors
            .insert("editorBracketMatch.background".into(), hex(0x515A6B));
        let t = theme(&vs);
        let (fill, box_) = (
            Rgba::from(t.editor.linked_editing),
            Rgba::from(t.editor.bracket_match),
        );
        assert!(
            (fill.r - box_.r).abs() < 1e-3
                && (fill.g - box_.g).abs() < 1e-3
                && (fill.b - box_.b).abs() < 1e-3,
            "the box's hue: {fill:?} in {box_:?}"
        );
        assert!((t.editor.linked_editing.a - Theme::dark().editor.linked_editing.a).abs() < 1e-3);
    }
}
