//! Short sounds played from bytes: the cue that a chat needs the person, or that a turn ended.
//!
//! One thread holds the system's output. It opens the output at a sound and closes it once
//! no sound has played for [`KEEP_OPEN`]: an open output keeps the audio hardware awake,
//! which a laptop pays for. A caller hands a sound over and goes on at once, so neither
//! opening a device nor decoding ever holds the window. With no output device nothing
//! plays and nothing is said; the next sound looks for one again, since one may have been
//! plugged in since.

use std::io::Cursor;
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use rodio::{Decoder, MixerDeviceSink, Source};

use crate::audio::{AudioError, open_output};

/// How long the output stays open after a sound: a burst of sounds opens it once.
const KEEP_OPEN: Duration = Duration::from_secs(5);

/// What became of a sound handed to [`Cues::play`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Played {
    /// It went to the system's output.
    Played,
    /// There is no output device: nothing played, and nothing is said.
    NoDevice,
    /// The bytes are not a sound glint-media decodes.
    Unreadable,
}

/// A decoded sound, ready for an output.
type Sound = Decoder<Cursor<&'static [u8]>>;

/// Where the thread sends a sound: the system's output, or a test's stand-in.
trait Output {
    fn play(&mut self, sound: Sound);
}

impl Output for MixerDeviceSink {
    fn play(&mut self, sound: Sound) {
        self.mixer().add(sound);
    }
}

/// Opens the output, on the cues' thread.
type Open = Box<dyn FnMut() -> Result<Box<dyn Output>, AudioError> + Send>;

/// A sound for the thread, and where to say what became of it (tests wait for that).
struct Request {
    sound: &'static [u8],
    answer: Option<Sender<Played>>,
}

/// Plays short sounds without waiting. Cheap to make: its thread starts with the first
/// sound and ends when the `Cues` is dropped.
pub struct Cues {
    open: std::sync::Mutex<Option<Open>>,
    requests: OnceLock<Sender<Request>>,
}

impl Cues {
    /// Sounds for the system's default output.
    pub fn new() -> Self {
        Self::opening(Box::new(|| {
            let mut output = open_output()?;
            // Closing an idle output is this module's own doing, not worth a log line.
            output.log_on_drop(false);
            Ok(Box::new(output) as Box<dyn Output>)
        }))
    }

    fn opening(open: Open) -> Self {
        Cues {
            open: std::sync::Mutex::new(Some(open)),
            requests: OnceLock::new(),
        }
    }

    /// Hands `sound` (the bytes of an audio file) over and returns at once.
    pub fn play(&self, sound: &'static [u8]) {
        self.send(Request {
            sound,
            answer: None,
        });
    }

    fn send(&self, request: Request) {
        let requests = self.requests.get_or_init(|| {
            let (sender, receiver) = mpsc::channel();
            let open = self
                .open
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some(open) = open {
                let started = std::thread::Builder::new()
                    .name("glint-cues".into())
                    .spawn(move || run(receiver, open));
                if let Err(error) = started {
                    log::warn!("sounds: no thread to play them on: {error}");
                }
            }
            sender
        });
        // With no thread (it could not start), the request goes nowhere: nothing plays.
        requests.send(request).ok();
    }

    /// A stand-in output for tests: `open` is what opening the device gives.
    #[cfg(test)]
    fn with_output(mut open: impl FnMut() -> Result<(), AudioError> + Send + 'static) -> Self {
        /// Takes a sound and plays it nowhere.
        struct Nowhere;
        impl Output for Nowhere {
            fn play(&mut self, _sound: Sound) {}
        }
        Self::opening(Box::new(move || {
            open().map(|()| Box::new(Nowhere) as Box<dyn Output>)
        }))
    }

    /// Hands `sound` over and waits for what became of it (tests).
    #[cfg(test)]
    fn played(&self, sound: &'static [u8]) -> Played {
        let (answer, answered) = mpsc::channel();
        self.send(Request {
            sound,
            answer: Some(answer),
        });
        answered.recv().unwrap_or(Played::NoDevice)
    }
}

