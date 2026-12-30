//! The rule that comes with `glint_platform::timing::HANG_GUARD`: test code waits a
//! minute for an event before it calls it a hang.
//!
//! On a CI machine busy with other builds, what takes milliseconds alone can take
//! seconds. A shorter deadline is a window such a machine misses: a scripted agent's
//! 10 s can run out with nothing wrong. The
//! check reads every test under `crates/` for the shapes such a deadline takes. It reads
//! the text, not the types, so it knows the common shapes only.

use crate::common;

use std::collections::{BTreeSet, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_platform::timing::HANG_GUARD;

/// What a wait under a minute that is not a hang guard says in a comment above it (or
/// in it), with why: a window in which nothing may happen, which a busy machine only
/// makes easier to pass, or a product timeout that is what the test is about.
const KEPT: &str = "not a hang guard";

/// Every wait in test code under `crates/` that gives up in less than [`HANG_GUARD`].
/// Test code is a crate's `tests` folder, an item under a `#[cfg(test)]` attribute, and
/// a file only a `#[cfg(test)]` module declaration brings in. A wait is a deadline
/// `Instant::now() + <literal>`, a literal given to a call that waits (`recv_timeout`,
/// `wait_ready`, `wait_for`, a `…_timeout` field), a constant or binding named for a
/// wait (`WAIT`, `TIMEOUT`, `deadline`), and `elapsed() < <literal>` that ends a loop.
#[test]
fn no_test_gives_up_waiting_in_less_than_a_minute() {
    let root = common::repository_root();
    let crates = root.join("crates");
    let files = common::rust_files(&crates);
    let only_for_tests = built_only_for_tests(&files);
    let mut found = Vec::new();
    for file in &files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        let whole = in_a_tests_folder(&crates, file) || only_for_tests.contains(file);
        for (line, code) in short_waits(&text, whole) {
            let shown = file.strip_prefix(&root).unwrap_or(file).display();
            found.push(format!("{shown}:{line}: {code}"));
        }
    }
    assert!(
        found.is_empty(),
        "waits in test code that give up in less than a minute. On a busy machine what \
         takes milliseconds alone can take seconds: wait for the event with \
         glint_platform::timing::HANG_GUARD (a crate without glint-platform includes \
         crates/glint-platform/src/timing.rs by its path). A window that is what the test \
         is about says \"{KEPT}\" and why in a comment above it:\n{}",
        found.join("\n")
    );
}

/// The check finds each shape in test code, and nothing outside it, in strings or in
/// comments, nothing a minute long or longer, and nothing a comment keeps. A file is test code
/// when only a module declaration under a `#[cfg(test)]` attribute brings it in.
#[test]
fn the_shapes_of_a_short_wait_are_found() {
    let sample = r#"
fn product() {
    let deadline = Instant::now() + Duration::from_secs(4);
}

#[cfg(test)]
mod tests {
    const WAIT: Duration = Duration::from_secs(10);
    fn a() {
        let deadline = Instant::now() + Duration::from_secs(10);
        let left = rx.recv_timeout(Duration::from_millis(50));
        assert!(index.wait_ready(std::time::Duration::from_secs(10)));
        while !done() && started.elapsed() < Duration::from_secs(30) {}
        loop {
            assert!(started.elapsed() < Duration::from_secs(20), "never");
        }
        let options = Options { save_timeout: Duration::from_millis(300) };
        // Nothing may arrive in this window: not a hang guard.
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());
        let guard = Instant::now() + HANG_GUARD;
        let long = Instant::now() + Duration::from_secs(120);
        std::thread::sleep(Duration::from_millis(5));
        assert!(started.elapsed() < Duration::from_millis(500), "a drop does not wait");
        let text = "Instant::now() + Duration::from_secs(1)";
        let quote = '"';
        // Instant::now() + Duration::from_secs(1)
        let answered = loop {
            match found() {
                None if asked.elapsed() < Duration::from_secs(10) => {}
                _ => break,
            }
        };
    }
}

fn product_again() {
    let deadline = Instant::now() + Duration::from_secs(4);
}

