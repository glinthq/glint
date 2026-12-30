//! Why a file does not play on macOS: each kind with what it was about, and its text for
//! the person.

use std::io;

/// Why a file cannot be played, or one of its tracks decoded.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PlayError {
    /// The file could not be opened.
    #[error("Cannot open the file: {0}")]
    Open(#[source] io::Error),
    /// Its container is not WebM or Matroska, or is damaged.
    #[error("This is not a playable WebM file: {0}")]
    Container(#[source] io::Error),
    /// Reading its packets failed.
    #[error("Cannot read the file: {0}")]
    Read(#[source] io::Error),
    #[error("The file has no video track")]
    NoVideo,
    #[error("The video track has no keyframe")]
    NoKeyframe,
    /// AVFoundation's constants are not there.
    #[error("AVFoundation is unavailable")]
    NoAvFoundation,
    /// AVFoundation says it cannot play this codec.
    #[error("This Mac cannot play {codec} video")]
    CannotPlay { codec: String },
    /// The container compresses or encrypts the video track itself.
    #[error("{codec} video in this file is compressed or encrypted, which is not supported")]
    EncodedVideo { codec: String },
    /// The same of the audio track.
    #[error("{codec} audio in this file is compressed or encrypted")]
    EncodedAudio { codec: String },
    #[error("VP8 video is not supported: macOS has no VP8 decoder")]
    Vp8,
    #[error("{codec} video is not supported")]
    VideoCodec { codec: String },
    #[error("{codec} audio is not supported")]
    AudioCodec { codec: String },
    #[error("The VP9 stream does not start with a keyframe")]
    Vp9Start,
    #[error("The AV1 track has no decoder configuration")]
    Av1Configuration,
    #[error("The {codec} track has no picture size")]
    NoSize { codec: String },
    #[error("The {codec} track has no sample rate")]
    NoSampleRate { codec: String },
    /// Core Media did not take the video's description (its status).
    #[error("Cannot describe the {codec} stream (error {status})")]
    VideoFormat { codec: String, status: i32 },
    /// Core Media did not take the audio's description (its status).
    #[error("Cannot describe {codec} audio (error {status})")]
    AudioFormat { codec: String, status: i32 },
    /// VideoToolbox has no decoder for the stream (its status).
    #[error("This Mac cannot decode {codec} video{detail} ({fourcc} error {status})")]
    VideoDecoder {
        codec: String,
        /// What is known of the reason, with a space before it, or nothing.
        detail: &'static str,
        fourcc: String,
        status: i32,
    },
    /// AudioToolbox has no decoder for the stream (its status).
    #[error("This Mac cannot decode {codec} audio (error {status})")]
    AudioDecoder { codec: String, status: i32 },
    /// AudioToolbox did not take the codec's configuration (its status).
    #[error("Cannot configure the {codec} decoder (error {status})")]
    AudioConfiguration { codec: String, status: i32 },
}