impl Default for Cues {
    fn default() -> Self {
        Self::new()
    }
}

/// The cues' thread: plays what it is handed until the [`Cues`] is dropped, and closes
/// the output once it has been idle for [`KEEP_OPEN`].
fn run(requests: Receiver<Request>, mut open: Open) {
    let mut output: Option<Box<dyn Output>> = None;
    loop {
        let request = if output.is_some() {
            match requests.recv_timeout(KEEP_OPEN) {
                Ok(request) => request,
                Err(RecvTimeoutError::Timeout) => {
                    output = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match requests.recv() {
                Ok(request) => request,
                Err(_) => return,
            }
        };
        let played = play(request.sound, &mut output, &mut open);
        if let Some(answer) = request.answer {
            answer.send(played).ok();
        }
    }
}

/// Decodes `bytes` and gives them to the output, opening it first if it is closed.
fn play(bytes: &'static [u8], output: &mut Option<Box<dyn Output>>, open: &mut Open) -> Played {
    let sound = match Decoder::new(Cursor::new(bytes)) {
        Ok(sound) => sound,
        Err(error) => {
            log::warn!("sounds: cannot read a sound: {error}");
            return Played::Unreadable;
        }
    };
    if output.is_none() {
        match open() {
            Ok(opened) => *output = Some(opened),
            Err(error) => {
                // No device (none plugged in, or the session has no audio): silence.
                log::debug!("sounds: {error}");
                return Played::NoDevice;
            }
        }
    }
    if let Some(output) = output {
        output.play(sound);
    }
    Played::Played
}

/// How long `sound` lasts, decoded to its last sample.
pub fn length(sound: &'static [u8]) -> Result<Duration, AudioError> {
    let decoder = Decoder::new(Cursor::new(sound)).map_err(AudioError::new)?;
    let channels = u64::from(decoder.channels().get());
    let rate = u64::from(decoder.sample_rate().get());
    let samples = decoder.count() as u64;
    let frames = samples / channels.max(1);
    Ok(Duration::from_nanos(frames * 1_000_000_000 / rate.max(1)))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::thread::ThreadId;

    use super::*;

    /// A sound of a fifth of a second, as a WAV file: 8 kHz, mono, 16-bit silence.
    fn wav() -> &'static [u8] {
        static WAV: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        WAV.get_or_init(|| {
            let samples = 1600u32;
            let data = samples * 2;
            let mut bytes = Vec::new();
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&(36 + data).to_le_bytes());
            bytes.extend_from_slice(b"WAVEfmt ");
            bytes.extend_from_slice(&16u32.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&8000u32.to_le_bytes());
            bytes.extend_from_slice(&16000u32.to_le_bytes());
            bytes.extend_from_slice(&2u16.to_le_bytes());
            bytes.extend_from_slice(&16u16.to_le_bytes());
            bytes.extend_from_slice(b"data");
            bytes.extend_from_slice(&data.to_le_bytes());
            bytes.resize(bytes.len() + data as usize, 0);
            bytes
        })
    }

    /// With no sound device nothing plays, nothing fails, and the caller does not wait for the
    /// device: it is looked for on the cues' own thread, again at each sound (one may have been
    /// plugged in since).
    #[test]
    fn no_device_is_not_an_error() {
        let looked: Arc<Mutex<Vec<ThreadId>>> = Arc::default();
        let cues = Cues::with_output({
            let looked = looked.clone();
            move || {
                looked
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(std::thread::current().id());
                Err(AudioError::new("no audio output"))
            }
        });
        cues.play(wav());
        assert_eq!(cues.played(wav()), Played::NoDevice);
        let looked = looked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(looked.len(), 2, "each sound looks for the device");
        assert!(
            looked.iter().all(|id| *id != std::thread::current().id()),
            "the caller never waits for the device"
        );
    }
}
