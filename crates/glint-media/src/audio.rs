//! Audio playback for the media viewer. Symphonia decodes (MP3, AAC/M4A, ALAC,
//! FLAC, Ogg Vorbis, WAV, AIFF, CAF), Core Audio decodes the rest on macOS
//! (Opus above all), and rodio plays through the system's default output. The output device is opened on the first play, never just
//! because a file was opened.

use std::fmt;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rodio::source::SeekError;
use rodio::{
    ChannelCount, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source,
};

#[cfg(target_os = "macos")]
mod system;

/// Extensions the player decodes (lowercase).
const EXTENSIONS: &[&str] = &[
    "mp3", "wav", "wave", "ogg", "oga", "opus", "flac", "m4a", "m4b", "aac", "aif", "aiff", "aifc",
    "caf",
];

/// Extensions only Core Audio decodes: they play on macOS alone.
const SYSTEM_EXTENSIONS: &[&str] = &["opus"];

/// Whether files with this extension play inline in this build.
pub fn can_play(extension: &str) -> bool {
    can_play_with(extension, cfg!(target_os = "macos"))
}

/// [`can_play`] for a build with (`system_decoder`) or without Core Audio.
fn can_play_with(extension: &str, system_decoder: bool) -> bool {
    let known = |list: &[&str]| {
        list.iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    };
    known(EXTENSIONS) && (system_decoder || !known(SYSTEM_EXTENSIONS))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioError(String);

impl AudioError {
    pub(crate) fn new(message: impl fmt::Display) -> Self {
        Self(message.to_string())
    }
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AudioError {}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioInfo {
    /// From the container; None when it doesn't say (some MP3s) — the
    /// waveform pass measures it exactly.
    pub duration: Option<Duration>,
    pub sample_rate: u32,
    pub channels: u16,
}

/// A decoded audio stream from whichever decoder could read the file.
enum AudioSource {
    Symphonia(Box<Decoder<BufReader<File>>>),
    #[cfg(target_os = "macos")]
    System(Box<system::SystemSource>),
}

impl Iterator for AudioSource {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Symphonia(source) => source.next(),
            #[cfg(target_os = "macos")]
            Self::System(source) => source.next(),
        }
    }
}

/// The value behind `mutex`, whatever became of a thread that held it: a seek that panicked
/// leaves a target that is still a time.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Source for AudioSource {
    fn current_span_len(&self) -> Option<usize> {
        match self {
            Self::Symphonia(source) => source.current_span_len(),
            #[cfg(target_os = "macos")]
            Self::System(source) => source.current_span_len(),
        }
    }

    fn channels(&self) -> ChannelCount {
        match self {
            Self::Symphonia(source) => source.channels(),
            #[cfg(target_os = "macos")]
            Self::System(source) => source.channels(),
        }
    }

    fn sample_rate(&self) -> SampleRate {
        match self {
            Self::Symphonia(source) => source.sample_rate(),
            #[cfg(target_os = "macos")]
            Self::System(source) => source.sample_rate(),
        }
    }

    fn total_duration(&self) -> Option<Duration> {
        match self {
            Self::Symphonia(source) => source.total_duration(),
            #[cfg(target_os = "macos")]
            Self::System(source) => source.total_duration(),
        }
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        match self {
            Self::Symphonia(source) => source.try_seek(pos),
            #[cfg(target_os = "macos")]
            Self::System(source) => source.try_seek(pos),
        }
    }
}

fn decoder(path: &Path) -> Result<AudioSource, AudioError> {
    let symphonia = symphonia_decoder(path);
    #[cfg(target_os = "macos")]
    if let Err(error) = &symphonia {
        // Core Audio reads what symphonia can't (Opus); keep symphonia's
        // error when neither can.
        match system::SystemSource::open(path) {
            Ok(source) => return Ok(AudioSource::System(Box::new(source))),
            Err(system) => log::debug!("{}: {error}; Core Audio: {system}", path.display()),
        }
    }
    symphonia.map(|decoder| AudioSource::Symphonia(Box::new(decoder)))
}

