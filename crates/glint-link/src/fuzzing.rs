//! The body of the fuzz target for what the other machine of a link sends: its frames, read whole
//! from a stream and in pieces by the decoder. `fuzz/` calls it under libFuzzer, and this crate's
//! tests replay the inputs kept in `fuzz/regressions/` through it. It only has to return: a panic,
//! a hang or an allocation past the frame limit is the finding, and so is a frame that does not
//! come back the same after it is written.
//!
//! Built for tests and with the `fuzzing` feature only, never into a release.

use std::io::Cursor;

use crate::wire::{Decoder, Frame, MAX_PAIRING_FRAME, encode, read_frame, read_frame_up_to};

/// A frame written and read again must be the frame.
fn round_trip(frame: &Frame) {
    let written = encode(frame);
    match read_frame(&mut Cursor::new(&written)) {
        Ok(back) => assert_eq!(&back, frame, "a frame changed on its way through the wire"),
        Err(error) => panic!("{frame:?} is written as a frame that does not read back: {error}"),
    }
}

/// `link_frames`: the bytes of a connection, read as a pairing reads them (one frame at a time,
/// with the pairing's limit) and as a session does (the decoder, fed in pieces).
pub fn link_frames(data: &[u8]) {
    let mut stream = Cursor::new(data);
    while let Ok(frame) = read_frame_up_to(&mut stream, MAX_PAIRING_FRAME) {
        round_trip(&frame);
    }
    let mut decoder = Decoder::default();
    for piece in data.chunks(13) {
        decoder.push(piece);
        loop {
            match decoder.next_frame() {
                Ok(Some(frame)) => round_trip(&frame),
                Ok(None) => break,
                // The session ends at a broken frame.
                Err(_) => return,
            }
        }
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
        replay::replay(
            env!("CARGO_MANIFEST_DIR"),
            "link_frames",
            super::link_frames,
        );
    }
}
