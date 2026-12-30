//! Typing and deletion commands.

use crate::brackets;
use crate::buffer::Applied;
use crate::chars::{CharClass, display_width, is_blank, leading_whitespace_len};
use crate::config::AutoPair;
use crate::history::EditKind;
use crate::indent::indent_string;
use crate::line_ending;
use crate::point::Bias;
use crate::rope_ext::RopeExt;
use crate::selection::Selection;
use crate::word;

use super::{Batch, Editor, Place};

impl Editor {
    /// Types `text` at every selection (VS Code `type`). A single typed
    /// character gets auto-closing, overtype of auto-inserted closers,
    /// auto-surround of selections and auto-outdent of closing brackets; a
    /// lone `"\n"` behaves like [`Editor::newline`]; longer text (IME commit)
    /// replaces each selection.
    pub fn insert(&mut self, text: &str) -> Option<Applied> {
        let text = line_ending::normalize(text);
        if text.is_empty() {
            return None;
        }
        if text == "\n" {
            return self.newline();
        }
        let mut chars = text.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            return self.type_char(ch);
        }
        let kind = if text.chars().all(char::is_whitespace) {
            EditKind::TypingSpace
        } else {
            EditKind::Typing
        };
        self.replace_selections_with(&text, kind)
    }

    /// Replaces every selection with `text` (no auto-pairing); the carets end
    /// after the inserted text.
    pub fn replace_selections_with(&mut self, text: &str, kind: EditKind) -> Option<Applied> {
        let text = line_ending::normalize(text);
        let mut batch = Batch::default();
        for sel in self.selections.iter() {
            let e = batch.push_edit(sel.range(), text.as_ref());
            batch.places.push(Place::Caret {
                edit: e,
                offset: text.len(),
            });
        }
        self.finish(batch, kind)
    }

    fn type_char(&mut self, ch: char) -> Option<Applied> {
        let kind = if ch.is_whitespace() {
            EditKind::TypingSpace
        } else {
            EditKind::Typing
        };
        let batch = self.type_char_batch(ch, true);
        let ordered = batch
            .edits
            .windows(2)
            .all(|w| w[0].range.end <= w[1].range.start);
        let batch = if ordered {
            batch
        } else {
            // Auto-outdent of several carets on one line can overlap; fall
            // back to plain typing.
            self.type_char_batch(ch, false)
        };
        let consumed: Vec<usize> = batch
            .places
            .iter()
            .filter_map(|p| match p {
                Place::Mapped(s, _) => Some(s.head),
                _ => None,
            })
            .collect();
        // Overtyped closers are no longer tracked.
        self.autoclosed
            .retain(|p| !consumed.contains(&(p.close + ch.len_utf8())));
        self.finish(batch, kind)
    }

    fn type_char_batch(&self, ch: char, smart: bool) -> Batch {
        let rope = self.buffer.text();
        let cfg = &self.config;
        let s = ch.to_string();
        let sels = &self.selections;
        // VS Code decides surround / overtype / auto-close for all cursors
        // at once: if one cursor does not qualify, none gets the behavior.
        let open_pair = cfg.pair_for_open(ch);
        let surround =
            smart && cfg.auto_surround && open_pair.is_some() && sels.iter().all(|s| !s.is_empty());
        let overtype = smart
            && cfg.auto_closing_overtype
            && cfg.pair_for_close(ch).is_some()
            && sels.iter().all(|s| {
                s.is_empty()
                    && rope.char_at(s.head) == Some(ch)
                    && self.autoclosed.iter().any(|p| p.close == s.head)
            });
        let auto_close = smart
            && open_pair.is_some_and(|pair| {
                cfg.auto_close_enabled(pair)
                    && sels
                        .iter()
                        .all(|s| s.is_empty() && self.should_auto_close(s.head, s.head, pair))
            });
        let mut batch = Batch::default();
        for sel in sels.iter() {
            let (start, end) = (sel.start(), sel.end());
            if smart {
                // Auto-surround.
                if surround && let Some(pair) = open_pair {
                    let open = batch.push_edit(start..start, pair.open.to_string());
                    let close = batch.push_edit(end..end, pair.close.to_string());
                    let inner_start = (open, pair.open.len_utf8());
                    let inner_end = (close, 0);
                    batch.places.push(if sel.is_reversed() {
                        Place::Span {
                            anchor: inner_end,
                            head: inner_start,
                        }
                    } else {
                        Place::Span {
                            anchor: inner_start,
                            head: inner_end,
                        }
                    });
                    continue;
                }
                // Overtype an auto-inserted closer.
                if overtype {
                    batch.places.push(Place::Mapped(
                        Selection::cursor(start + ch.len_utf8()),
                        Bias::Left,
                    ));
                    continue;
                }
                // Auto-close.
                if auto_close && let Some(pair) = open_pair {
                    let text = format!("{}{}", pair.open, pair.close);
                    let e = batch.push_edit(start..end, text);
                    let open_len = pair.open.len_utf8();
                    batch.places.push(Place::Caret {
                        edit: e,
                        offset: open_len,
                    });
                    batch.pairs.push((e, 0, open_len));
                    continue;
                }
                // Auto-outdent a closing bracket typed as the first
                // character of a line.
                if cfg.auto_indent
                    && sel.is_empty()
                    && let Some(pair) = cfg
                        .brackets
                        .iter()
                        .copied()
                        .find(|p| p.close == ch && !p.is_symmetric())
                    && let Some((range, indent)) = self.outdent_for_closer(start, pair)
                {
                    let text = format!("{indent}{ch}");
                    let len = text.len();
                    let e = batch.push_edit(range, text);
                    batch.places.push(Place::Caret {
                        edit: e,
                        offset: len,
                    });
                    continue;
                }
            }
            let e = batch.push_edit(start..end, s.as_str());
            batch.places.push(Place::Caret {
                edit: e,
                offset: s.len(),
            });
        }
        batch
    }

    /// VS Code's auto-close conditions: the character after the selection is
    /// whitespace, end of text or listed in `auto_close_before`; for quotes
    /// the character before must not be a word character or the same quote.
    fn should_auto_close(&self, start: usize, end: usize, pair: AutoPair) -> bool {
        let rope = self.buffer.text();
        let after_ok = match rope.char_at(end) {
            None => true,
            Some(c) => c.is_whitespace() || self.config.auto_close_before.contains(c),
        };
        if !after_ok {
            return false;
        }
        // Quotes: not after a word character or the same quote.
        !(pair.is_symmetric()
            && rope
                .char_before(start)
                .is_some_and(|b| b == pair.open || self.words.class(b) == CharClass::Regular))
    }

    /// For a closer typed at `pos` after only whitespace on its line: the
    /// range to replace and the indentation of the matching opener's line.
    fn outdent_for_closer(
        &self,
        pos: usize,
        pair: AutoPair,
    ) -> Option<(std::ops::Range<usize>, String)> {
        let rope = self.buffer.text();
        let row = rope.row_of(pos);
        let line_start = rope.line_start(row);
        let before = rope.text_in(line_start..pos);
        if before.is_empty() || !is_blank(&before) {
            return None;
        }
        let open = brackets::scan_backward(rope, line_start, pair, self.config.bracket_scan_limit)?;
        let open_line = rope.line_text(rope.row_of(open));
        let indent = open_line[..leading_whitespace_len(&open_line)].to_string();
        (indent != before).then_some((line_start..pos, indent))
    }

    /// Enter (VS Code `type` with `\n`): keeps the indentation, adds a level
    /// after an opening bracket and splits `{|}` onto three lines; clears
    /// whitespace-only lines it leaves behind.
    pub fn newline(&mut self) -> Option<Applied> {
        let batch = self.newline_batch(true);
        let ordered = batch
            .edits
            .windows(2)
            .all(|w| w[0].range.end <= w[1].range.start);
        let batch = if ordered {
            batch
        } else {
            // Several carets on one line: whitespace trimming would overlap.
            self.newline_batch(false)
        };
        self.finish(batch, EditKind::Other)
    }

    fn newline_batch(&self, smart: bool) -> Batch {
        let rope = self.buffer.text();
        let unit = self.config.indent_unit();
        let mut batch = Batch::default();
        for sel in self.selections.iter() {
            let (start, end) = (sel.start(), sel.end());
            let row = rope.row_of(start);
            let line_start = rope.line_start(row);
            let line = rope.line_text(row);
            let ws_len = leading_whitespace_len(&line);
            let col = start - line_start;
            let indent = &line[..ws_len.min(col)];
            let mut replace_start = start;
            let mut replace_end = end;
            if sel.is_empty() && ws_len == line.len() {
                // Leave no trailing whitespace on the line we break.
                replace_start = line_start;
            }
            let mut text = format!("\n{indent}");
            let mut caret = text.len();
            let mut bracket = false;
            if self.config.auto_indent {
                let before_trimmed = line[..col.min(line.len())].trim_end_matches([' ', '\t']);
                let last = before_trimmed.chars().next_back();
                let end_row = rope.row_of(end);
                let end_line_end = rope.line_end(end_row);
                let after = rope.text_in(end..end_line_end);
                let after_trimmed = after.trim_start_matches([' ', '\t']);
                let next = after_trimmed.chars().next();
                if let Some(pair) = last.and_then(|c| {
                    self.config
                        .brackets
                        .iter()
                        .copied()
                        .find(|p| p.open == c && !p.is_symmetric())
                }) {
                    bracket = true;
                    // Drop blanks between the opener and the caret.
                    if sel.is_empty() && before_trimmed.len() >= indent.len() {
                        replace_start = line_start + before_trimmed.len();
                    }
                    let inner = format!("{indent}{unit}");
                    if next == Some(pair.close) {
                        text = format!("\n{inner}\n{indent}");
                        caret = 1 + inner.len();
                        // Swallow the blanks between caret and closer.
                        replace_end = end + (after.len() - after_trimmed.len());
                    } else {
                        text = format!("\n{inner}");
                        caret = text.len();
                    }
                }
            }
            if self.config.auto_indent && !bracket {
                let before = &line[..col.min(line.len())];
                let after = rope.text_in(end..rope.line_end(rope.row_of(end)));
                if let Some((rule_text, rule_caret)) =
                    enter_rule(&self.config.enter_rules, before, &after, indent, &unit)
                {
                    text = rule_text;
                    caret = rule_caret;
                }
            }
            if !smart {
                replace_start = start;
                replace_end = end;
            }
            let e = batch.push_edit(replace_start..replace_end, text);
            batch.places.push(Place::Caret {
                edit: e,
                offset: caret,
            });
        }
        batch
    }

    /// Inserts an empty line below each caret's line and moves there
    /// (VS Code `editor.action.insertLineAfter`, ⌘↩).
    pub fn insert_line_below(&mut self) -> Option<Applied> {
        let rope = self.buffer.text();
        let mut batch = Batch::default();
        let mut last_row = None;
        for sel in self.selections.iter() {
            let row = rope.row_of(sel.head);
            if last_row == Some(row) {
                // One new line per row; this selection joins the previous.
                let e = batch.edits.len() - 1;
                let len = batch.edits[e].text.len();
                batch.places.push(Place::Caret {
                    edit: e,
                    offset: len,
                });
                continue;
            }
            last_row = Some(row);
            let line = rope.line_text(row);
            let indent = &line[..leading_whitespace_len(&line)];
            let end = rope.line_end(row);
            let text = format!("\n{indent}");
            let len = text.len();
            let e = batch.push_edit(end..end, text);
            batch.places.push(Place::Caret {
                edit: e,
                offset: len,
            });
        }
        self.finish(batch, EditKind::Other)
    }

    /// Inserts an empty line above each caret's line and moves there
    /// (VS Code `editor.action.insertLineBefore`, ⌘⇧↩).
    pub fn insert_line_above(&mut self) -> Option<Applied> {
        let rope = self.buffer.text();
        let mut batch = Batch::default();
        let mut last_row = None;
        for sel in self.selections.iter() {
            let row = rope.row_of(sel.head);
            if last_row == Some(row) {
                let e = batch.edits.len() - 1;
                let len = batch.edits[e].text.len() - 1;
                batch.places.push(Place::Caret {
                    edit: e,
                    offset: len,
                });
                continue;
            }
            last_row = Some(row);
            let line = rope.line_text(row);
            let indent = &line[..leading_whitespace_len(&line)];
            let start = rope.line_start(row);
            let text = format!("{indent}\n");
            let len = indent.len();
            let e = batch.push_edit(start..start, text);
            batch.places.push(Place::Caret {
                edit: e,
                offset: len,
            });
        }
        self.finish(batch, EditKind::Other)
    }

    /// Backspace (VS Code `deleteLeft`): deletes selections, or the grapheme
    /// before each caret; removes an auto-inserted pair around the caret;
    /// in leading spaces deletes back to the previous tab stop.
    pub fn backspace(&mut self) -> Option<Applied> {
        let rope = self.buffer.text();
        let tab = self.tab_size();
        let mut ranges = Vec::with_capacity(self.selections.len());
        for sel in self.selections.iter() {
            if !sel.is_empty() {
                ranges.push(sel.range());
                continue;
            }
            let head = sel.head;
            if head == 0 {
                ranges.push(0..0);
                continue;
            }
            if self.config.auto_closing_delete
                && let Some(p) = self
                    .autoclosed
                    .iter()
                    .find(|p| p.close == head && rope.next_grapheme_boundary(p.open) == head)
            {
                let close_end = rope.next_grapheme_boundary(p.close);
                ranges.push(p.open..close_end);
                continue;
            }
            let row = rope.row_of(head);
            let line_start = rope.line_start(row);
            if self.config.use_tab_stops && head > line_start && rope.char_before(head) == Some(' ')
            {
                let before = rope.text_in(line_start..head);
                if is_blank(&before) {
                    let col = display_width(&before, tab);
                    let target = (col - 1) / tab * tab;
                    let spaces = before.bytes().rev().take_while(|&b| b == b' ').count();
                    let n = (col - target).min(spaces).max(1);
                    ranges.push(head - n..head);
                    continue;
                }
            }
            ranges.push(rope.prev_grapheme_boundary(head)..head);
        }
        self.delete_ranges(ranges, EditKind::DeletingLeft)
    }

    /// Delete (VS Code `deleteRight`): deletes selections or the grapheme
    /// after each caret.
    pub fn delete(&mut self) -> Option<Applied> {
        let rope = self.buffer.text();
        let ranges = self
            .selections
            .iter()
            .map(|sel| {
                if sel.is_empty() {
                    sel.head..rope.next_grapheme_boundary(sel.head)
                } else {
                    sel.range()
                }
            })
            .collect();
        self.delete_ranges(ranges, EditKind::DeletingRight)
    }

    /// ⌥⌫ (VS Code `deleteWordLeft`).
    pub fn delete_word_left(&mut self) -> Option<Applied> {
        let rope = self.buffer.text();
        let ranges = self
            .selections
            .iter()
            .map(|sel| {
                if sel.is_empty() {
                    word::delete_word_left_range(rope, &self.words, sel.head)
                } else {
                    sel.range()
                }
            })
            .collect();
        self.delete_ranges(ranges, EditKind::DeletingLeft)
    }

    /// ⌥⌦ (VS Code `deleteWordRight`).
    pub fn delete_word_right(&mut self) -> Option<Applied> {
        let rope = self.buffer.text();
        let ranges = self
            .selections
            .iter()
            .map(|sel| {
                if sel.is_empty() {
                    word::delete_word_right_range(rope, &self.words, sel.head)
                } else {
                    sel.range()
                }
            })
            .collect();
        self.delete_ranges(ranges, EditKind::DeletingRight)
    }

    /// ⌘⌫ (VS Code `deleteAllLeft`): deletes to the line start; at the line
    /// start joins with the previous line.
    pub fn delete_to_line_start(&mut self) -> Option<Applied> {
        let rope = self.buffer.text();
        let ranges = self
            .selections
            .iter()
            .map(|sel| {
                if !sel.is_empty() {
                    return sel.range();
                }
                let start = rope.line_start(rope.row_of(sel.head));
                if sel.head == start {
                    start.saturating_sub(1)..start
                } else {
                    start..sel.head
                }
            })
            .collect();
        self.delete_ranges(ranges, EditKind::Other)
    }

    /// ⌃K (VS Code `deleteAllRight`): deletes to the line end; at the line
    /// end joins with the next line.
    pub fn delete_to_line_end(&mut self) -> Option<Applied> {
        let rope = self.buffer.text();
        let len = rope.len();
        let ranges = self
            .selections
            .iter()
            .map(|sel| {
                if !sel.is_empty() {
                    return sel.range();
                }
                let end = rope.line_end(rope.row_of(sel.head));
                if sel.head == end {
                    end..(end + 1).min(len)
                } else {
                    sel.head..end
                }
            })
            .collect();
        self.delete_ranges(ranges, EditKind::Other)
    }

    /// Tab (VS Code `tab`): indents the lines of multi-line or whole-line
    /// selections, otherwise inserts a tab or spaces to the next tab stop.
    pub fn tab(&mut self) -> Option<Applied> {
        let rope = self.buffer.text();
        let indent_lines = self.selections.iter().any(|sel| {
            if sel.is_empty() {
                return false;
            }
            let (a, b) = (rope.row_of(sel.start()), rope.row_of(sel.end()));
            a != b || (sel.start() == rope.line_start(a) && sel.end() == rope.line_end(a))
        });
        if indent_lines {
            return self.indent_lines();
        }
        let tab = self.tab_size();
        let mut batch = Batch::default();
        for sel in self.selections.iter() {
            let text = if self.config.insert_spaces {
                let col = rope.display_column(sel.start(), tab);
                " ".repeat(tab - col % tab)
            } else {
                "\t".to_string()
            };
            let len = text.len();
            let e = batch.push_edit(sel.range(), text);
            batch.places.push(Place::Caret {
                edit: e,
                offset: len,
            });
        }
        self.finish(batch, EditKind::TypingSpace)
    }

    /// Shift+Tab (VS Code `outdent`).
    pub fn shift_tab(&mut self) -> Option<Applied> {
        self.outdent_lines()
    }

    /// ⌘] (VS Code `editor.action.indentLines`): one level more on every
    /// touched line (snapped to tab stops; empty lines are skipped unless
    /// they are all there is).
    pub fn indent_lines(&mut self) -> Option<Applied> {
        self.shift_lines(false)
    }

    /// ⌘[ (VS Code `editor.action.outdentLines`).
    pub fn outdent_lines(&mut self) -> Option<Applied> {
        self.shift_lines(true)
    }

    fn shift_lines(&mut self, outdent: bool) -> Option<Applied> {
        let rope = self.buffer.text();
        let tab = self.tab_size();
        let mut rows: Vec<usize> = Vec::new();
        for (a, b, _) in super::row_blocks(rope, &self.selections, false) {
            rows.extend(a..=b);
        }
        let all_empty = rows.iter().all(|&r| rope.line_len(r) == 0);
        let mut batch = Batch::default();
        for row in rows {
            let line = rope.line_text(row);
            if line.is_empty() && !all_empty {
                continue;
            }
            let ws_len = leading_whitespace_len(&line);
            let ws = &line[..ws_len];
            let width = display_width(ws, tab);
            let new_width = if outdent {
                if width == 0 {
                    continue;
                }
                if width.is_multiple_of(tab) {
                    width - tab
                } else {
                    width / tab * tab
                }
            } else {
                (width / tab + 1) * tab
            };
            let new_ws = indent_string(new_width, tab, self.config.insert_spaces);
            let common = ws
                .bytes()
                .zip(new_ws.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            let start = rope.line_start(row);
            batch.push_edit(start + common..start + ws_len, &new_ws[common..]);
        }
        self.place_mapped(&mut batch);
        self.finish(batch, EditKind::Other)
    }

    /// Maps every selection through the batch's edits: non-empty selections
    /// grow over text inserted at their edges, carets move with the text.
    fn place_mapped(&self, batch: &mut Batch) {
        for sel in self.selections.iter() {
            if sel.is_empty() {
                batch.places.push(Place::Mapped(*sel, Bias::Right));
            } else {
                batch.places.push(Place::Fixed(Selection::default()));
            }
        }
        // Non-empty selections need the change set: resolve them here.
        let changes = crate::change::ChangeSet::from_sorted(batch.edits.clone());
        for (place, sel) in batch.places.iter_mut().zip(self.selections.iter()) {
            if !sel.is_empty() {
                let start = changes.map_offset(sel.start(), Bias::Left);
                let end = changes.map_offset(sel.end(), Bias::Right).max(start);
                *place = Place::Fixed(sel.with_range(start..end));
            }
        }
    }

    /// ⌘/ (VS Code `editor.action.commentLine`): toggles `token` (e.g. `//`)
    /// on the lines of each selection block. Adds `token` plus a space at
    /// the block's smallest indentation unless every non-blank line is
    /// already commented, in which case the token (and one space) is
    /// removed.
    pub fn toggle_line_comment(&mut self, token: &str) -> Option<Applied> {
        self.line_comment(token, CommentMode::Toggle)
    }

    /// ⌘K ⌘C (VS Code `editor.action.addCommentLine`): comments every line of each
    /// selection block, even lines that are commented already.
    pub fn add_line_comment(&mut self, token: &str) -> Option<Applied> {
        self.line_comment(token, CommentMode::Add)
    }

    /// ⌘K ⌘U (VS Code `editor.action.removeCommentLine`): removes `token` (and one
    /// space) from the commented lines of each selection block.
    pub fn remove_line_comment(&mut self, token: &str) -> Option<Applied> {
        self.line_comment(token, CommentMode::Remove)
    }

    fn line_comment(&mut self, token: &str, mode: CommentMode) -> Option<Applied> {
        let token = token.trim_end();
        if token.is_empty() {
            return None;
        }
        let rope = self.buffer.text();
        let tab = self.tab_size();
        let mut batch = Batch::default();
        for (a, b, _) in super::row_blocks(rope, &self.selections, false) {
            let lines: Vec<(usize, String)> = (a..=b)
                .map(|r| (r, rope.line_text(r).into_owned()))
                .collect();
            let non_blank: Vec<&(usize, String)> =
                lines.iter().filter(|(_, l)| !is_blank(l)).collect();
            let candidates: Vec<&(usize, String)> = if non_blank.is_empty() {
                lines.iter().collect()
            } else {
                non_blank
            };
            let is_commented = |l: &str| l[leading_whitespace_len(l)..].starts_with(token);
            let remove = match mode {
                CommentMode::Toggle => {
                    !candidates.is_empty() && candidates.iter().all(|(_, l)| is_commented(l))
                }
                CommentMode::Add => false,
                CommentMode::Remove => true,
            };
            if remove {
                for (row, line) in candidates.iter().filter(|(_, l)| is_commented(l)) {
                    let ws = leading_whitespace_len(line);
                    let mut end = ws + token.len();
                    if line[end..].starts_with(' ') {
                        end += 1;
                    }
                    let start = rope.line_start(*row);
                    batch.push_edit(start + ws..start + end, "");
                }
            } else {
                let min_width = candidates
                    .iter()
                    .map(|(_, l)| display_width(&l[..leading_whitespace_len(l)], tab))
                    .min()
                    .unwrap_or(0);
                for (row, line) in &candidates {
                    let at = crate::chars::byte_index_for_display_column(line, min_width, tab)
                        .min(leading_whitespace_len(line));
                    let start = rope.line_start(*row);
                    batch.push_edit(start + at..start + at, format!("{token} "));
                }
            }
        }
        self.place_mapped(&mut batch);
        self.finish(batch, EditKind::Other)
    }
}

