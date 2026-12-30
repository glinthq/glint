//! File loading and saving: disk state, atomic writes, save-time transforms.
//!
//! Everything here is synchronous and UI-free so it can run on GPUI's background executor
//! (the [`crate::Document`] does that) or in tests.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use glint_platform::num::saturate;
use glint_syntax::{LanguageId, SyntaxTree};
use glint_text::{Buffer, BufferSnapshot, ChangeSet, Edit, Rope, RopeExt};

use crate::encoding::Encoding;

/// What the editor knows about the file on disk (to detect external changes).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiskState {
    /// Whether the file exists.
    pub exists: bool,
    /// Modification time.
    pub mtime: Option<SystemTime>,
    /// Size in bytes.
    pub size: u64,
    /// The file is not writable by us.
    pub readonly: bool,
}

impl DiskState {
    /// Reads the state of `path` (following symlinks). A missing file is
    /// `DiskState { exists: false, .. }`, not an error.
    pub fn of(path: &Path) -> io::Result<Self> {
        match fs::metadata(path) {
            Ok(meta) => Ok(Self {
                exists: true,
                mtime: meta.modified().ok(),
                size: meta.len(),
                readonly: meta.permissions().readonly(),
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Whether `other` describes different file contents than `self` (mtime, size or
    /// existence changed).
    pub fn differs_from(&self, other: &DiskState) -> bool {
        self.exists != other.exists || self.mtime != other.mtime || self.size != other.size
    }
}

/// Why a save did not write: the file changed on disk since the document last loaded or
/// saved it (another program, a git checkout, a formatter). Carried inside the
/// `io::Error` of [`crate::Document::save`]; check with [`is_save_conflict`] and write
/// anyway with [`crate::Document::save_overwriting`].
#[derive(Debug)]
pub struct SaveConflict;

impl std::fmt::Display for SaveConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the file on disk is newer than the editor's copy")
    }
}

impl std::error::Error for SaveConflict {}

impl SaveConflict {
    /// The conflict as an `io::Error`.
    pub fn error() -> io::Error {
        io::Error::other(SaveConflict)
    }
}

/// Whether a save failed because the file changed on disk (see [`SaveConflict`]).
pub fn is_save_conflict(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|e| e.is::<SaveConflict>())
}

/// Why a save did not write: the text has characters that the file's encoding has no bytes for.
/// Carried inside the `io::Error` of [`crate::Document::save`]; ask with [`unencodable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unencodable {
    /// The encoding the file is written in.
    pub encoding: Encoding,
    /// The first such character.
    pub first: char,
    /// How many there are.
    pub count: usize,
}

impl std::fmt::Display for Unencodable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let encoding = self.encoding.name();
        match self.count {
            1 => write!(f, "{encoding} has no character “{}”", self.first),
            count => write!(
                f,
                "{encoding} lacks {count} characters of the text, the first is “{}”",
                self.first
            ),
        }
    }
}

impl std::error::Error for Unencodable {}

/// What the encoding lacks, if that is why a save failed (see [`Unencodable`]).
pub fn unencodable(error: &io::Error) -> Option<Unencodable> {
    error.get_ref()?.downcast_ref::<Unencodable>().copied()
}

/// A file read from disk, ready to become a [`crate::Document`].
pub struct LoadedFile {
    /// The text (LF-normalized, BOM stripped, line ending and indentation detected).
    pub buffer: Buffer,
    /// Detected language.
    pub language: Option<LanguageId>,
    /// The parsed tree when the language is known and the file is below the syntax limit.
    pub syntax: Option<SyntaxTree>,
    /// Disk state at load time.
    pub disk: DiskState,
    /// The file was not valid text in its encoding and was decoded lossily (saving
    /// would change it).
    pub lossy: bool,
    /// The encoding it was read in: UTF-8 (the buffer says whether it has a
    /// byte-order mark), UTF-16 when it starts with that mark, or the one asked for.
    pub encoding: Encoding,
}

impl std::fmt::Debug for LoadedFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedFile")
            .field("len", &self.buffer.len())
            .field("language", &self.language)
            .field("syntax", &self.syntax.is_some())
            .field("disk", &self.disk)
            .field("lossy", &self.lossy)
            .finish()
    }
}

