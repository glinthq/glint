//! Glint video playback engine.
//!
//! Opens a video file and hands out decoded frames that the UI paints without
//! copying: on macOS every [`Frame`] is a `CVPixelBuffer` in
//! `kCVPixelFormatType_420YpCbCr8BiPlanarFullRange` (`'420f'`), IOSurface-backed
//! and Metal-compatible, which is exactly what `gpui::surface` draws.
//!
//! The crate is UI-free. A [`Player`] lives on the main (UI) thread; decoding
//! and audio run on threads owned by the operating system or by the player.
//! The UI drives it by polling, and nothing calls back into it:
//! - while [`Player::state`] is [`State::Loading`], or after [`Player::seek`],
//!   keep polling [`Player::frame`] on animation frames until a (new) frame
//!   arrives — opening and seeking finish in the background;
//! - while [`Player::is_playing`], call [`Player::frame`] on every animation
//!   frame and paint what it returns; `is_playing` turns false by itself at the
//!   end ([`Player::ended`]) unless looping.
//!
//! Frames always have the display size from [`Info`] (rotation and pixel
//! aspect ratio are applied by the engine).
//!
//! Backends (macOS):
//! - MP4 / M4V / MOV / 3GP through AVFoundation (`AVPlayer` + `AVPlayerItemVideoOutput`).
//! - WebM and Matroska (`.webm`, `.mkv`) through the crate's own demuxer,
//!   VideoToolbox (VP9, AV1 where the Mac has a decoder, H.264, HEVC) and
//!   AudioToolbox (Opus, Vorbis, AAC, MP3, AC-3, E-AC-3), with an
//!   `AVSampleBufferRenderSynchronizer` clock. VP8 has no macOS decoder and is
//!   reported as unsupported.

#![warn(missing_docs)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

use std::fmt;
use std::path::Path;
use std::time::Duration;

// Codec names, demuxing and bitstream helpers: platform-independent (and
// tested everywhere), used by the macOS backends.
#[cfg(any(target_os = "macos", test))]
mod bitstream;
#[cfg(any(target_os = "macos", test))]
mod codec;
#[cfg(any(target_os = "macos", test))]
mod matroska;

#[cfg(target_os = "macos")]
mod apple;
#[cfg(target_os = "macos")]
use apple as imp;

#[cfg(not(target_os = "macos"))]
mod stub;
#[cfg(not(target_os = "macos"))]
use stub as imp;

/// A decoded video frame, ready to paint.
///
/// A `CVPixelBuffer` in `'420f'` (`kCVPixelFormatType_420YpCbCr8BiPlanarFullRange`),
/// IOSurface-backed and Metal-compatible. Cloning only retains it.
///
/// The YCbCr data uses the full-range BT.601 matrix with BT.709 primaries and
/// transfer, because that is what GPUI's surface shader assumes; the engine
/// converts other colour spaces (BT.709 HD video, BT.2020) when decoding.
#[cfg(target_os = "macos")]
pub type Frame = objc2_core_foundation::CFRetained<objc2_core_video::CVPixelBuffer>;

/// A decoded video frame. No platform other than macOS can decode video yet,
/// so this type has no values there.
#[cfg(not(target_os = "macos"))]
#[derive(Clone, Debug)]
pub enum Frame {}

/// File extensions (lowercase) that [`can_play`] accepts.
pub const EXTENSIONS: &[&str] = imp::EXTENSIONS;

/// Whether the engine can play this file, judged by its extension.
///
/// Opening can still fail (unsupported codec, damaged file); that surfaces as
/// an [`Error`] from [`Player::open`] or as [`State::Failed`].
pub fn can_play(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            EXTENSIONS
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

/// Loading state of a [`Player`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// The file is being opened in the background. [`Player::info`] is `None`.
    Loading,
    /// The file is open and can play. [`Player::info`] is `Some`.
    Ready,
    /// The file cannot be played; the message is meant for the user.
    Failed(String),
}

/// Facts about an opened file.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    /// Display width in pixels (after rotation and pixel aspect ratio): the
    /// width of the frames [`Player::frame`] returns.
    pub width: u32,
    /// Display height in pixels (after rotation and pixel aspect ratio): the
    /// height of the frames [`Player::frame`] returns.
    pub height: u32,
    /// Length of the file.
    pub duration: Duration,
    /// Nominal frame rate in frames per second (0 if unknown).
    pub frame_rate: f32,
    /// Whether the file has an audio track the engine plays. `false` without
    /// an audio track, and when its codec is unsupported (the video then plays
    /// silently and `audio_codec` still names the codec).
    pub has_audio: bool,
    /// Video codec, e.g. `"H.264"`, `"HEVC"`, `"VP9"`, `"AV1"`.
    pub video_codec: String,
    /// Audio codec, e.g. `"AAC"`, `"Opus"`; `None` without an audio track.
    pub audio_codec: Option<String>,
}

