//! The body of the fuzz target for what a language server writes to Glint: the base protocol's
//! frames and the JSON-RPC messages in them. `fuzz/` calls it under libFuzzer, and this crate's
//! tests replay the inputs kept in `fuzz/regressions/` through it. It only has to return: a panic,
//! a hang or an allocation past the reader's limit is the finding, and so is a message Glint cannot
//! read back after writing it.
//!
//! Built for tests and with the `fuzzing` feature only, never into a release.

use std::io::BufReader;

use crate::framing::read_message;
use crate::rpc::Message;

/// `lsp_frames`: a server's whole output, read message by message as the client's reader
/// thread reads it, until the stream ends or breaks.
pub fn lsp_frames(data: &[u8]) {
    // A small buffer, so that headers and bodies arrive split as from a pipe.
    let mut reader = BufReader::with_capacity(7, data);
    while let Ok(Some(body)) = read_message(&mut reader) {
        let Ok(message) = Message::parse(&body) else {
            continue;
        };
        let written = message.to_bytes();
        assert!(
            Message::parse(&written).is_ok(),
            "{message:?} is written as {:?}, which does not read back",
            String::from_utf8_lossy(&written)
        );
    }
}

#[cfg(test)]
#[path = "../../../fuzz/replay.rs"]
mod replay;

#[cfg(test)]
mod tests {
    use super::replay;

    #[test]
    fn fuzz_regressions_do_not_panic() {
        replay::replay(env!("CARGO_MANIFEST_DIR"), "lsp_frames", super::lsp_frames);
    }
}