fn symphonia_decoder(path: &Path) -> Result<Decoder<BufReader<File>>, AudioError> {
    let file = File::open(path).map_err(AudioError::new)?;
    let len = file.metadata().map_err(AudioError::new)?.len();
    let mut builder = Decoder::builder()
        .with_data(BufReader::new(file))
        .with_byte_len(len)
        .with_seekable(true)
        .with_gapless(true);
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        builder = builder.with_hint(extension);
    }
    builder.build().map_err(|error| match error {
        rodio::decoder::DecoderError::UnrecognizedFormat => {
            AudioError::new("unsupported or corrupt audio file")
        }
        other => AudioError::new(other),
    })
}

/// Reads a file's format without decoding it.
pub fn probe(path: &Path) -> Result<AudioInfo, AudioError> {
    let decoder = decoder(path)?;
    Ok(AudioInfo {
        duration: decoder.total_duration().filter(|d| !d.is_zero()),
        sample_rate: decoder.sample_rate().get(),
        channels: decoder.channels().get(),
    })
}

/// One audio file's playback. Lives on the UI thread; every call is cheap
/// except the first `play`, which opens the output device.
pub struct AudioPlayer {
    path: PathBuf,
    info: AudioInfo,
    output: Option<MixerDeviceSink>,
    player: Option<Arc<Player>>,
    volume: f32,
    muted: bool,
    playing: bool,
    /// Where the next load starts: before the first play, or after a seek
    /// while nothing is loaded.
    start_at: Duration,
    /// Target of a seek the audio thread hasn't applied yet; the position
    /// reads as the target meanwhile so a dragged playhead doesn't jump back.
    seeking: Arc<Mutex<Option<Duration>>>,
}

impl AudioPlayer {
    pub fn open(path: &Path) -> Result<Self, AudioError> {
        let info = probe(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            info,
            output: None,
            player: None,
            volume: 1.0,
            muted: false,
            playing: false,
            start_at: Duration::ZERO,
            seeking: Arc::default(),
        })
    }

    pub fn info(&self) -> AudioInfo {
        self.info
    }

    /// The real length, once the waveform pass measured it.
    pub fn set_duration(&mut self, duration: Duration) {
        self.info.duration = Some(duration);
    }

    pub fn duration(&self) -> Option<Duration> {
        self.info.duration
    }

    /// Starts or resumes playback; at the end it starts over.
    pub fn play(&mut self) -> Result<(), AudioError> {
        if self.ended() {
            self.player = None;
            self.start_at = Duration::ZERO;
        }
        if self.player.is_none() {
            self.load()?;
        }
        if let Some(player) = &self.player {
            player.play();
        }
        self.playing = true;
        Ok(())
    }

    pub fn pause(&mut self) {
        if let Some(player) = &self.player {
            player.pause();
        }
        self.playing = false;
    }

    pub fn toggle(&mut self) -> Result<(), AudioError> {
        if self.is_playing() {
            self.pause();
            Ok(())
        } else {
            self.play()
        }
    }

    pub fn is_playing(&self) -> bool {
        self.playing && !self.ended()
    }

    /// Playback ran to the end of the file.
    pub fn ended(&self) -> bool {
        self.player.as_ref().is_some_and(|player| player.empty())
    }

    pub fn position(&self) -> Duration {
        let seeking = *lock(&self.seeking);
        if let Some(target) = seeking {
            return target;
        }
        match &self.player {
            Some(_) if self.ended() => self.info.duration.unwrap_or_default(),
            Some(player) => player.get_pos(),
            None => self.start_at,
        }
    }

    pub fn seek(&mut self, to: Duration) {
        let to = match self.info.duration {
            Some(duration) => to.min(duration),
            None => to,
        };
        match &self.player {
            Some(player) if !self.ended() => {
                *lock(&self.seeking) = Some(to);
                let player = player.clone();
                let seeking = self.seeking.clone();
                // `try_seek` waits for the audio thread; never block the UI on it.
                std::thread::spawn(move || {
                    if let Err(error) = player.try_seek(to) {
                        log::warn!("audio seek failed: {error}");
                    }
                    let mut seeking = lock(&seeking);
                    if *seeking == Some(to) {
                        *seeking = None;
                    }
                });
            }
            _ => {
                // Nothing playing (not started, or finished): the next play starts here.
                self.player = None;
                self.start_at = to;
                self.playing = false;
            }
        }
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        self.apply_volume();
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        self.apply_volume();
    }

    fn apply_volume(&self) {
        if let Some(player) = &self.player {
            player.set_volume(if self.muted { 0.0 } else { self.volume });
        }
    }

    fn load(&mut self) -> Result<(), AudioError> {
        let mut source = decoder(&self.path)?;
        if !self.start_at.is_zero() {
            // Seeking the decoder before it plays needs no audio thread round trip.
            source.try_seek(self.start_at).map_err(AudioError::new)?;
        }
        if self.output.is_none() {
            let mut output = open_output()?;
            output.log_on_drop(false);
            self.output = Some(output);
        }
        let Some(output) = &self.output else {
            return Ok(());
        };
        let player = Player::connect_new(output.mixer());
        player.pause();
        player.append(source);
        self.player = Some(Arc::new(player));
        self.apply_volume();
        Ok(())
    }
}