#[cfg(test)]
const SHORT_WAIT: Duration = Duration::from_secs(5);
const PRODUCT_TIMEOUT: Duration = Duration::from_secs(5);
"#;
    let lines: Vec<usize> = short_waits(sample, false)
        .into_iter()
        .map(|(line, _)| line)
        .collect();
    assert_eq!(lines, [8, 10, 11, 12, 13, 15, 17, 29, 41]);
    // A file that is all test code: the product's deadlines count too.
    let lines: Vec<usize> = short_waits(sample, true)
        .into_iter()
        .map(|(line, _)| line)
        .collect();
    assert_eq!(lines, [3, 8, 10, 11, 12, 13, 15, 17, 29, 37, 41, 42]);

    let sample = "#[cfg(test)]\nmod tests;\nmod other;\n#[cfg(all(test, unix))]\n\
                  #[path = \"x/y.rs\"]\npub(crate) mod z;\n#[cfg(not(test))]\nmod real;\n\
                  #[cfg(test)]\nmod inline {\n    mod inner;\n}\n";
    assert_eq!(
        declared_modules(sample),
        [
            (Declared::Name("tests".into()), true),
            (Declared::Name("other".into()), false),
            (Declared::Path("x/y.rs".into()), true),
            (Declared::Name("real".into()), false),
        ]
    );
}

/// Whether `file` is in a crate's `tests` folder (`crates/<crate>/tests/…`).
fn in_a_tests_folder(crates: &Path, file: &Path) -> bool {
    file.strip_prefix(crates)
        .ok()
        .and_then(|inside| inside.components().nth(1))
        .is_some_and(|folder| folder.as_os_str() == "tests")
}

/// The files `#[cfg(test)]` module declarations bring in (`#[cfg(test)] mod tests;`), and
/// the files those declare in turn.
fn built_only_for_tests(files: &[PathBuf]) -> BTreeSet<PathBuf> {
    let mut queue = VecDeque::new();
    for file in files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        for (declared, gated) in declared_modules(&text) {
            if gated && let Some(path) = module_file(file, &declared) {
                queue.push_back(path);
            }
        }
    }
    let mut found = BTreeSet::new();
    while let Some(file) = queue.pop_front() {
        if !found.insert(file.clone()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        for (declared, _) in declared_modules(&text) {
            if let Some(path) = module_file(&file, &declared) {
                queue.push_back(path);
            }
        }
    }
    found
}

/// A module declared in a file (`mod name;`), by its name or its `#[path]`.
#[derive(Debug, PartialEq)]
enum Declared {
    Name(String),
    Path(String),
}

