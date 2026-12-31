//! Search in what chats say: a chat's text as search reads it (the person's messages and the
//! agent's replies, not its steps), a query found in it as typed, in any case, and the text Glint
//! keeps of each chat in its data folder, so that a search after a restart reads again only the
//! chats that changed.
//!
//! - [`Part`]: one message or reply, as shown: a reply's Markdown marks are not in it
//!   ([`plain`]), a code block's text is.
//! - [`thread_parts`], [`transcript_text`]: the parts of a conversation, and of a Claude Code
//!   transcript read as Past Chats reads it back.
//! - [`Query`]: what is searched for. A space in it matches any run of spaces and line
//!   breaks; a match never runs from one part into the next.
//! - [`Snippet`]: the line a list shows under a chat found by its text.
//! - [`Index`]: the kept text of many chats (`<data dir>/chat-search/`), each with the size
//!   and time of the file it was read from, searched in memory.
//!
//! The setting `glint.agent.searchChatText` belongs to the app: with it off, nothing here is
//! called but [`forget_all`].

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glint_platform::crash;
use markdown::mdast;
use serde_json::{Value, json};

use crate::agent::Agent;
use crate::children::letters;
use crate::history::{self, SessionSummary};
use crate::thread::{EntryKind, Thread};

/// The folder of the data folder that kept text is in.
pub const KEPT_FOLDER: &str = "chat-search";

/// Who said a part of a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Who {
    /// What the person typed.
    Person,
    /// The agent's reply.
    Agent,
}

/// One message or reply of a chat, as it is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub who: Who,
    pub text: String,
}

impl Part {
    pub fn person(text: impl Into<String>) -> Self {
        Self {
            who: Who::Person,
            text: text.into(),
        }
    }

    pub fn agent(text: impl Into<String>) -> Self {
        Self {
            who: Who::Agent,
            text: text.into(),
        }
    }
}

/// The parts of a conversation search reads: what the person typed and the agent's
/// replies, in order, a reply as the text it shows ([`plain`]). The agent's steps (tool
/// calls, their output, its thinking), notes and the line under a turn are not in it, nor
/// are a subagent's replies, which are inside its step.
pub fn thread_parts(thread: &Thread) -> Vec<Part> {
    thread
        .entries()
        .iter()
        .filter_map(|entry| match &entry.kind {
            // What another chat wrote, without what Glint put around it, as the chat shows it; what
            // came of chats this one started is a card, not words.
            EntryKind::User { text, .. } if !text.trim().is_empty() => {
                letters::said(text).map(|said| Part::person(said.into_owned()))
            }
            EntryKind::Text { text, .. } => {
                let shown = plain(text);
                (!shown.trim().is_empty()).then(|| Part::agent(shown))
            }
            _ => None,
        })
        .collect()
}

/// A Claude Code transcript's parts, read as Past Chats reads a chat back (the pictures of
/// its messages are left where they are).
pub fn transcript_text(path: &Path) -> std::io::Result<Vec<Part>> {
    Ok(thread_parts(&history::read(path, false)?))
}

/// What search keeps of the Claude Code chat `summary` names, read from its transcript as it
/// was when `source` was taken: its parts, and its title as Past Chats shows it (its last
/// name, else its first prompt). A transcript with no message of the person's (a subagent's,
/// an empty session) is no chat the lists show: it is kept with nothing to find, so it is not
/// read again until it changes.
pub fn read_transcript(
    summary: &SessionSummary,
    source: Option<Source>,
) -> std::io::Result<Record> {
    let Some(title) = history::title(&summary.path) else {
        let mut record = Record::of(summary, source, Vec::new());
        record.title = String::new();
        return Ok(record);
    };
    let parts = transcript_text(&summary.path)?;
    let mut record = Record::of(summary, source, parts);
    record.title = title;
    Ok(record)
}

/// What search keeps of a chat on another machine, read from Glint's own record of it as it was
/// when `source` was taken: the machine need not be there.
pub fn read_kept(
    summary: &SessionSummary,
    source: Option<Source>,
) -> Result<Record, crate::remote_chat::RecordError> {
    let parts = match crate::remote_chat::Record::of(&summary.path) {
        Some(record) => thread_parts(record.load()?.thread()),
        None => Vec::new(),
    };
    Ok(Record::of(summary, source, parts))
}

/// The text Markdown shows: its marks left out, a code block's text kept, one line between
/// blocks, a table's cells a space apart. A link shows its text, not its address; a picture
/// its description; raw HTML the text it shows, as the chat draws it (see [`html_text`]).
pub fn plain(markdown: &str) -> String {
    // The parser panics on some texts (wooorm/markdown-rs#275): those are searched as they are.
    let parsed = crash::catching(|| markdown::to_mdast(markdown, &markdown::ParseOptions::gfm()));
    let Some(Ok(root)) = parsed else {
        return markdown.to_string();
    };
    let mut blocks = Vec::new();
    blocks_of(&root, &mut blocks);
    blocks.join("\n")
}