/// Opens the default output with the buffer size the device prefers. rodio's
/// own default asks for 50 ms, which some devices reject (one here allows at
/// most 960 frames); its fallback is the next attempt.
pub(crate) fn open_output() -> Result<MixerDeviceSink, AudioError> {
    let preferred = DeviceSinkBuilder::from_default_device()
        .map(|builder| builder.with_buffer_size(rodio::cpal::BufferSize::Default))
        .and_then(|builder| builder.open_stream());
    preferred
        .or_else(|_| DeviceSinkBuilder::open_default_sink())
        .map_err(|error| {
            let cause = std::error::Error::source(&error)
                .map(|cause| format!(" ({cause})"))
                .unwrap_or_default();
            AudioError::new(format!("no audio output: {error}{cause}"))
        })
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        if let Some(player) = &self.player {
            player.stop();
        }
    }
}

/// Peak levels across a file, for drawing its waveform.
#[derive(Debug, Clone, PartialEq)]
pub struct Waveform {
    /// Peak absolute amplitude (0–1) of each `WINDOW` of audio, all channels.
    pub peaks: Vec<f32>,
    /// Exact length, counted from the decoded samples.
    pub duration: Duration,
}

impl Waveform {
    /// Length of audio each peak covers.
    pub const WINDOW: Duration = Duration::from_millis(10);

    /// The peaks folded into `count` bars (each the loudest peak it covers).
    pub fn bars(&self, count: usize) -> Vec<f32> {
        if count == 0 || self.peaks.is_empty() {
            return vec![0.0; count];
        }
        let len = self.peaks.len();
        (0..count)
            .map(|bar| {
                let start = bar * len / count;
                let end = ((bar + 1) * len / count).max(start + 1).min(len);
                self.peaks[start.min(len - 1)..end]
                    .iter()
                    .copied()
                    .fold(0.0, f32::max)
            })
            .collect()
    }
}

