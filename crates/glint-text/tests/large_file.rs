//! The `#[perf]` tests of a 100 MB file: `cargo perf-test -p glint-text` times opening such a file
//! and editing it against the numbers docs/ARCHITECTURE.md promises.

use std::cell::RefCell;
use std::hint::black_box;
use std::sync::OnceLock;

use glint_text::{Buffer, ChangeSet, RopeExt};

const TARGET_BYTES: usize = 100 * 1024 * 1024;

/// The size of the file the `#[perf]` tests open: 100 MB when `cargo perf-test` times
/// them, 1 MB when `cargo test` runs them once to check what they do.
const PERF_BYTES: usize = if cfg!(perf_enabled) {
    TARGET_BYTES
} else {
    1024 * 1024
};

/// About `bytes` of code-like text.
fn generate_bytes(crlf: bool, bytes: usize) -> String {
    let nl = if crlf { "\r\n" } else { "\n" };
    let mut s = String::with_capacity(bytes + 256);
    let mut i = 0usize;
    while s.len() < bytes {
        match i % 4 {
            0 => s.push_str("fn function_name(argument: u32) -> Result<(), Error> {"),
            1 => s.push_str("    let value = compute(argument, \"string literal\"); // note"),
            2 => s.push_str("    println!(\"héllo wörld 😀 中文 {value}\");"),
            _ => s.push('}'),
        }
        s.push_str(nl);
        i += 1;
    }
    s
}

/// Simple xorshift so the benchmark needs no extra dependency.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n.max(1) as u64).unwrap()
    }
}

/// The text the `#[perf]` tests open, made once a process.
fn perf_text() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| generate_bytes(false, PERF_BYTES))
}

/// Opening a 100 MB file: finding its line endings and indentation, and building its rope.
///
/// Budget (`cargo perf-test`; docs/ARCHITECTURE.md): under 1 s.
#[glint_perf_macros::perf(critical)]
fn opening_a_100_mb_file() {
    let text = perf_text();
    let buffer = Buffer::from_str(text);
    assert_eq!(buffer.len(), text.len());
    assert_eq!(buffer.line_ending(), glint_text::LineEnding::Lf);
}

thread_local! {
    /// The opened file the edit test types into, opened once a process.
    static OPENED: RefCell<Option<Buffer>> = const { RefCell::new(None) };
}

/// A thousand one-character edits spread over a 100 MB file, each with its undo step, then
/// the undo of all of them.
///
/// Budget (`cargo perf-test`; docs/ARCHITECTURE.md): under 50 µs an edit, so under 100 ms an
/// iteration with the undos.
#[glint_perf_macros::perf(critical)]
fn a_one_character_edit_in_a_100_mb_file() {
    OPENED.with(|opened| {
        let mut opened = opened.borrow_mut();
        let buffer = opened.get_or_insert_with(|| Buffer::from_str(perf_text()));
        let len = buffer.len();
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..1000 {
            let at = buffer
                .text()
                .clip_offset(rng.below(len), glint_text::Bias::Left);
            black_box(buffer.edit(ChangeSet::insert(at, "x")).unwrap());
        }
        assert_eq!(buffer.len(), len + 1000);
        for _ in 0..1000 {
            buffer.undo();
        }
        assert_eq!(buffer.len(), len, "back to the opened text");
    });
}