/// The text of each block in `node`, in order.
fn blocks_of(node: &mdast::Node, out: &mut Vec<String>) {
    use mdast::Node;
    match node {
        Node::Root(_)
        | Node::Blockquote(_)
        | Node::List(_)
        | Node::ListItem(_)
        | Node::FootnoteDefinition(_)
        | Node::MdxJsxFlowElement(_) => {
            for child in node.children().into_iter().flatten() {
                blocks_of(child, out);
            }
        }
        Node::Code(code) => out.push(code.value.clone()),
        Node::Math(math) => out.push(math.value.clone()),
        Node::Table(table) => {
            for row in &table.children {
                let cells: Vec<String> = row
                    .children()
                    .into_iter()
                    .flatten()
                    .map(|cell| {
                        let mut text = String::new();
                        inline_of(cell, &mut text);
                        text
                    })
                    .collect();
                out.push(cells.join(" "));
            }
        }
        Node::ThematicBreak(_)
        | Node::Definition(_)
        | Node::Yaml(_)
        | Node::Toml(_)
        | Node::MdxjsEsm(_)
        | Node::MdxFlowExpression(_) => {}
        // A paragraph, a heading, and whatever else holds text.
        other => {
            let mut text = String::new();
            inline_of(other, &mut text);
            out.push(text);
        }
    }
}

/// The text of `node`'s words, its marks left out.
fn inline_of(node: &mdast::Node, out: &mut String) {
    use mdast::Node;
    match node {
        Node::Text(text) => out.push_str(&text.value),
        Node::InlineCode(code) => out.push_str(&code.value),
        Node::InlineMath(math) => out.push_str(&math.value),
        Node::Html(html) => out.push_str(&html_text(&html.value)),
        Node::Code(code) => out.push_str(&code.value),
        Node::Break(_) => out.push('\n'),
        Node::Image(image) => out.push_str(&image.alt),
        Node::ImageReference(image) => out.push_str(&image.alt),
        other => {
            for child in other.children().into_iter().flatten() {
                inline_of(child, out);
            }
        }
    }
}

/// The elements a chat draws as blocks of their own: the text before and after one is on
/// another line.
const HTML_BLOCKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "br",
    "dd",
    "details",
    "dialog",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

/// The text raw HTML in a reply shows, as the chat draws it: tags and comments left out, the
/// words of an element kept (`Press <kbd>Ctrl</kbd>` shows "Press Ctrl"), a line break for
/// `<br>` and around a block (a paragraph, a list item, a table's cell), character
/// references read. CommonMark hands a paragraph's inline tags over one by one, so a tag
/// alone (`<kbd>`) shows nothing; so does a word that reads as a tag (`Vec<String>` outside
/// code shows "Vec").
fn html_text(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        text.push_str(&html_unescape(&rest[..at]));
        let tag = &rest[at..];
        if let Some(comment) = tag.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let opens = tag[1..]
            .chars()
            .next()
            .is_some_and(|next| next.is_ascii_alphabetic() || matches!(next, '/' | '!' | '?'));
        if !opens {
            // A "<" that starts no tag is text.
            text.push('<');
            rest = &tag[1..];
            continue;
        }
        // The tag ends at the first ">" outside a quoted attribute.
        let mut quote = None;
        let end = tag.char_indices().skip(1).find_map(|(at, c)| {
            match (quote, c) {
                (None, '"' | '\'') => quote = Some(c),
                (Some(open), _) if open == c => quote = None,
                (None, '>') => return Some(at),
                _ => {}
            }
            None
        });
        let Some(end) = end else {
            // Never closed: the rest is inside the tag.
            return text;
        };
        let name: String = tag[1..end]
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        if HTML_BLOCKS.contains(&name.as_str()) && !text.ends_with('\n') {
            text.push('\n');
        }
        rest = &tag[end + 1..];
    }
    text.push_str(&html_unescape(rest));
    text
}

/// `text` with its character references read: the common named ones (`&amp;`, `&lt;`,
/// `&gt;`, `&quot;`, `&apos;`, `&nbsp;`) and numeric ones; any other stays as written.
fn html_unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let reference = &rest[at..];
        let read = reference.find(';').and_then(|end| {
            let name = &reference[1..end];
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, end + 1))
        });
        match read {
            Some((c, len)) => {
                out.push(c);
                rest = &reference[len..];
            }
            None => {
                out.push('&');
                rest = &reference[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `text` in one case, each character as long as it was, so an offset in one is an offset
/// in the other: a character whose small letter is longer or shorter (a dotted capital I)
/// stays as it is, and only matches itself.
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut folded = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            folded.push(c.to_ascii_lowercase());
            continue;
        }
        let mut lower = c.to_lowercase();
        match (lower.next(), lower.next()) {
            (Some(small), None) if small.len_utf8() == c.len_utf8() => folded.push(small),
            _ => folded.push(c),
        }
    }
    folded
}

/// How long the run of blanks and line breaks `text` starts with is, in bytes.
fn blank_run(text: &str) -> usize {
    text.len() - text.trim_start_matches(char::is_whitespace).len()
}

/// What is searched for: the words of the query in one case ([`fold`]), and whether a run
/// of blanks comes before the first or after the last.
#[derive(Clone, Debug)]
pub struct Query {
    words: Vec<String>,
    blank_before: bool,
    blank_after: bool,
    /// Finds the first word.
    first: memchr::memmem::Finder<'static>,
}