/// Decodes the whole file to measure its waveform and exact length. Blocking
/// (a few hundred milliseconds for a song): call it off the UI thread.
pub fn waveform(path: &Path) -> Result<Waveform, AudioError> {
    let decoder = decoder(path)?;
    let channels = decoder.channels().get() as usize;
    let rate = decoder.sample_rate().get() as usize;
    let window = (rate * Waveform::WINDOW.as_millis() as usize / 1000).max(1) * channels;
    let mut peaks = Vec::new();
    let (mut peak, mut in_window, mut samples) = (0.0f32, 0usize, 0usize);
    for sample in decoder {
        peak = peak.max(sample.abs());
        in_window += 1;
        samples += 1;
        if in_window == window {
            peaks.push(peak.min(1.0));
            (peak, in_window) = (0.0, 0);
        }
    }
    if in_window > 0 {
        peaks.push(peak.min(1.0));
    }
    let frames = samples / channels.max(1);
    Ok(Waveform {
        peaks,
        duration: Duration::from_secs_f64(frames as f64 / rate.max(1) as f64),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_platform::num::saturate;

    /// A 16-bit PCM WAV: `seconds` of a sine at full amplitude, then the same
    /// length of silence.
    fn wav(rate: u32, channels: u16, seconds: f32) -> Vec<u8> {
        let frames: u32 = saturate(rate as f32 * seconds);
        let mut data = Vec::new();
        for frame in 0..frames * 2 {
            let value = if frame < frames {
                saturate::<i16>(
                    (frame as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 32767.0,
                )
            } else {
                0
            };
            for _ in 0..channels {
                data.extend(value.to_le_bytes());
            }
        }
        let mut out = Vec::new();
        out.extend(b"RIFF");
        out.extend(saturate::<u32>(36 + data.len()).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(channels.to_le_bytes());
        out.extend(rate.to_le_bytes());
        out.extend((rate * channels as u32 * 2).to_le_bytes());
        out.extend((channels * 2).to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend(saturate::<u32>(data.len()).to_le_bytes());
        out.extend(data);
        out
    }

    fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = glint_platform::temp::run_dir("glint-media-audio");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn extensions() {
        for ext in ["mp3", "WAV", "ogg", "oga", "flac", "m4a"] {
            assert!(can_play(ext), "{ext}");
        }
        assert!(!can_play("mp4"));
        assert!(!can_play("rs"));
        // Opus is Core Audio's: it plays where that is.
        assert_eq!(can_play("opus"), cfg!(target_os = "macos"));
        assert!(can_play_with("OPUS", true));
        assert!(!can_play_with("opus", false));
        assert!(can_play_with("flac", false));
        assert!(!can_play_with("rs", true));
    }

    #[test]
    fn probes_and_measures_a_wav() {
        let path = temp_file("tone.wav", &wav(8000, 2, 0.5));
        let info = probe(&path).unwrap();
        assert_eq!((info.sample_rate, info.channels), (8000, 2));
        assert_eq!(info.duration, Some(Duration::from_secs(1)));

        let waveform = waveform(&path).unwrap();
        assert_eq!(waveform.duration, Duration::from_secs(1));
        assert_eq!(waveform.peaks.len(), 100);
        // Loud first half, silent second half.
        assert!(waveform.peaks[..50].iter().all(|&p| p > 0.9));
        assert!(waveform.peaks[50..].iter().all(|&p| p == 0.0));
        assert_eq!(waveform.bars(2).len(), 2);
        let bars = waveform.bars(4);
        assert!(bars[0] > 0.9 && bars[1] > 0.9 && bars[2] == 0.0 && bars[3] == 0.0);
        // More bars than peaks repeats peaks instead of panicking.
        assert_eq!(waveform.bars(500).len(), 500);

        let noise = temp_file("noise.mp3", b"this is not audio at all");
        assert!(AudioPlayer::open(&noise).is_err());
    }

    #[test]
    fn seeking_before_playing_needs_no_device() {
        let path = temp_file("seek.wav", &wav(8000, 1, 0.5));
        let mut player = AudioPlayer::open(&path).unwrap();
        assert!(!player.is_playing() && !player.ended());
        assert_eq!(player.position(), Duration::ZERO);
        player.seek(Duration::from_millis(400));
        assert_eq!(player.position(), Duration::from_millis(400));
        // Clamped to the length.
        player.seek(Duration::from_secs(9));
        assert_eq!(player.position(), Duration::from_secs(1));
        player.set_volume(2.0);
        assert_eq!(player.volume(), 1.0);
        assert!(player.output.is_none(), "no device opened without play");
    }

    /// Opus, which only Core Audio decodes, encoded by the system's afconvert.
    #[cfg(target_os = "macos")]
    #[test]
    fn core_audio_decodes_opus() {
        use glint_platform::process::Spawn as _;
        let wav = temp_file("opus-source.wav", &wav(48000, 2, 0.5));
        let opus = wav.with_file_name("tone-opus.caf");
        let encoded = std::process::Command::new("afconvert")
            .args(["-f", "caff", "-d", "opus"])
            .arg(&wav)
            .arg(&opus)
            .status_alone();
        if !encoded.is_ok_and(|status| status.success()) {
            eprintln!("afconvert cannot encode Opus; skipped");
            return;
        }
        assert!(symphonia_decoder(&opus).is_err(), "symphonia has no Opus");
        let info = probe(&opus).unwrap();
        assert_eq!((info.sample_rate, info.channels), (48000, 2));
        let waveform = waveform(&opus).unwrap();
        let length = waveform.duration.as_secs_f32();
        assert!((0.95..1.1).contains(&length), "{length}");
        assert!(waveform.peaks[10..40].iter().all(|&p| p > 0.5));
        assert!(waveform.peaks[60..90].iter().all(|&p| p < 0.05));
        // Seeking works on the system decoder too.
        let mut source = decoder(&opus).unwrap();
        source.try_seek(Duration::from_millis(700)).unwrap();
        let rest = source.count() / 2;
        let expected = (length - 0.7) * 48000.0;
        assert!(
            (rest as f32 - expected).abs() < 2000.0,
            "{rest} vs {expected}"
        );
    }
}