/// Why a file cannot be opened or played. The message is meant for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// Plays one video file.
///
/// Create and use it on the main (UI) thread; it is neither `Send` nor `Sync`.
/// All methods are cheap and never block for long. Dropping the player stops
/// playback and releases every resource it holds.
///
/// The player starts paused at the beginning; once [`State::Ready`],
/// [`Player::frame`] returns the first frame (a poster frame) even while paused.
pub struct Player {
    inner: imp::Player,
}

impl Player {
    /// Opens `path` for playback.
    ///
    /// Returns quickly: the file is parsed in the background and
    /// [`Player::state`] stays [`State::Loading`] until it is ready. Errors that
    /// are known right away (missing file, unsupported container, not on the
    /// main thread) are returned here; later ones surface as [`State::Failed`].
    pub fn open(path: &Path) -> Result<Player, Error> {
        if cfg!(not(target_os = "macos")) {
            // No backend: report the platform, whatever the file.
            return imp::Player::open(path).map(|inner| Player { inner });
        }
        if !can_play(path) {
            return Err(Error::new(format!(
                "Unsupported video format: {}",
                path.extension()
                    .and_then(|ext| ext.to_str())
                    .map_or_else(|| "no file extension".to_owned(), |ext| format!(".{ext}"))
            )));
        }
        let metadata = std::fs::metadata(path)
            .map_err(|err| Error::new(format!("Cannot open {}: {err}", path.display())))?;
        if !metadata.is_file() {
            return Err(Error::new(format!("{} is not a file", path.display())));
        }
        imp::Player::open(path).map(|inner| Player { inner })
    }

    /// Loading state.
    pub fn state(&self) -> State {
        self.inner.state()
    }

    /// Facts about the file, once [`State::Ready`].
    pub fn info(&self) -> Option<Info> {
        self.inner.info()
    }

    /// Starts or resumes playback. After the end it starts over from the
    /// beginning. Before the file is ready it starts as soon as it is.
    pub fn play(&self) {
        self.inner.play();
    }

    /// Pauses playback.
    pub fn pause(&self) {
        self.inner.pause();
    }

    /// Whether playback is running (or will run as soon as the file is ready).
    /// Becomes `false` by itself when playback reaches the end without looping.
    pub fn is_playing(&self) -> bool {
        self.inner.is_playing()
    }

    /// Whether playback stopped at the end (the UI offers "replay").
    /// [`Player::play`] starts over; [`Player::seek`] clears it.
    pub fn ended(&self) -> bool {
        self.inner.ended()
    }

    /// Jumps to `to` (clamped to the duration), frame-accurately. While paused,
    /// the frame at the new position becomes available from [`Player::frame`]
    /// shortly after.
    pub fn seek(&self, to: Duration) {
        self.inner.seek(to);
    }

    /// Current playback position.
    pub fn position(&self) -> Duration {
        self.inner.position()
    }

    /// Sets the volume, `0.0..=1.0`.
    pub fn set_volume(&self, volume: f32) {
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.inner.set_volume(volume);
    }

    /// Volume, `0.0..=1.0`. Starts at `1.0`.
    pub fn volume(&self) -> f32 {
        self.inner.volume()
    }

    /// Mutes or unmutes the audio (the volume is kept).
    pub fn set_muted(&self, muted: bool) {
        self.inner.set_muted(muted);
    }

    /// Whether the audio is muted. Starts unmuted.
    pub fn muted(&self) -> bool {
        self.inner.muted()
    }

    /// Whether playback starts over at the end instead of stopping. Off by default.
    pub fn set_looping(&self, looping: bool) {
        self.inner.set_looping(looping);
    }

    /// Whether playback loops.
    pub fn looping(&self) -> bool {
        self.inner.looping()
    }

    /// The frame to show now.
    ///
    /// Returns the most recent frame again when no newer one is available, so
    /// there is always something to paint once the first frame is decoded;
    /// `None` before that. Call it on every UI refresh while playing; it is cheap.
    pub fn frame(&mut self) -> Option<Frame> {
        self.inner.frame()
    }
}

impl fmt::Debug for Player {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Player")
            .field("state", &self.state())
            .field("playing", &self.is_playing())
            .field("position", &self.position())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
#[cfg(target_os = "macos")]
mod tests {
    use super::*;

    #[test]
    fn can_play_checks_the_extension_case_insensitively() {
        assert!(can_play(Path::new("a/b/clip.mp4")));
        assert!(can_play(Path::new("clip.MOV")));
        assert!(can_play(Path::new("clip.m4v")));
        assert!(can_play(Path::new("clip.webm")));
        assert!(can_play(Path::new("clip.mkv")));
        assert!(!can_play(Path::new("clip.txt")));
        assert!(!can_play(Path::new("clip")));
        assert!(!can_play(Path::new("mp4")));
    }

    #[test]
    fn open_rejects_unknown_extensions_and_missing_files() {
        let err = Player::open(Path::new("/nonexistent/clip.txt")).unwrap_err();
        assert!(err.to_string().contains(".txt"), "{err}");
        let err = Player::open(Path::new("/nonexistent/clip.mp4")).unwrap_err();
        assert!(err.to_string().contains("Cannot open"), "{err}");
    }
}
