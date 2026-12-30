//! Media engines behind Glint's media viewer and chat, without UI: system
//! image decoding for formats GPUI cannot read, audio playback, and dictation
//! (speech from the microphone to text).

#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod audio;
pub mod cue;
pub mod dictation;
pub mod image;