impl Query {
    /// The query `text`; `None` when it has nothing but blanks.
    pub fn new(text: &str) -> Option<Self> {
        let folded = fold(text);
        let words: Vec<String> = folded.split_whitespace().map(str::to_string).collect();
        let first = memchr::memmem::Finder::new(words.first()?.as_bytes()).into_owned();
        Some(Self {
            blank_before: folded.starts_with(char::is_whitespace),
            blank_after: folded.ends_with(char::is_whitespace),
            first,
            words,
        })
    }

    /// Whether it is a single character, which the lists find by titles only.
    pub fn is_one_character(&self) -> bool {
        self.words.len() == 1 && self.words[0].chars().count() == 1
    }

    /// The places `text` says the query, in order, at most `limit`.
    pub fn find(&self, text: &str, limit: usize) -> Vec<Range<usize>> {
        self.find_folded(&fold(text), limit)
    }

    /// [`Self::find`] in text already in [`fold`]'s case.
    pub fn find_folded(&self, folded: &str, limit: usize) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        // Where the next match may start: after the last one, which they never overlap.
        let mut from = 0;
        while found.len() < limit && from < folded.len() {
            let Some(at) = self.first.find(&folded.as_bytes()[from..]) else {
                break;
            };
            // The first word starts a character: UTF-8 never matches from inside one.
            let at = from + at;
            match self.match_at(folded, at, from) {
                Some(range) => {
                    from = range.end;
                    found.push(range);
                }
                None => from = at + folded[at..].chars().next().map_or(1, char::len_utf8),
            }
        }
        found
    }

    /// The match whose first word is at `at` in `folded`, its blanks before it starting no
    /// sooner than `floor`.
    fn match_at(&self, folded: &str, at: usize, floor: usize) -> Option<Range<usize>> {
        let mut start = at;
        if self.blank_before {
            start = floor
                + folded[floor..at]
                    .trim_end_matches(char::is_whitespace)
                    .len();
            if start == at {
                return None;
            }
        }
        let mut end = at + self.words[0].len();
        for word in &self.words[1..] {
            let next = end + blank_run(&folded[end..]);
            if next == end || !folded[next..].starts_with(word.as_str()) {
                return None;
            }
            end = next + word.len();
        }
        if self.blank_after {
            let next = end + blank_run(&folded[end..]);
            if next == end {
                return None;
            }
            end = next;
        }
        Some(start..end)
    }

    /// The first place among `parts` (each in [`fold`]'s case) that says the query: the
    /// part, and the range in it.
    pub fn first_in(&self, parts: &[impl AsRef<str>]) -> Option<(usize, Range<usize>)> {
        parts.iter().enumerate().find_map(|(index, part)| {
            self.find_folded(part.as_ref(), 1)
                .into_iter()
                .next()
                .map(|range| (index, range))
        })
    }
}

/// The line a list shows under a chat found by its text: words around the place, with
/// that place's range in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    pub text: String,
    pub matched: Range<usize>,
}

/// The words around `matched` in `text`: some before it, cut at a word with "…" when there
/// are more, the rest after it, cut the same way; each run of blanks and line breaks one
/// space.
pub fn snippet(text: &str, matched: Range<usize>) -> Snippet {
    let (before, cut_before) = words_before(&text[..matched.start], SNIPPET_BEFORE);
    let found = squeezed(&text[matched.clone()]);
    let (after, cut_after) = words_after(&text[matched.end..], SNIPPET_AFTER);
    let mut line = String::with_capacity(before.len() + found.len() + after.len() + 6);
    if cut_before {
        line.push('…');
    }
    line.push_str(&before);
    let start = line.len();
    line.push_str(&found);
    let end = line.len();
    line.push_str(&after);
    if cut_after {
        line.push('…');
    }
    Snippet {
        text: line,
        matched: start..end,
    }
}

/// How many characters of the words before a place a snippet shows, at most, and of those
/// after it: enough for the widest row, which cuts the rest with "…" as it draws.
const SNIPPET_BEFORE: usize = 40;
const SNIPPET_AFTER: usize = 80;

/// `text` with each run of blanks and line breaks one space.
fn squeezed(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = false;
    for c in text.chars() {
        if c.is_whitespace() {
            if !blank {
                out.push(' ');
            }
            blank = true;
        } else {
            out.push(c);
            blank = false;
        }
    }
    out
}

/// The last words of `text`, [`squeezed`], at most `max` characters, from a word's start:
/// and whether any were left out.
fn words_before(text: &str, max: usize) -> (String, bool) {
    let text = squeezed(text);
    let text = text.trim_start();
    let count = text.chars().count();
    if count <= max {
        return (text.to_string(), false);
    }
    let from = text.char_indices().nth(count - max).map_or(0, |(at, _)| at);
    let tail = &text[from..];
    let tail = match text[..from].ends_with(' ') {
        true => tail,
        // Cut in a word: from the next one.
        false => tail.find(' ').map_or(tail, |space| &tail[space + 1..]),
    };
    (tail.to_string(), true)
}

/// The first words of `text`, [`squeezed`], at most `max` characters, to a word's end: and
/// whether any were left out.
fn words_after(text: &str, max: usize) -> (String, bool) {
    let text = squeezed(text);
    let text = text.trim_end();
    if text.chars().count() <= max {
        return (text.to_string(), false);
    }
    let to = text
        .char_indices()
        .nth(max)
        .map_or(text.len(), |(at, _)| at);
    let head = &text[..to];
    let head = match text[to..].starts_with(' ') {
        true => head,
        // Cut in a word: to the one before.
        false => match head.rfind(' ') {
            Some(space) if space > 0 => &head[..space],
            _ => head,
        },
    };
    (head.trim_end().to_string(), true)
}