/// Files above this size are not opened in an editor tab unless asked explicitly
/// (VS Code's `files.maxMemoryForLargeFilesMB` guard): reading a multi-GB log or core
/// dump into memory could take the whole app (and its unsaved buffers) down.
pub const DEFAULT_MAX_FILE_SIZE: u64 = 64 * 1024 * 1024;

/// Bytes inspected for NUL characters to tell binary files from text.
const BINARY_SNIFF: usize = 8 * 1024;

/// What [`load_file`] refuses to open as text (inside the `io::Error`; see
/// [`load_refusal`]). [`LoadLimits::unlimited`] opens files that are too large or
/// binary anyway; a path that is not a regular file never opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadRefusal {
    /// A FIFO, socket, device or directory (reading it could block forever).
    NotAFile,
    /// Larger than the limit.
    TooLarge {
        /// File size in bytes.
        size: u64,
        /// The limit in bytes.
        limit: u64,
    },
    /// Looks binary (NUL bytes near the start).
    Binary,
}

impl std::fmt::Display for LoadRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadRefusal::NotAFile => f.write_str("not a regular file"),
            LoadRefusal::TooLarge { size, .. } => {
                write!(f, "the file is too large to open ({})", human_size(*size))
            }
            LoadRefusal::Binary => f.write_str("the file is binary"),
        }
    }
}

impl std::error::Error for LoadRefusal {}

/// The refusal inside a [`load_file`] error, if that is why it failed.
pub fn load_refusal(error: &io::Error) -> Option<&LoadRefusal> {
    error.get_ref()?.downcast_ref::<LoadRefusal>()
}

/// `1.2 GB`, `640 KB`.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024. && unit + 1 < UNITS.len() {
        value /= 1024.;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// What [`load_file_with`] agrees to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadLimits {
    /// Refuse files larger than this (`None`: any size).
    pub max_size: Option<u64>,
    /// Open files that look binary (decoded lossily, read-only).
    pub allow_binary: bool,
}

impl Default for LoadLimits {
    fn default() -> Self {
        Self {
            max_size: Some(DEFAULT_MAX_FILE_SIZE),
            allow_binary: false,
        }
    }
}

impl LoadLimits {
    /// Anything that is a regular file ("Open Anyway").
    pub fn unlimited() -> Self {
        Self {
            max_size: None,
            allow_binary: true,
        }
    }
}

/// Reads `path` into a buffer, detects its language and parses it when it is at most
/// `syntax_limit` bytes. Invalid UTF-8 is decoded lossily (`lossy = true`). Refuses
/// non-regular files, files above [`DEFAULT_MAX_FILE_SIZE`] and binary files (see
/// [`LoadRefusal`]).
pub fn load_file(path: &Path, syntax_limit: usize) -> io::Result<LoadedFile> {
    load_file_with(path, syntax_limit, LoadLimits::default())
}

/// [`load_file`] with explicit limits.
pub fn load_file_with(
    path: &Path,
    syntax_limit: usize,
    limits: LoadLimits,
) -> io::Result<LoadedFile> {
    load_file_as(path, syntax_limit, limits, None)
}