/// What [`Editor::line_comment`] does to a block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CommentMode {
    Toggle,
    Add,
    Remove,
}

/// The code part of a line: everything before a line comment that is not inside a
/// string literal (a simple quote scan; good enough for a trailing `:` check).
fn code_part<'a>(line: &'a str, comment: Option<&str>) -> &'a str {
    let Some(comment) = comment.filter(|c| !c.is_empty()) else {
        return line;
    };
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, ch) in line.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' || ch == '`' {
            quote = Some(ch);
        } else if line[i..].starts_with(comment) {
            return &line[..i];
        }
    }
    line
}

fn has_word(text: &str, word: &str) -> Option<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut from = 0;
    while let Some(found) = text[from..].find(word) {
        let at = from + found;
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        if !before.is_some_and(is_word) && !after.is_some_and(is_word) {
            return Some(at);
        }
        from = at + word.len();
    }
    None
}

/// The text Enter inserts (and the caret offset in it) under a language's
/// [`EnterRules`](crate::EnterRules), or `None` to keep the plain indentation.
/// `before` / `after` are the caret line's text around the caret, `indent` its
/// leading whitespace (up to the caret), `unit` one indentation level.
pub(crate) fn enter_rule(
    rules: &crate::EnterRules,
    before: &str,
    after: &str,
    indent: &str,
    unit: &str,
) -> Option<(String, usize)> {
    let trimmed = before.trim_start();
    let after_trimmed = after.trim_start();
    // `/** …` opening a doc comment: ` * ` on the new line, and ` */` below when the
    // comment closes right after the caret.
    if rules.doc_block_comments {
        if trimmed.starts_with("/**") && !trimmed.starts_with("/**/") && !trimmed.contains("*/") {
            let text = format!("\n{indent} * ");
            let caret = text.len();
            if after_trimmed.starts_with("*/") {
                return Some((format!("{text}\n{indent} "), caret));
            }
            return Some((text, caret));
        }
        // ` * text` inside the comment: continue with `* `.
        if trimmed.starts_with('*') && !trimmed.starts_with("*/") && before.starts_with(indent) {
            let star_indent = &before[..before.len() - trimmed.len()];
            if !star_indent.is_empty() {
                let text = format!("\n{star_indent}* ");
                let caret = text.len();
                return Some((text, caret));
            }
        }
        // ` */` closing it: back to the opener's column.
        if trimmed.trim_end() == "*/" && indent.ends_with(' ') {
            let text = format!("\n{}", &indent[..indent.len() - 1]);
            let caret = text.len();
            return Some((text, caret));
        }
    }
    for prefix in &rules.continued_line_comments {
        if trimmed.starts_with(prefix.as_str()) {
            let text = format!("\n{indent}{prefix} ");
            let caret = text.len();
            return Some((text, caret));
        }
    }
    let code = code_part(trimmed, rules.line_comment.as_deref()).trim_end();
    if rules.indent_after_colon && code.ends_with(':') {
        let text = format!("\n{indent}{unit}");
        let caret = text.len();
        return Some((text, caret));
    }
    if let Some(at) = rules
        .block_openers
        .iter()
        .filter_map(|w| has_word(code, w))
        .max()
        && !rules
            .block_closers
            .iter()
            .any(|w| has_word(&code[at..], w).is_some())
    {
        let text = format!("\n{indent}{unit}");
        let caret = text.len();
        return Some((text, caret));
    }
    let first_word = code
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .next()
        .unwrap_or("");
    if !first_word.is_empty() && rules.outdent_after.iter().any(|w| w == first_word) {
        let outdented = indent.strip_suffix(unit).unwrap_or_else(|| {
            indent
                .trim_end_matches(' ')
                .strip_suffix('\t')
                .unwrap_or("")
        });
        let text = format!("\n{outdented}");
        let caret = text.len();
        return Some((text, caret));
    }
    None
}

#[cfg(test)]
mod enter_rule_tests {
    use super::enter_rule;
    use crate::EnterRules;

    #[test]
    fn enter_follows_the_languages_rules() {
        let words = |list: &[&str]| list.iter().map(|word| word.to_string()).collect();
        let python = EnterRules {
            indent_after_colon: true,
            outdent_after: words(&["return", "pass", "break", "continue", "raise"]),
            line_comment: Some("#".into()),
            ..EnterRules::default()
        };
        let c = EnterRules {
            doc_block_comments: true,
            continued_line_comments: words(&["///", "//!"]),
            line_comment: Some("//".into()),
            ..EnterRules::default()
        };
        let lua = EnterRules {
            block_openers: words(&["then", "do", "function", "else", "repeat"]),
            block_closers: words(&["end", "until"]),
            line_comment: Some("--".into()),
            ..EnterRules::default()
        };
        // The rules, the line before the caret and after it, what Enter puts in and where the
        // caret is then; nothing: the language has no rule for it.
        for (rules, before, after, want) in [
            (&python, "def f():", "", Some("\n    ˇ")),
            (&python, "    if x:  # why", "", Some("\n        ˇ")),
            (&python, "    s = 'a:'", "", None),
            (&python, "        return 1", "", Some("\n    ˇ")),
            (&python, "    passive = 1", "", None),
            (&python, "x = {'a': 1}", "", None),
            (&c, "/**", "", Some("\n * ˇ")),
            (&c, "  /**", " */", Some("\n   * ˇ\n   ")),
            (&c, " * text", "", Some("\n * ˇ")),
            (&c, "    /// docs", "", Some("\n    /// ˇ")),
            (&c, "//! crate", "", Some("\n//! ˇ")),
            (&c, "// plain", "", None),
            (&c, "/* not doc */", "", None),
            (&lua, "if x then", "", Some("\n    ˇ")),
            (&lua, "local f = function(a)", "", Some("\n    ˇ")),
            (&lua, "if x then return end", "", None),
            (&lua, "x = 1 -- then", "", None),
        ] {
            let indent = &before[..before.len() - before.trim_start().len()];
            let put = enter_rule(rules, before, after, indent, "    ").map(|(mut text, caret)| {
                text.insert(caret, 'ˇ');
                text
            });
            assert_eq!(put.as_deref(), want, "{before:?}");
        }
    }
}