/// The size and time of the file a chat's text was read from: when either changes, the
/// chat is read again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub size: u64,
    pub modified: SystemTime,
}

impl Source {
    /// The file at `path` as it is now; `None` when it cannot be read.
    pub fn of(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        Some(Self {
            size: metadata.len(),
            modified: metadata.modified().ok()?,
        })
    }
}

/// What Glint keeps of a chat for search.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// The agent ([`Agent::as_str`]) and its session.
    pub agent: String,
    pub session: String,
    pub title: String,
    /// The folder the chat worked in, and its worktree's branch.
    pub folder: PathBuf,
    pub branch: Option<String>,
    /// When the chat last changed: found chats are listed newest first.
    pub modified: SystemTime,
    /// The file the text was read from (Claude Code, Codex); `None` for text Glint showed
    /// (an ACP agent's).
    pub source: Option<Source>,
    pub parts: Vec<Part>,
}

impl Record {
    /// The record of `summary`'s chat, with `parts` read from `source`.
    pub fn of(summary: &SessionSummary, source: Option<Source>, parts: Vec<Part>) -> Self {
        Self {
            agent: summary.agent.as_str().to_string(),
            session: summary.id.clone(),
            title: summary.title.clone(),
            folder: summary.folder.clone(),
            branch: summary.branch.clone(),
            modified: summary.modified,
            source,
            parts,
        }
    }
}

/// A chat in the index: its record, and its parts in [`fold`]'s case.
#[derive(Debug)]
pub struct Indexed {
    pub record: Record,
    folded: Vec<String>,
}

impl Indexed {
    /// `record`, ready to be searched.
    pub fn of(record: Record) -> Self {
        let folded = record.parts.iter().map(|part| fold(&part.text)).collect();
        Self { record, folded }
    }

    /// The first place the chat says `query`: the part, and the range in it.
    pub fn first(&self, query: &Query) -> Option<(usize, Range<usize>)> {
        query.first_in(&self.folded)
    }
}

/// A chat found by its text.
#[derive(Clone, Debug)]
pub struct Hit {
    pub chat: Arc<Indexed>,
    /// The part the first place is in, and its range there.
    pub part: usize,
    pub range: Range<usize>,
    pub snippet: Snippet,
}

/// The kept text of many chats: in a folder (`<data dir>/chat-search/`), a file a chat, and
/// in memory to be searched.
#[derive(Debug, Default)]
pub struct Index {
    /// The folder it keeps chats in (`None`: in memory only).
    dir: Option<PathBuf>,
    chats: HashMap<(String, String), Arc<Indexed>>,
}

impl Index {
    /// The index kept in `dir`, with every chat kept there.
    pub fn open(dir: &Path) -> Self {
        let mut chats = HashMap::new();
        let files = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .flat_map(|agent| {
                std::fs::read_dir(agent.path())
                    .into_iter()
                    .flatten()
                    .flatten()
            });
        for file in files {
            let path = file.path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let record = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|value| from_json(&value));
            if let Some(record) = record {
                let key = (record.agent.clone(), record.session.clone());
                chats.insert(key, Arc::new(Indexed::of(record)));
            }
        }
        Self {
            dir: Some(dir.to_path_buf()),
            chats,
        }
    }

    /// An index that keeps chats in memory only, writing nothing: where no folder is named
    /// for it (tests, screenshots).
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// How many chats it holds.
    pub fn len(&self) -> usize {
        self.chats.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chats.is_empty()
    }

    /// The chat `session` of `agent`, if it is kept.
    pub fn get(&self, agent: &str, session: &str) -> Option<Arc<Indexed>> {
        self.chats
            .get(&(agent.to_string(), session.to_string()))
            .cloned()
    }

    /// Whether the chat `summary` names must be read (again): it is not kept, or the file it
    /// was read from has changed since.
    pub fn needs_reading(&self, summary: &SessionSummary, source: Option<Source>) -> bool {
        self.get(summary.agent.as_str(), &summary.id)
            .is_none_or(|kept| kept.record.source != source)
    }

    /// Keeps `record`, in memory and in the folder.
    pub fn keep(&mut self, record: Record) -> std::io::Result<()> {
        if let Some(dir) = &self.dir {
            Self::write(dir, &record)?;
        }
        self.hold(Indexed::of(record));
        Ok(())
    }

    /// Writes `record` into the folder `dir` as [`Index::keep`] keeps it, with no index at
    /// hand: an app writes the chats it reads while its index is searched, and then
    /// [`Index::hold`]s them.
    pub fn write(dir: &Path, record: &Record) -> std::io::Result<()> {
        let file = record_file(dir, &record.agent, &record.session);
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // Written whole, then put in place: a record cut short by a crash is never read.
        let mut written = file.clone().into_os_string();
        written.push(".tmp");
        let written = PathBuf::from(written);
        std::fs::write(&written, to_json(record).to_string())?;
        std::fs::rename(&written, &file)
    }

    /// Holds `chat` in memory, in place of what it held of the same chat: one written into
    /// the folder already ([`Index::write`]).
    pub fn hold(&mut self, chat: Indexed) {
        let key = (chat.record.agent.clone(), chat.record.session.clone());
        self.chats.insert(key, Arc::new(chat));
    }

    /// Forgets the chat `session` of `agent`: it went to the Trash or was archived.
    pub fn forget(&mut self, agent: &str, session: &str) {
        self.chats.remove(&(agent.to_string(), session.to_string()));
        if let Some(dir) = &self.dir
            && let Err(error) = std::fs::remove_file(record_file(dir, agent, session))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!(
                "could not remove {:?}: {error}",
                record_file(dir, agent, session)
            );
        }
    }

    /// The chats it holds.
    pub fn chats(&self) -> impl Iterator<Item = &Arc<Indexed>> {
        self.chats.values()
    }

    /// Of `chats` (an ACP agent's, as its agent lists them), how many of each agent Glint has
    /// no text of: never shown in Glint, they are searched by their titles only.
    pub fn by_title_only(&self, chats: &[SessionSummary]) -> Vec<(Agent, usize)> {
        let mut counts: Vec<(Agent, usize)> = Vec::new();
        for chat in chats {
            if !chat.agent.speaks_acp() || self.get(chat.agent.as_str(), &chat.id).is_some() {
                continue;
            }
            match counts.iter_mut().find(|(agent, _)| *agent == chat.agent) {
                Some((_, count)) => *count += 1,
                None => counts.push((chat.agent, 1)),
            }
        }
        counts
    }
}