/// [`load_file_with`], reading the bytes as `encoding` ("Reopen with Encoding").
/// `None` reads UTF-8, or UTF-16 when the file starts with its byte-order mark.
pub fn load_file_as(
    path: &Path,
    syntax_limit: usize,
    limits: LoadLimits,
    encoding: Option<Encoding>,
) -> io::Result<LoadedFile> {
    // `metadata` follows symlinks: a link to a FIFO is refused too, before `open`
    // could block on it.
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            LoadRefusal::NotAFile,
        ));
    }
    if let Some(limit) = limits.max_size
        && meta.len() > limit
    {
        return Err(io::Error::other(LoadRefusal::TooLarge {
            size: meta.len(),
            limit,
        }));
    }
    let disk = DiskState::of(path)?;
    let mut file = File::open(path)?;
    let mut head = vec![0u8; BINARY_SNIFF];
    let mut filled = 0;
    while filled < head.len() {
        match file.read(&mut head[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    head.truncate(filled);
    // UTF-16 says so itself; any other encoding is the person's word.
    let encoding = encoding.or_else(|| Encoding::sniff(&head).filter(|found| !found.is_utf8()));
    if let Some(encoding) = encoding.filter(|encoding| !encoding.is_utf8()) {
        // Not UTF-8: all of the bytes, decoded at once (UTF-16 is full of the
        // NUL bytes that mark a binary file otherwise).
        let mut bytes = head;
        file.read_to_end(&mut bytes)?;
        let decoded = encoding.decode(&bytes);
        let buffer = Buffer::from_str(&decoded.text);
        let language = detect_language(path, buffer.text());
        let syntax = parse_if_allowed(language, buffer.text(), syntax_limit);
        return Ok(LoadedFile {
            buffer,
            language,
            syntax,
            disk,
            lossy: decoded.lossy,
            encoding,
        });
    }
    if !limits.allow_binary && looks_binary(&head) {
        return Err(io::Error::other(LoadRefusal::Binary));
    }
    let (buffer, lossy) = match Buffer::from_reader(io::Cursor::new(&head).chain(&mut file)) {
        Ok(buffer) => (buffer, false),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            // One read of the bytes, one lossy decode.
            let mut bytes = Vec::with_capacity(saturate::<usize>(meta.len()));
            File::open(path)?.read_to_end(&mut bytes)?;
            let text = match String::from_utf8(bytes) {
                Ok(text) => text,
                Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
            };
            (Buffer::from_str(&text), true)
        }
        Err(e) => return Err(e),
    };
    let language = detect_language(path, buffer.text());
    let syntax = parse_if_allowed(language, buffer.text(), syntax_limit);
    Ok(LoadedFile {
        buffer,
        language,
        syntax,
        disk,
        lossy,
        encoding: Encoding::UTF8,
    })
}

/// NUL bytes in valid-looking text are rare. (UTF-16 has them, and is told by its
/// byte-order mark before this is asked.)
fn looks_binary(head: &[u8]) -> bool {
    head.contains(&0)
}

/// Detects the language from the path and the first line (shebangs).
pub fn detect_language(path: &Path, text: &Rope) -> Option<LanguageId> {
    // Only the start of the first line matters (a minified file can be one huge line).
    let end = text.line_end(0).min(1024);
    let end = text.clip_offset(end, glint_text::Bias::Left);
    let first = text.text_in(0..end);
    glint_syntax::detect_with_content(path, &first)
}

/// Parses `text` when a language is known and it is at most `limit` bytes.
pub fn parse_if_allowed(
    language: Option<LanguageId>,
    text: &Rope,
    limit: usize,
) -> Option<SyntaxTree> {
    // Languages without a grammar (`.gitignore`, logs, CSV…) have nothing to parse.
    let language = language.filter(|l| l.has_grammar())?;
    if text.len() > limit {
        return None;
    }
    match SyntaxTree::parse(language, text) {
        Ok(tree) => Some(tree),
        Err(e) => {
            log::warn!("parsing {language} failed: {e:?}");
            None
        }
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The bytes of `snapshot` in `encoding`, with the mark the encoding writes; `None` for UTF-8,
/// which is written straight from the rope (the snapshot knows its line ending and byte-order
/// mark). A text the encoding cannot hold is an [`Unencodable`] error.
fn encoded(snapshot: &BufferSnapshot, encoding: Encoding) -> io::Result<Option<Vec<u8>>> {
    if encoding.is_utf8() {
        return Ok(None);
    }
    let encoded = encoding.encode(&snapshot.to_saved_string());
    match encoded.first_unmappable {
        Some(first) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            Unencodable {
                encoding,
                first,
                count: encoded.unmappable,
            },
        )),
        None => Ok(Some(encoded.bytes)),
    }
}

fn write_text<W: Write>(
    snapshot: &BufferSnapshot,
    encoded: Option<&[u8]>,
    mut writer: W,
) -> io::Result<()> {
    match encoded {
        Some(bytes) => writer.write_all(bytes),
        None => snapshot.write_to(writer),
    }
}

/// Writes `snapshot` (or the bytes it was `encoded` to) to `path` atomically: a temporary file in the same
/// directory is written, synced, given the original file's permissions and renamed over the
/// target. A symlink at `path` is kept (its target is replaced). Returns the new disk state.
fn write_atomic(
    path: &Path,
    snapshot: &BufferSnapshot,
    encoded: Option<&[u8]>,
) -> io::Result<DiskState> {
    let target = resolve_symlink(path);
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "untitled".into());
    let original = fs::metadata(&target).ok();
    let mut attempt = 0;
    let (temp_path, file) = loop {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!(".{name}.glint-{}-{n}.tmp", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempt < 16 => attempt += 1,
            Err(e) => return Err(e),
        }
    };
    let result = (|| {
        let mut writer = BufWriter::with_capacity(1 << 16, file);
        write_text(snapshot, encoded, &mut writer)?;
        let file = writer.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        drop(file);
        if let Some(meta) = &original {
            fs::set_permissions(&temp_path, meta.permissions())?;
        }
        fs::rename(&temp_path, &target)
    })();
    if let Err(e) = result {
        if let Err(error) = fs::remove_file(&temp_path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", temp_path);
        }
        return Err(e);
    }
    DiskState::of(path)
}

