//! What a chain of calls on a `div()` draws, read from a source: the longest of the readers behind
//! `owner_rules.rs`. It sees a popup or a tag that a private function draws, too.

use super::owner_rules::Kind;

/// One call of a chain: its name and what is in its brackets.
type Call<'a> = (&'a str, &'a str);

/// What `code` (a source as [`code_of`] gives it) draws by hand: (1-based line of the `div()`,
/// kind).
pub(super) fn drawn_by_hand(code: &str) -> Vec<(usize, Kind)> {
    let mut found = Vec::new();
    for start in ["div()", "h_flex()", "v_flex()"] {
        for (at, _) in code.match_indices(start) {
            let before = code[..at].chars().next_back();
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
                continue;
            }
            let mut calls = Vec::new();
            if start == "v_flex()" {
                calls.push(("flex_col", ""));
            }
            read_chain(&code[at + start.len()..], &mut calls);
            let line = code[..at].matches('\n').count() + 1;
            found.extend(kinds_of(&calls).into_iter().map(|kind| (line, kind)));
        }
    }
    found
}

fn kinds_of(calls: &[Call]) -> Vec<Kind> {
    let has = |name: &str| calls.iter().any(|(call, _)| *call == name);
    let has_any = |names: &[&str]| names.iter().any(|name| has(name));
    let starts = |start: &str| calls.iter().any(|(call, _)| call.starts_with(start));

    let one_px = |side: &str| {
        let mut sides = calls.iter().filter(|(call, _)| *call == side);
        sides.any(|(_, args)| ["px(1.)", "px(1.0)"].contains(&args.trim()))
    };
    let rounded = starts("rounded");
    let outlined = has_any(&["border", "border_1", "border_2"]);
    let filled = has("bg");
    let column = has("flex_col");
    // All around, or at a side: `p`, `px`, `pl`, `pr`, and the same with a size (`px_2p5`).
    let padded = calls.iter().any(|(call, _)| {
        let side = call.split('_').next().unwrap_or(call);
        ["p", "px", "pl", "pr"].contains(&side)
    });
    let clicked = has("on_click");
    let holds_field = calls
        .iter()
        .any(|(_, args)| args.contains("Input::new(") || args.contains("Textarea::new("));

    let popup = starts("shadow");
    let field = rounded && outlined && !column && holds_field;
    let tag = rounded && padded && (filled || outlined) && !(column || clicked || popup || field);
    [
        (Kind::Popup, popup),
        (
            Kind::Line,
            filled && (one_px("h") || one_px("w") || has_any(&["h_px", "w_px"])),
        ),
        (Kind::Tag, tag),
        (Kind::Field, field),
        (Kind::Card, rounded && outlined && column),
        (Kind::Click, clicked && !has("cursor_pointer")),
    ]
    .into_iter()
    .filter_map(|(kind, drawn)| drawn.then_some(kind))
    .collect()
}

/// Reads the calls `code` starts with (`.flex().gap(px(4.))…`) into `calls`, with those that a
/// closure of `when`, `map` and the like makes on the same element.
fn read_chain<'a>(code: &'a str, calls: &mut Vec<Call<'a>>) {
    let mut rest = code;
    while let Some(call) = rest.trim_start().strip_prefix('.') {
        let call = call.trim_start();
        let end = call.find(|c: char| !is_word(c)).unwrap_or(call.len());
        let name = &call[..end];
        // A turbofish between the name and the brackets.
        let after = match call[end..].strip_prefix("::<") {
            Some(types) => types.find('(').map_or("", |at| &types[at..]),
            None => call[end..].trim_start(),
        };
        if !after.starts_with('(') {
            return;
        }
        let close = closing(after);
        let args = &after[1..close];
        calls.push((name, args));
        if ["when", "when_some", "when_none", "when_else", "map"].contains(&name) {
            for (element, body) in closures(args) {
                for (at, _) in body.match_indices(element) {
                    let whole = !body[..at]
                        .chars()
                        .next_back()
                        .is_some_and(|c| is_word(c) || c == '.');
                    if whole {
                        // Another word that starts the same is not followed by a dot.
                        read_chain(&body[at + element.len()..], calls);
                    }
                }
            }
        }
        rest = after.get(close + 1..).unwrap_or("");
    }
}