/// Searches `chats` for `query`: each found, with its first place, in the order given.
pub fn search(chats: &[Arc<Indexed>], query: &Query) -> Vec<Hit> {
    chats
        .iter()
        .filter_map(|chat| {
            let (part, range) = chat.first(query)?;
            let snippet = snippet(&chat.record.parts[part].text, range.clone());
            Some(Hit {
                chat: chat.clone(),
                part,
                range,
                snippet,
            })
        })
        .collect()
}

/// Deletes what was kept in `dir`: the setting is off.
pub fn forget_all(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// The file a chat is kept in: `<dir>/<agent>/<session>.json`.
fn record_file(dir: &Path, agent: &str, session: &str) -> PathBuf {
    dir.join(file_name(agent))
        .join(format!("{}.json", file_name(session)))
}

/// `name` as a file's name on every system: as it is when it is small letters, digits, `-`,
/// `_` and `.` (no folder is case-sensitive everywhere), else those of its letters and
/// digits that fit, then a hash of all of it, so two names never share a file.
fn file_name(name: &str) -> String {
    let plain = !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'));
    if plain {
        return name.to_string();
    }
    // FNV-1a: the same name gives the same hash in every run, on every system.
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let shown: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(40)
        .collect::<String>()
        .to_ascii_lowercase();
    format!("{shown}-{hash:016x}")
}

/// What a record is kept as.
fn to_json(record: &Record) -> Value {
    json!({
        "version": 1,
        "agent": record.agent,
        "session": record.session,
        "title": record.title,
        "folder": record.folder.to_string_lossy(),
        "branch": record.branch,
        "modified": time_to_json(record.modified),
        "source": record.source.map(|source| json!({
            "size": source.size,
            "modified": time_to_json(source.modified),
        })),
        "parts": record.parts.iter().map(|part| json!({
            "who": match part.who {
                Who::Person => "person",
                Who::Agent => "agent",
            },
            "text": part.text,
        })).collect::<Vec<_>>(),
    })
}

/// A record as it was kept; `None` when it is not one.
fn from_json(value: &Value) -> Option<Record> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
    let source = match value.get("source") {
        Some(Value::Null) | None => None,
        Some(source) => Some(Source {
            size: source.get("size")?.as_u64()?,
            modified: time_from_json(source.get("modified")?)?,
        }),
    };
    let parts = value
        .get("parts")?
        .as_array()?
        .iter()
        .map(|part| {
            let who = match part.get("who")?.as_str()? {
                "person" => Who::Person,
                "agent" => Who::Agent,
                _ => return None,
            };
            Some(Part {
                who,
                text: part.get("text")?.as_str()?.to_string(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Record {
        agent: text("agent")?,
        session: text("session")?,
        title: text("title").unwrap_or_default(),
        folder: PathBuf::from(text("folder").unwrap_or_default()),
        branch: text("branch"),
        modified: time_from_json(value.get("modified")?)?,
        source,
        parts,
    })
}

/// A time as seconds and nanoseconds since 1970: exactly as a file's time was read.
fn time_to_json(time: SystemTime) -> Value {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    json!([since.as_secs(), since.subsec_nanos()])
}

fn time_from_json(value: &Value) -> Option<SystemTime> {
    let [seconds, nanos] = value.as_array()?.as_slice() else {
        return None;
    };
    let nanos = u32::try_from(nanos.as_u64()?).ok()?;
    Some(UNIX_EPOCH + Duration::new(seconds.as_u64()?, nanos))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = glint_platform::temp::run_dir(&format!("glint-search-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn texts(parts: &[Part]) -> Vec<(Who, &str)> {
        parts
            .iter()
            .map(|part| (part.who, part.text.as_str()))
            .collect()
    }

    /// A transcript with every kind of line Claude Code writes.
    const TRANSCRIPT: &str = r#"{"type":"file-history-snapshot","messageId":"x","snapshot":{}}
{"type":"user","isMeta":true,"message":{"role":"user","content":"<local-command-caveat>Caveat: secret meta</local-command-caveat>"},"uuid":"u0"}
{"type":"user","message":{"role":"user","content":"Add a dark mode toggle\nto the settings page"},"uuid":"u1","sessionId":"s","cwd":"/tmp"}
{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"thinking","thinking":"Pondering the hidden thought"},{"type":"text","text":"I'll add **a toggle** in `settings.rs`."},{"type":"tool_use","id":"t1","name":"Edit","input":{"file_path":"/p/settings.rs","old_string":"tool input words","new_string":"x"}}]},"uuid":"a1"}
{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t1","type":"tool_result","content":"tool output words"}]},"toolUseResult":{"stdout":"tool output words"},"uuid":"u2"}
{"type":"assistant","message":{"id":"m2","role":"assistant","content":[{"type":"text","text":"Done:\n\n```rust\nlet dark = true;\n```"}]},"uuid":"a2"}
{"type":"user","message":{"role":"user","content":"<command-name>/model</command-name>"},"uuid":"u3"}
{"type":"user","message":{"role":"user","content":"<local-command-stdout>Set model to opus</local-command-stdout>"},"uuid":"u4"}
{"type":"user","isSidechain":true,"message":{"role":"user","content":"a sidechain prompt"},"uuid":"u5"}
{"type":"user","isCompactSummary":true,"message":{"role":"user","content":"a compact summary"},"uuid":"u6"}
{"type":"assistant","isApiErrorMessage":true,"message":{"id":"m3","role":"assistant","content":[{"type":"text","text":"API Error: overloaded"}]},"uuid":"a3"}
{"type":"summary","summary":"A summary line","leafUuid":"a2"}
{"type":"custom-title","customTitle":"A custom title","sessionId":"s"}
{"type":"user","message":{"role":"user","content":"Thanks!"},"uuid":"u7"}
"#;

    /// A Claude Code transcript's text for search is what the person typed and the agent's text, in
    /// order; tool calls, tool results, thinking, meta lines, summaries and `custom-title` lines
    /// are not in it.
    #[test]
    fn a_transcripts_text_is_its_messages_and_replies() {
        let dir = dir("transcript");
        let path = dir.join("s.jsonl");
        std::fs::write(&path, TRANSCRIPT).unwrap();
        let parts = transcript_text(&path).unwrap();
        assert_eq!(
            texts(&parts),
            [
                (Who::Person, "Add a dark mode toggle\nto the settings page"),
                (Who::Agent, "I'll add a toggle in settings.rs."),
                (Who::Agent, "Done:\nlet dark = true;"),
                (Who::Person, "Thanks!"),
            ]
        );
        let all: String = parts.iter().map(|part| part.text.as_str()).collect();
        for left_out in [
            "hidden thought",
            "tool input",
            "tool output",
            "secret meta",
            "/model",
            "Set model",
            "sidechain",
            "compact summary",
            "API Error",
            "A summary line",
            "A custom title",
        ] {
            assert!(!all.contains(left_out), "{left_out:?} is not searched");
        }
        // Reading for search writes no pictures out, and leaves the transcript as it was.
        assert_eq!(std::fs::read_to_string(&path).unwrap(), TRANSCRIPT);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A query is found as typed in any case (Latin and Cyrillic), a space matching any run of
    /// spaces and line breaks, a reply's Markdown marks left out; a match never runs from one
    /// message into the next.
    #[test]
    fn a_query_is_found_as_typed() {
        let found = |query: &str, text: &str| {
            let query = Query::new(query).expect("a query");
            query
                .find(text, usize::MAX)
                .into_iter()
                .map(|range| text[range].to_string())
                .collect::<Vec<_>>()
        };
        // Any case, Latin and Cyrillic, and the ranges are the text's own.
        assert_eq!(found("dark", "Dark mode, DARK theme"), ["Dark", "DARK"]);
        assert_eq!(
            found("ТЁМНАЯ", "Тёмная тема и тёмная"),
            ["Тёмная", "тёмная"]
        );
        assert_eq!(found("тема", "ТЕМА"), ["ТЕМА"]);
        // A space matches any run of spaces and line breaks, and only that.
        assert_eq!(found("dark mode", "dark\n  mode"), ["dark\n  mode"]);
        assert_eq!(found("dark  mode", "dark mode"), ["dark mode"]);
        assert!(found("dark mode", "darkmode").is_empty());
        assert!(found("dark mode", "dark-mode").is_empty());
        // As typed: words in their order, not each anywhere.
        assert!(found("mode dark", "dark mode").is_empty());
        // Nothing but blanks is no query.
        assert!(Query::new("   ").is_none());
        // A reply's Markdown marks are not part of its text; a code block's text is.
        let reply = plain(
            "Use **dark** _mode_ in [the settings](https://x.test/dark-link):\n\n```\nlet theme = Theme::Dark;\n```",
        );
        assert_eq!(found("dark mode", &reply), ["dark mode"]);
        assert_eq!(found("theme::dark", &reply), ["Theme::Dark"]);
        assert!(
            found("dark-link", &reply).is_empty(),
            "a link's address is not shown"
        );
        assert!(found("**", &reply).is_empty());
        // A match never runs from one part into the next.
        let parts = [fold("the dark"), fold("mode is on")];
        let query = Query::new("dark mode").unwrap();
        assert_eq!(query.first_in(&parts), None);
        let query = Query::new("MODE IS").unwrap();
        assert_eq!(query.first_in(&parts), Some((1, 0..7)));
    }

    /// Raw HTML in a reply is the text the chat shows of it (glint-tools checks the same samples
    /// against the chat's own drawing): tags and comments left out, the words inside kept, a line
    /// between blocks, character references read; a "<" that starts no tag stays.
    #[test]
    fn a_reply_is_searched_as_the_text_it_shows() {
        // The parser panics on this one, and it is searched as it is.
        let unread = "Title\n===\n---\nMore\n===\n\n**words**";
        for (written, shown) in [
            ("Press <kbd>Ctrl</kbd> to save.", "Press Ctrl to save."),
            ("Seen <!-- unseen --> here", "Seen  here"),
            ("Line one<br>line two", "Line one\nline two"),
            ("<p>Fish &amp; chips</p>", "\nFish & chips\n"),
            (
                r#"Use <a href="https://example.com/?a>b">the docs</a>."#,
                "Use the docs.",
            ),
            ("If a < b, <i>swap</i> them", "If a < b, swap them"),
            ("A `Vec<String>` in code", "A Vec<String> in code"),
            (unread, unread),
        ] {
            assert_eq!(plain(written), shown);
        }
        for (html, shown) in [
            (
                "one &#x41;&#66; &copy; &bogus two",
                "one AB &copy; &bogus two",
            ),
            ("<td>one</td><td>two", "\none\ntwo"),
            ("cut <b class=\"x", "cut "),
        ] {
            assert_eq!(html_text(html), shown);
        }
    }

    /// The line around a match: the first place, words before it cut at a word with "…", the
    /// match's range in the line given.
    #[test]
    fn the_line_around_the_first_place() {
        let text = "We looked at the scroll first, then the gutter, then the minimap, and \
                    at last found that the caret jumps when the line wraps\nat the end of a long \
                    line that goes on and on past what any row could ever show in a list of chats.";
        let query = Query::new("caret JUMPS").unwrap();
        let found = query.find(text, 1).remove(0);
        let line = snippet(text, found);
        assert_eq!(&line.text[line.matched.clone()], "caret jumps");
        assert!(line.text.starts_with('…'), "cut before: {:?}", line.text);
        assert!(line.text.ends_with('…'), "cut after: {:?}", line.text);
        // Cut at a word: the words before are whole.
        let before = &line.text['…'.len_utf8()..line.matched.start];
        assert!(text.contains(before.trim_end()), "{before:?}");
        assert!(
            text.contains(&format!(" {}", before.trim())),
            "starts at a word: {before:?}"
        );
        assert!(before.chars().count() <= 48, "a few words: {before:?}");
        // The line break after it is a space.
        assert!(line.text.contains("wraps at the end"), "{:?}", line.text);
        // A short text is shown whole, with nothing cut.
        let short = "Fix the caret";
        let line = snippet(short, 8..13);
        assert_eq!(
            line,
            Snippet {
                text: "Fix the caret".into(),
                matched: 8..13
            }
        );
    }

    fn transcript(dir: &Path, id: &str, typed: &str, reply: &str) -> SessionSummary {
        let path = dir.join(format!("{id}.jsonl"));
        let user = json!({"type":"user","message":{"role":"user","content":typed},"uuid":"u1"});
        let assistant = json!({"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":reply}]},"uuid":"a1"});
        std::fs::write(&path, format!("{user}\n{assistant}\n")).unwrap();
        SessionSummary {
            id: id.into(),
            title: String::new(),
            modified: Source::of(&path).unwrap().modified,
            path,
            agent: Agent::Claude,
            folder: dir.to_path_buf(),
            branch: None,
            profile: None,
            machine: None,
        }
    }

    /// What reading a chat for search does: reads its transcript and keeps it.
    fn read_into(index: &mut Index, summary: &SessionSummary) {
        let source = Source::of(&summary.path);
        let parts = transcript_text(&summary.path).unwrap();
        index
            .keep(Record::of(summary, source, parts))
            .expect("kept");
    }

    /// Kept text is read again only when its file's size or time changed; it survives a new index
    /// over the same folder (a restart).
    #[test]
    fn kept_text_is_read_again_only_when_it_changed() {
        let root = dir("kept");
        let projects = root.join("projects");
        let kept = root.join("data").join(KEPT_FOLDER);
        let chats = projects.join("chats");
        std::fs::create_dir_all(&chats).unwrap();
        let one = transcript(&chats, "one", "Fix the caret", "The caret is fixed.");
        let two = transcript(&chats, "two", "Zoom the viewer", "It zooms now.");
        let mut index = Index::open(&kept);
        let reads = |index: &Index| {
            [&one, &two]
                .into_iter()
                .filter(|summary| index.needs_reading(summary, Source::of(&summary.path)))
                .map(|summary| summary.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(reads(&index), ["one", "two"], "nothing kept yet");
        read_into(&mut index, &one);
        read_into(&mut index, &two);
        assert_eq!(reads(&index), Vec::<String>::new(), "both kept as they are");
        // One grows: only it is read again.
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&two.path)
            .unwrap();
        std::io::Write::write_all(
            &mut file,
            b"{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"And the minimap\"},\"uuid\":\"u9\"}\n",
        )
        .unwrap();
        drop(file);
        assert_eq!(reads(&index), ["two"]);
        // Only its time changes: read again too.
        let earlier = Source::of(&one.path).unwrap().modified - Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&one.path)
            .unwrap()
            .set_modified(earlier)
            .unwrap();
        assert_eq!(reads(&index), ["one", "two"]);
        read_into(&mut index, &one);
        read_into(&mut index, &two);
        // A restart: a new index over the same folder knows both, as they are now.
        let again = Index::open(&kept);
        assert_eq!(again.len(), 2);
        assert_eq!(reads(&again), Vec::<String>::new());
        let found = search(
            &again.chats().cloned().collect::<Vec<_>>(),
            &Query::new("minimap").unwrap(),
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].chat.record.session, "two");
        assert_eq!(found[0].chat.record.folder, chats);
        std::fs::remove_dir_all(&root).ok();
    }

    /// An ACP chat's text is kept as Glint showed it, with no file to read again; an ACP chat never
    /// shown is counted as searched by title.
    #[test]
    fn an_acp_chats_text_is_kept_as_shown() {
        let root = dir("acp");
        let kept = root.join(KEPT_FOLDER);
        let folder = root.join("project");
        let summary = |id: &str, agent: Agent| SessionSummary {
            id: id.into(),
            title: format!("Chat {id}"),
            modified: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
            path: PathBuf::new(),
            agent,
            folder: folder.clone(),
            branch: None,
            profile: None,
            machine: None,
        };
        let added = Agent::added("gemini", "Gemini");
        let mut index = Index::open(&kept);
        let shown = summary("c1", Agent::Cursor);
        index
            .keep(Record::of(
                &shown,
                None,
                vec![
                    Part::person("Rename the module"),
                    Part::agent("The module is renamed."),
                ],
            ))
            .unwrap();
        // Kept as shown: found, after a restart too, and current without a file.
        let again = Index::open(&kept);
        let found = search(
            &again.chats().cloned().collect::<Vec<_>>(),
            &Query::new("module is RENAMED").unwrap(),
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].chat.record.agent, "cursor");
        assert_eq!(found[0].chat.record.title, "Chat c1");
        assert!(!again.needs_reading(&shown, None));
        // Chats Glint never showed are searched by their titles only, counted per agent.
        let listed = [
            shown,
            summary("c2", Agent::Cursor),
            summary("c3", Agent::Cursor),
            summary("g1", added),
        ];
        assert_eq!(
            again.by_title_only(&listed),
            [(Agent::Cursor, 2), (added, 1)]
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// The text of a chat moved to the Trash or archived leaves the disk with it. With the setting
    /// off all of it does, and nothing beside it.
    #[test]
    fn kept_text_goes_with_the_setting_and_the_chat() {
        let root = dir("forget");
        let kept = root.join("data").join(KEPT_FOLDER);
        let mut index = Index::open(&kept);
        for id in ["one", "two"] {
            read_into(
                &mut index,
                &transcript(&root, id, "Fix the caret", "Fixed."),
            );
        }
        index.forget("claude", "one");
        for index in [&index, &Index::open(&kept)] {
            assert!(index.get("claude", "one").is_none());
            assert!(index.get("claude", "two").is_some());
        }
        // Turned off twice: nothing kept is no failure.
        for _ in 0..2 {
            forget_all(&kept).unwrap();
            assert!(!kept.exists());
        }
        assert!(root.join("data").is_dir(), "only the kept text goes");
        assert!(Index::open(&kept).is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    /// A transcript read for search keeps the title Past Chats shows (its last name, else its
    /// first prompt); one with no message of the person's is kept with nothing to find.
    #[test]
    fn a_transcript_is_read_with_its_title() {
        let root = dir("titles");
        let named = root.join("named.jsonl");
        std::fs::write(&named, TRANSCRIPT).unwrap();
        let summary = |path: &Path, id: &str| SessionSummary {
            id: id.into(),
            title: String::new(),
            modified: Source::of(path).unwrap().modified,
            path: path.to_path_buf(),
            agent: Agent::Claude,
            folder: root.clone(),
            branch: None,
            profile: None,
            machine: None,
        };
        let source = Source::of(&named);
        let record = read_transcript(&summary(&named, "named"), source).unwrap();
        assert_eq!(record.title, "A custom title");
        assert_eq!(record.source, source);
        assert_eq!(record.parts.len(), 4);
        let first = transcript(&root, "first", "Fix the caret glide", "Fixed.");
        let record = read_transcript(&first, Source::of(&first.path)).unwrap();
        assert_eq!(record.title, "Fix the caret glide");
        // A subagent's transcript: no message of the person's.
        let side = root.join("side.jsonl");
        std::fs::write(
            &side,
            "{\"type\":\"assistant\",\"message\":{\"id\":\"m\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"a subagent's reply\"}]},\"uuid\":\"a\"}\n",
        )
        .unwrap();
        let record = read_transcript(&summary(&side, "side"), Source::of(&side)).unwrap();
        assert!(record.title.is_empty());
        assert!(
            record.parts.is_empty(),
            "nothing to find: {:?}",
            record.parts
        );
        std::fs::remove_dir_all(&root).ok();
    }
}