/// Writes `snapshot` to `path` non-atomically (fallback when the directory is not
/// writable but the file is).
fn write_in_place(
    path: &Path,
    snapshot: &BufferSnapshot,
    encoded: Option<&[u8]>,
) -> io::Result<DiskState> {
    let file = OpenOptions::new().write(true).truncate(true).open(path)?;
    let mut writer = BufWriter::with_capacity(1 << 16, file);
    write_text(snapshot, encoded, &mut writer)?;
    writer.flush()?;
    DiskState::of(path)
}

/// Saves `snapshot` in `encoding` atomically: a temporary file is renamed over `path`. Where
/// it cannot be created (a read-only folder, permission denied) the file is written in place.
/// A text with characters the encoding lacks is not written at all ([`Unencodable`]).
pub fn save_as(
    path: &Path,
    snapshot: &BufferSnapshot,
    encoding: Encoding,
) -> io::Result<DiskState> {
    // Before a file is touched: writing in place empties it first.
    let encoded = encoded(snapshot, encoding)?;
    let encoded = encoded.as_deref();
    match write_atomic(path, snapshot, encoded) {
        Ok(state) => Ok(state),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied && path.exists() => {
            log::info!("atomic save failed ({e}); writing in place");
            write_in_place(path, snapshot, encoded)
        }
        Err(e) => Err(e),
    }
}

fn resolve_symlink(path: &Path) -> PathBuf {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        }
        _ => path.to_path_buf(),
    }
}

/// Save-time text transforms (`files.trimTrailingWhitespace`, …).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SaveOptions {
    /// Remove spaces and tabs at the end of every line.
    pub trim_trailing_whitespace: bool,
    /// Make sure a non-empty file ends with a line break.
    pub insert_final_newline: bool,
    /// Remove empty lines after the last line with content (one line break stays).
    pub trim_final_newlines: bool,
}

impl SaveOptions {
    /// Whether any transform is enabled.
    pub fn any(&self) -> bool {
        self.trim_trailing_whitespace || self.insert_final_newline || self.trim_final_newlines
    }
}