/// The modules a file declares outside any block (`mod name;`), each with whether a
/// `#[cfg(…)]` above it builds it for tests only.
fn declared_modules(text: &str) -> Vec<(Declared, bool)> {
    let code = code_mask(text);
    let mut found = Vec::new();
    let mut attributes: Vec<&str> = Vec::new();
    let mut depth = 0usize;
    let mut offset = 0;
    for line in text.split('\n') {
        let start = offset;
        offset += line.len() + 1;
        let trimmed = line.trim();
        let at_top = depth == 0;
        // Brackets in code only: `'{'` and `"}"` open and close nothing.
        for (i, c) in line.bytes().enumerate() {
            match c {
                b'{' if code[start + i] => depth += 1,
                b'}' if code[start + i] => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        if !at_top {
            continue;
        }
        if trimmed.starts_with("#[") {
            attributes.push(trimmed);
            continue;
        }
        if trimmed.starts_with("//") {
            continue;
        }
        let item = std::mem::take(&mut attributes);
        let Some(name) = module_name(trimmed) else {
            continue;
        };
        let gated = item.iter().any(|attribute| {
            attribute
                .strip_prefix("#[cfg(")
                .is_some_and(builds_for_tests_only)
        });
        let path = item.iter().find_map(|attribute| {
            let rest = attribute.strip_prefix("#[path")?.trim_start();
            let rest = rest.strip_prefix('=')?.trim_start().strip_prefix('"')?;
            Some(rest[..rest.find('"')?].to_string())
        });
        found.push((path.map_or(Declared::Name(name), Declared::Path), gated));
    }
    found
}

/// The name a line declares a module of in another file (`pub(crate) mod tests;`).
fn module_name(line: &str) -> Option<String> {
    let rest = match line.strip_prefix("pub") {
        Some(rest) if rest.starts_with('(') => rest[rest.find(')')? + 1..].trim_start(),
        Some(rest) => rest.trim_start(),
        None => line,
    };
    let name = rest.strip_prefix("mod ")?.trim().strip_suffix(';')?.trim();
    (!name.is_empty() && name.chars().all(is_ident)).then(|| name.to_string())
}

/// Whether a `cfg` predicate (what follows `#[cfg(`) holds only in a test build.
fn builds_for_tests_only(predicate: &str) -> bool {
    let bare: String = predicate.chars().filter(|c| !c.is_whitespace()).collect();
    !bare.contains("not(test)") && has_word(&bare, "test")
}

fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The file a module declared in `file` lives in.
fn module_file(file: &Path, declared: &Declared) -> Option<PathBuf> {
    let folder = file.parent()?;
    let candidates = match declared {
        Declared::Path(path) => vec![folder.join(path)],
        Declared::Name(name) => {
            let stem = file.file_stem()?.to_str()?;
            let base = if matches!(stem, "lib" | "main" | "mod") {
                folder.to_path_buf()
            } else {
                folder.join(stem)
            };
            vec![
                base.join(format!("{name}.rs")),
                base.join(name).join("mod.rs"),
            ]
        }
    };
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .and_then(|path| path.canonicalize().ok())
}

/// The short waits in `text` (each line once, with the line's text), in test code: all
/// of it when `whole`, else what `#[cfg(test)]` attributes cover.
fn short_waits(text: &str, whole: bool) -> Vec<(usize, String)> {
    let code = code_mask(text);
    let regions: Vec<Range<usize>> = if whole {
        std::iter::once(0..text.len()).collect()
    } else {
        test_regions(text, &code)
    };
    let mut found: Vec<(usize, String)> = Vec::new();
    for (at, length) in duration_literals(text, &code) {
        if length >= HANG_GUARD || !regions.iter().any(|region| region.contains(&at)) {
            continue;
        }
        if !is_wait(text, &code, at) || kept(text, &code, at) {
            continue;
        }
        let line = text[..at].matches('\n').count() + 1;
        if found.last().is_some_and(|(last, _)| *last == line) {
            continue;
        }
        let shown = text.lines().nth(line - 1).unwrap_or_default().trim();
        found.push((line, shown.to_string()));
    }
    found
}

/// Which bytes of `text` are code: not in a comment, a string or a character literal.
fn code_mask(text: &str) -> Vec<bool> {
    let b = text.as_bytes();
    let ident = |i: usize| b[i].is_ascii_alphanumeric() || b[i] == b'_';
    let mut mask = vec![true; b.len()];
    let mut i = 0;
    while i < b.len() {
        let start = i;
        if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i..].starts_with(b"/*") {
            let mut depth = 0;
            while i < b.len() {
                if b[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if b[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
        } else if b[i] == b'"' {
            i += 1;
            while i < b.len() && b[i] != b'"' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i += 1;
        } else if b[i] == b'r'
            && (i == 0 || !ident(i - 1) || (b[i - 1] == b'b' && (i < 2 || !ident(i - 2))))
            && let Some(hashes) = raw_string_hashes(&b[i + 1..])
        {
            let closing: Vec<u8> = std::iter::once(b'"')
                .chain(std::iter::repeat_n(b'#', hashes))
                .collect();
            i += hashes + 2;
            while i < b.len() && !b[i..].starts_with(&closing) {
                i += 1;
            }
            i += closing.len();
        } else if b[i] == b'\'' {
            // A character ('x', '\n', 'é'), or a lifetime or a label ('a), which is code.
            let next = b.get(i + 1).copied().unwrap_or(b' ');
            if next == b'\\' {
                i += 3;
                while i < b.len() && b[i] != b'\'' {
                    i += 1;
                }
                i += 1;
            } else {
                let width = text[i + 1..].chars().next().map_or(1, char::len_utf8);
                if b.get(i + 1 + width) == Some(&b'\'') {
                    i += width + 2;
                } else {
                    i += 1;
                    continue;
                }
            }
        } else {
            i += 1;
            continue;
        }
        let end = i.min(b.len());
        mask[start..end].fill(false);
    }
    mask
}

/// How many `#` a raw string that starts after the `r` has (`r#"…"#` has one), if one
/// starts there.
fn raw_string_hashes(after_r: &[u8]) -> Option<usize> {
    let hashes = after_r.iter().take_while(|&&c| c == b'#').count();
    (after_r.get(hashes) == Some(&b'"')).then_some(hashes)
}

/// The byte ranges `#[cfg(…)]` attributes that build for tests only cover: from the
/// attribute to the end of the item's block. A file-wide `#![cfg(test)]` covers it all.
fn test_regions(text: &str, code: &[bool]) -> Vec<Range<usize>> {
    let b = text.as_bytes();
    let mut regions = Vec::new();
    for (at, _) in text
        .match_indices("#[cfg(")
        .chain(text.match_indices("#![cfg("))
    {
        if !code[at] {
            continue;
        }
        let open = at + text[at..].find('(').unwrap_or(0);
        let Some(close) = matching(b, code, open, b'(', b')') else {
            continue;
        };
        if !builds_for_tests_only(&text[open + 1..close]) {
            continue;
        }
        if text[at..].starts_with("#![") {
            regions.push(0..text.len());
            continue;
        }
        // The item: to the end of its block, or to the `;` that ends it first
        // (`const WAIT: Duration = …;`; a `mod tests;` brings in a file, read on its own).
        let body = (close..b.len()).find(|&i| code[i] && (b[i] == b'{' || b[i] == b';'));
        match body {
            Some(open) if b[open] == b'{' => {
                if let Some(end) = matching(b, code, open, b'{', b'}') {
                    regions.push(at..end + 1);
                }
            }
            Some(end) => regions.push(at..end + 1),
            None => {}
        }
    }
    regions
}

/// Where the bracket that `open` opens is closed.
fn matching(b: &[u8], code: &[bool], open: usize, opens: u8, closes: u8) -> Option<usize> {
    let mut depth = 0usize;
    for i in open..b.len() {
        if !code[i] {
            continue;
        }
        if b[i] == opens {
            depth += 1;
        } else if b[i] == closes {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// Every `Duration::from_secs(<number>)` (and `from_millis`, `from_micros`,
/// `from_nanos`, `from_secs_f64`, `from_secs_f32`) in code: where its path starts
/// (`std::time::` included), and the length it says.
fn duration_literals(text: &str, code: &[bool]) -> Vec<(usize, Duration)> {
    let mut found = Vec::new();
    for (at, _) in text.match_indices("Duration::from_") {
        if !code[at] {
            continue;
        }
        let rest = &text[at + "Duration::from_".len()..];
        let Some(open) = rest.find('(') else {
            continue;
        };
        let unit = &rest[..open];
        let Some(close) = rest[open..].find(')') else {
            continue;
        };
        let number: String = rest[open + 1..open + close]
            .chars()
            .filter(|&c| c != '_' && !c.is_whitespace())
            .collect();
        let length = match unit {
            "secs" => number.parse().ok().map(Duration::from_secs),
            "millis" => number.parse().ok().map(Duration::from_millis),
            "micros" => number.parse().ok().map(Duration::from_micros),
            "nanos" => number.parse().ok().map(Duration::from_nanos),
            "secs_f64" | "secs_f32" => number
                .trim_end_matches("f64")
                .trim_end_matches("f32")
                .parse()
                .ok()
                .and_then(|secs: f64| Duration::try_from_secs_f64(secs).ok()),
            _ => None,
        };
        if let Some(length) = length {
            found.push((path_start(text, at), length));
        }
    }
    found
}

/// Where the path that names the item at `at` starts (`std::time::Duration` starts
/// at `std`).
fn path_start(text: &str, mut at: usize) -> usize {
    while let Some(before) = text[..at].strip_suffix("::") {
        let segment = before.len() - before.trim_end_matches(is_ident).len();
        if segment == 0 {
            break;
        }
        at = before.len() - segment;
    }
    at
}

/// The code from `from` to `to`, with what is not code (comments, strings) blanked.
fn code_between(text: &str, code: &[bool], from: usize, to: usize) -> String {
    text[from..to]
        .char_indices()
        .map(|(i, c)| if code[from + i] { c } else { ' ' })
        .collect()
}

/// Where the statement that `at` is in starts: after the last `;`, `{` or `}` before it.
fn statement_start(text: &str, code: &[bool], at: usize) -> usize {
    let b = text.as_bytes();
    (0..at)
        .rev()
        .find(|&i| code[i] && matches!(b[i], b';' | b'{' | b'}'))
        .map_or(0, |i| i + 1)
}

/// The names of the calls (and macros) `at` is an argument of, the innermost first, up
/// to the block the statement is in.
fn enclosing_calls(text: &str, code: &[bool], at: usize) -> Vec<String> {
    let b = text.as_bytes();
    let mut names = Vec::new();
    let mut depth = 0usize;
    for i in (0..at).rev() {
        if !code[i] {
            continue;
        }
        match b[i] {
            b')' | b']' => depth += 1,
            b'(' | b'[' if depth > 0 => depth -= 1,
            b'(' => {
                let before = text[..i].trim_end_matches('!');
                let start = before.trim_end_matches(is_ident).len();
                names.push(before[start..].to_string());
            }
            b'{' | b';' if depth == 0 => break,
            b'}' => depth += 1,
            b'{' => depth -= 1,
            _ => {}
        }
    }
    names
}

/// Whether `at` is in a loop's body, within the function it is in.
fn in_a_loop(text: &str, code: &[bool], at: usize) -> bool {
    let b = text.as_bytes();
    let mut depth = 0usize;
    for i in (0..at).rev() {
        if !code[i] {
            continue;
        }
        match b[i] {
            b'}' => depth += 1,
            b'{' if depth > 0 => depth -= 1,
            b'{' => {
                let header = code_between(text, code, statement_start(text, code, i), i);
                let header = header.trim_start();
                let header = match header.strip_prefix('\'') {
                    Some(labelled) => labelled[labelled.find(':').map_or(0, |c| c + 1)..].trim(),
                    None => header,
                };
                // `while … {`, `for … {`, `loop {`, `let found = loop {`.
                let ends_a_loop = header
                    .trim_end()
                    .strip_suffix("loop")
                    .is_some_and(|rest| !rest.chars().next_back().is_some_and(is_ident));
                if ends_a_loop || header.starts_with("while ") || header.starts_with("for ") {
                    return true;
                }
                // A function's body, or a closure's: the loop it is called in does not
                // count.
                if has_word(header, "fn") || header.contains('|') {
                    return false;
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether a name says it is about waiting.
fn names_a_wait(name: &str) -> bool {
    let name = name.to_lowercase();
    if name == "park_timeout" {
        // A pause that a wake ends early, as `sleep` is a pause.
        return false;
    }
    ["wait", "until", "timeout", "deadline", "guard", "patience"]
        .iter()
        .any(|word| name.contains(word))
}

/// Whether the duration at `at` is how long something is waited for.
fn is_wait(text: &str, code: &[bool], at: usize) -> bool {
    let start = statement_start(text, code, at);
    let statement = code_between(text, code, start, at);
    let before = statement.trim_end();
    // `Instant::now() + Duration::from_secs(10)`: a deadline.
    if let Some(sum) = before.strip_suffix('+')
        && sum.trim_end().ends_with("Instant::now()")
    {
        return true;
    }
    let calls = enclosing_calls(text, code, at);
    // `while … started.elapsed() < Duration::from_secs(30)`, and the same asserted or
    // matched in a loop's body: how long the loop waits. Any other comparison
    // (`p.position() > Duration::from_millis(1400)` in a predicate) is no wait.
    if let Some(left) = ["<=", ">=", "==", "!=", "<", ">"]
        .iter()
        .find_map(|operator| before.strip_suffix(operator))
    {
        return left.trim_end().ends_with("elapsed()")
            && !before.ends_with(">=")
            && !before.ends_with('>')
            && (statement.trim_start().starts_with("while ") || in_a_loop(text, code, at));
    }
    // `rx.recv_timeout(Duration::from_secs(2))`, `index.wait_ready(Some(…))`.
    if calls
        .iter()
        .find(|name| !matches!(name.as_str(), "Some" | "Ok" | "Err"))
        .is_some_and(|name| names_a_wait(name))
    {
        return true;
    }
    // `save_timeout: Duration::from_millis(300)`, a field of options given to the code.
    if let Some(field) = before.strip_suffix(':')
        && !field.ends_with(':')
    {
        let name = &field[field.trim_end_matches(is_ident).len()..];
        if names_a_wait(name) {
            return true;
        }
    }
    // `const WAIT: Duration = …`, `let deadline = …`.
    let words: Vec<&str> = statement
        .split(|c: char| !is_ident(c))
        .filter(|word| !word.is_empty())
        .collect();
    // The name after the statement's first `const`, `static` or `let`: attributes and
    // `pub(crate)` can come before it.
    let binding = words
        .iter()
        .position(|word| matches!(*word, "const" | "static" | "let"))
        .and_then(|at| match &words[at + 1..] {
            ["mut", name, ..] | [name, ..] => Some(*name),
            [] => None,
        });
    binding.is_some_and(names_a_wait) && before.contains('=')
}

/// Whether a comment above the statement `at` is in (or in it, up to `at`'s line) says
/// the wait is kept.
fn kept(text: &str, code: &[bool], at: usize) -> bool {
    let start = statement_start(text, code, at);
    let first = (start..at)
        .find(|&i| code[i] && !text.as_bytes()[i].is_ascii_whitespace())
        .unwrap_or(at);
    let lines: Vec<&str> = text.lines().collect();
    let mut from = text[..first].matches('\n').count();
    while from > 0 && lines[from - 1].trim_start().starts_with("//") {
        from -= 1;
    }
    let to = text[..at].matches('\n').count();
    lines[from..=to.min(lines.len() - 1)]
        .iter()
        .any(|line| line.to_lowercase().contains(KEPT))
}