/// The closures in `args`: the name of each one's first parameter, and what follows it.
fn closures(args: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = args;
    // Outside nested brackets only: a closure deeper in draws something else.
    let mut depth = 0usize;
    let mut chars = rest.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '|' if depth == 0 => {
                let Some(length) = rest[at + 1..].find('|') else {
                    return out;
                };
                let parameters = &rest[at + 1..at + 1 + length];
                let first = parameters.trim_start().trim_start_matches("mut ");
                let end = first.find(|c: char| !is_word(c)).unwrap_or(first.len());
                rest = &rest[at + length + 2..];
                if end > 0 {
                    out.push((&first[..end], body_of(rest)));
                }
                chars = rest.char_indices();
            }
            _ => {}
        }
    }
    out
}

/// A closure's body: up to the comma that ends it.
fn body_of(code: &str) -> &str {
    let mut depth = 0usize;
    for (at, c) in code.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return &code[..at],
            _ => {}
        }
    }
    code
}

pub(super) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where the bracket that `code` starts with is closed.
pub(super) fn closing(code: &str) -> usize {
    let mut depth = 0usize;
    for (at, c) in code.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at;
                }
            }
            _ => {}
        }
    }
    code.len()
}

/// The code of `source`: its comments, strings, character literals and `#[cfg(test)]` items are
/// blank, so that brackets and names in them are not read, and its lines stay where they are.
pub(super) fn code_of(source: &str) -> String {
    without_tests(without_words(source))
}

/// `source` with a space for every character of its comments, strings and character literals.
fn without_words(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    while let Some(c) = source[at..].chars().next() {
        let rest = &source[at..];
        let in_word = source[..at].chars().next_back().is_some_and(is_word);
        let raw = rest.strip_prefix('b').unwrap_or(rest);
        let length = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            rest.find("*/").map_or(rest.len(), |end| end + 2)
        } else if !in_word
            && raw.starts_with('r')
            && raw[1..].trim_start_matches('#').starts_with('"')
        {
            let hashes = raw[1..].find('"').unwrap_or(0);
            let open = rest.len() - raw.len() + 1 + hashes + 1;
            let end = format!("\"{}", "#".repeat(hashes));
            rest[open..]
                .find(&end)
                .map_or(rest.len(), |at| open + at + end.len())
        } else if c == '"' {
            1 + quoted(&rest[1..], '"')
        } else if c == '\'' {
            character(rest)
        } else {
            0
        };
        if length == 0 {
            out.push(c);
            at += c.len_utf8();
            continue;
        }
        out.extend(
            rest[..length]
                .chars()
                .map(|c| if c == '\n' { '\n' } else { ' ' }),
        );
        at += length;
    }
    out
}

/// The length of what is left of a quoted text, its closing `end` included.
fn quoted(rest: &str, end: char) -> usize {
    let mut escaped = false;
    for (at, c) in rest.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            c if c == end => return at + 1,
            _ => {}
        }
    }
    rest.len()
}

/// The length of the character literal `rest` starts with; none for a lifetime.
fn character(rest: &str) -> usize {
    let mut chars = rest[1..].chars();
    match (chars.next(), chars.next()) {
        (Some('\\'), _) => 1 + quoted(&rest[1..], '\''),
        (Some(c), Some('\'')) => 1 + c.len_utf8() + 1,
        _ => 0,
    }
}

/// `code` with its `#[cfg(test)]` items blank, their lines kept.
fn without_tests(code: String) -> String {
    const MARK: &str = "#[cfg(test)]";
    let mut code = code;
    while let Some(start) = code.find(MARK) {
        let rest = &code[start..];
        let end = match (rest.find('{'), rest.find(';')) {
            (Some(open), semicolon) if semicolon.is_none_or(|at| open < at) => {
                open + closing(&rest[open..]) + 1
            }
            (_, Some(semicolon)) => semicolon + 1,
            _ => rest.len(),
        };
        let end = (start + end).min(code.len());
        let blank: String = code[start..end]
            .chars()
            .map(|c| if c == '\n' { '\n' } else { ' ' })
            .collect();
        code.replace_range(start..end, &blank);
    }
    code
}