/// The edits the save transforms make to `rope` (empty when nothing changes).
pub fn save_changes(rope: &Rope, options: &SaveOptions) -> ChangeSet {
    if !options.any() || rope.len() == 0 {
        return ChangeSet::new();
    }
    let len = rope.len();
    // The tail edit (final newlines) is decided first; trailing-whitespace edits must stay
    // before it.
    let mut tail: Option<Edit> = None;
    if options.trim_final_newlines {
        // End of the last content (skipping whitespace-only lines when trimming those).
        let mut content_end = len;
        let mut rev = rope.bytes_at(len);
        let mut newlines = 0usize;
        while let Some(b) = rev.prev() {
            let skip =
                b == b'\n' || (options.trim_trailing_whitespace && (b == b' ' || b == b'\t'));
            if !skip {
                break;
            }
            if b == b'\n' {
                newlines += 1;
            }
            content_end -= 1;
        }
        if newlines > 0 && content_end > 0 {
            let has_extra = len - content_end != 1;
            if has_extra {
                tail = Some(Edit::new(content_end..len, "\n"));
            }
        }
    }
    if tail.is_none() && options.insert_final_newline && rope.char_before(len) != Some('\n') {
        tail = Some(Edit::new(len..len, "\n"));
    }
    let limit = tail.as_ref().map_or(len, |e| e.range.start);
    let mut edits = Vec::new();
    if options.trim_trailing_whitespace {
        for row in 0..rope.line_count() {
            let range = rope.line_range(row);
            if range.start >= limit {
                break;
            }
            let end = range.end.min(limit);
            let mut start = end;
            let mut rev = rope.bytes_at(end);
            while start > range.start {
                match rev.prev() {
                    Some(b' ') | Some(b'\t') => start -= 1,
                    _ => break,
                }
            }
            if start < end {
                edits.push(Edit::new(start..end, ""));
            }
        }
    }
    edits.extend(tail);
    ChangeSet::from_vec(edits).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file is read in the encoding it says (a UTF-16 byte-order mark) or the
    /// one asked for, and written back in it byte for byte.
    #[test]
    fn files_in_other_encodings() {
        let dir = glint_platform::temp::run_dir("glint-io-encoding");
        fs::create_dir_all(&dir).unwrap();
        let limits = LoadLimits::default();

        // UTF-16 with its mark opens as text (it is full of NUL bytes).
        let utf16 = dir.join("utf16.txt");
        let bytes = Encoding::UTF16_LE.encode("Привет\r\nmir\r\n").bytes;
        fs::write(&utf16, &bytes).unwrap();
        let loaded = load_file(&utf16, usize::MAX).unwrap();
        assert_eq!(loaded.encoding, Encoding::UTF16_LE);
        assert!(!loaded.lossy);
        assert_eq!(loaded.buffer.text().to_string(), "Привет\nmir\n");
        assert_eq!(loaded.buffer.line_ending(), glint_text::LineEnding::CrLf);
        // Saved in it, the same bytes come back.
        save_as(&utf16, &loaded.buffer.snapshot(), loaded.encoding).unwrap();
        assert_eq!(fs::read(&utf16).unwrap(), bytes);

        // Windows-1251 is not UTF-8: lossy until it is read as what it is.
        let cyrillic = Encoding::from_id("windows1251").unwrap();
        let cp1251 = dir.join("cp1251.txt");
        let bytes = cyrillic.encode("Привет, мир\n").bytes;
        fs::write(&cp1251, &bytes).unwrap();
        let as_utf8 = load_file(&cp1251, usize::MAX).unwrap();
        assert!(as_utf8.lossy);
        assert_eq!(as_utf8.encoding, Encoding::UTF8);
        let read = load_file_as(&cp1251, usize::MAX, limits, Some(cyrillic)).unwrap();
        assert!(!read.lossy);
        assert_eq!(read.encoding, cyrillic);
        assert_eq!(read.buffer.text().to_string(), "Привет, мир\n");
        save_as(&cp1251, &read.buffer.snapshot(), cyrillic).unwrap();
        assert_eq!(fs::read(&cp1251).unwrap(), bytes);
        // The same text saved as UTF-8 is other bytes.
        save_as(&cp1251, &read.buffer.snapshot(), Encoding::UTF8).unwrap();
        assert_eq!(fs::read(&cp1251).unwrap(), "Привет, мир\n".as_bytes());

        // A UTF-8 file keeps its own path: the mark is the buffer's.
        let marked = dir.join("bom.txt");
        fs::write(&marked, b"\xEF\xBB\xBFhi\n").unwrap();
        let loaded = load_file(&marked, usize::MAX).unwrap();
        assert_eq!(loaded.encoding, Encoding::UTF8);
        assert!(loaded.buffer.has_bom());
        fs::remove_dir_all(&dir).ok();
    }

    /// `files.trimTrailingWhitespace`, `files.insertFinalNewline`, `files.trimFinalNewlines`.
    #[test]
    fn what_saving_changes_in_the_text() {
        let options =
            |trim_trailing_whitespace, insert_final_newline, trim_final_newlines| SaveOptions {
                trim_trailing_whitespace,
                insert_final_newline,
                trim_final_newlines,
            };
        let spaces = options(true, false, false);
        let insert = options(false, true, false);
        let trim = options(false, false, true);
        let all = options(true, true, true);
        for (options, text, saved) in [
            (spaces, "a  \n\tb\t\n  \nc ", "a\n\tb\n\nc"),
            (insert, "a", "a\n"),
            (insert, "a\n", "a\n"),
            (insert, "", ""),
            (trim, "a\n\n\n", "a\n"),
            (trim, "a\n", "a\n"),
            (trim, "a", "a"),
            (all, "x \n  \n\n", "x\n"),
            (all, "x \ny", "x\ny\n"),
        ] {
            let changes = save_changes(&Rope::from_str(text), &options);
            assert_eq!(changes.apply_to_string(text), saved, "{text:?} {options:?}");
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = glint_platform::temp::run_dir(&format!(
            "glint-editor-io-{tag}-{}",
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// The byte-order mark, the line endings, the mode and the link it was opened through stay as
    /// they were, and no file of the save's own is left behind.
    #[test]
    fn a_save_keeps_the_files_mark_line_ends_mode_and_link() {
        let dir = temp_dir("save");
        let real = dir.join("a.txt");
        fs::write(&real, "\u{feff}one\r\ntwo\r\n").expect("write");
        #[cfg(unix)]
        let path = {
            use std::os::unix::fs::{PermissionsExt, symlink};
            fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).expect("chmod");
            let link = dir.join("link.txt");
            symlink(&real, &link).expect("link");
            link
        };
        #[cfg(not(unix))]
        let path = real.clone();
        let files = || fs::read_dir(&dir).expect("dir").count();
        let before = files();
        let mut buffer = load_file(&path, 1 << 20).expect("load").buffer;
        buffer.edit(ChangeSet::insert(3, "!")).expect("valid edit");
        assert!(
            write_atomic(&path, &buffer.snapshot(), None)
                .expect("save")
                .exists
        );
        assert_eq!(files(), before);
        let saved = fs::read_to_string(&real).expect("read");
        assert_eq!(saved, "\u{feff}one!\r\ntwo\r\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&real).expect("the file").permissions().mode();
            assert_eq!(mode & 0o777, 0o640);
            let link = fs::symlink_metadata(&path).expect("the link");
            assert!(link.file_type().is_symlink());
        }
        fs::remove_dir_all(&dir).ok();
    }

    /// A file over the limit, a binary one, and what is no file at all: opening a FIFO, or a link to
    /// one, would wait for a writer for good.
    ///
    /// Budget (`cargo perf-test`): under 200 ms, for the large file is refused before it is read.
    /// One iteration a process: the folder is the test's own.
    #[glint_perf_macros::perf(iterations = 1)]
    fn what_is_not_opened_blindly() {
        let dir = temp_dir("refused");
        let refusal = |path: &Path| {
            let error = load_file(path, 0).expect_err("refused");
            load_refusal(&error).expect("why").clone()
        };
        let large = dir.join("large.log");
        let size = 2 * DEFAULT_MAX_FILE_SIZE;
        let file = File::create(&large).expect("a file");
        file.set_len(size).expect("its size, with nothing written");
        let limit = DEFAULT_MAX_FILE_SIZE;
        assert_eq!(refusal(&large), LoadRefusal::TooLarge { size, limit });

        let binary = dir.join("blob.bin");
        fs::write(&binary, b"\xff\0\xff").expect("write");
        assert_eq!(refusal(&binary), LoadRefusal::Binary);
        let opened = load_file_with(&binary, 0, LoadLimits::unlimited());
        assert!(opened.expect("Open Anyway").lossy);

        assert_eq!(refusal(&dir), LoadRefusal::NotAFile);
        #[cfg(unix)]
        {
            use glint_platform::process::Spawn as _;
            let fifo = dir.join("pipe");
            let mut mkfifo = glint_platform::command("mkfifo");
            assert!(mkfifo.arg(&fifo).status_alone().expect("mkfifo").success());
            let link = dir.join("link");
            std::os::unix::fs::symlink(&fifo, &link).expect("a link");
            assert_eq!(refusal(&fifo), LoadRefusal::NotAFile);
            assert_eq!(refusal(&link), LoadRefusal::NotAFile);
        }
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn lossy_load_and_language_detection() {
        let dir = temp_dir("lossy");
        let path = dir.join("bad.rs");
        fs::write(&path, b"fn main() {}\n\xff\n").expect("write");
        let loaded = load_file(&path, 1 << 20).expect("load");
        assert!(loaded.lossy);
        assert_eq!(loaded.language, Some(LanguageId::Rust));
        assert!(loaded.syntax.is_some());
        let none = load_file(&path, 4).expect("load");
        assert!(none.syntax.is_none());
        let script = dir.join("run");
        fs::write(&script, "#!/usr/bin/env python3\nprint(1)\n").expect("write");
        assert_eq!(
            load_file(&script, 1 << 20).expect("load").language,
            Some(LanguageId::Python)
        );
        load_file(&dir.join("missing"), 10).unwrap_err();
        fs::remove_dir_all(&dir).ok();
    }
}
