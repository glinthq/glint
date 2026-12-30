//! Core Audio's decoder (ExtAudioFile), for what symphonia can't decode —
//! above all Opus, the usual codec in `.ogg` and `.opus` files today.

use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::Arc;
use std::time::Duration;

use glint_platform::num::saturate;
use objc2_audio_toolbox::{
    ExtAudioFileDispose, ExtAudioFileGetProperty, ExtAudioFileOpenURL, ExtAudioFileRead,
    ExtAudioFileRef, ExtAudioFileSeek, ExtAudioFileSetProperty,
    kExtAudioFileProperty_ClientDataFormat, kExtAudioFileProperty_FileDataFormat,
    kExtAudioFileProperty_FileLengthFrames,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, kAudioFormatFlagIsFloat,
    kAudioFormatFlagIsPacked, kAudioFormatLinearPCM,
};
use objc2_core_foundation::CFURL;
use rodio::source::SeekError;
use rodio::{ChannelCount, SampleRate, Source};

use super::AudioError;

/// Frames decoded per read.
const CHUNK: usize = 4096;

struct File(ExtAudioFileRef);

// SAFETY: an ExtAudioFile may be used from any thread as long as it is used
// from one at a time, which `&mut` access guarantees.
unsafe impl Send for File {}

impl Drop for File {
    fn drop(&mut self) {
        // SAFETY: opened by ExtAudioFileOpenURL and disposed only here.
        unsafe { ExtAudioFileDispose(self.0) };
    }
}

fn check(status: i32, what: &str) -> Result<(), AudioError> {
    if status == 0 {
        Ok(())
    } else {
        Err(AudioError::new(format!(
            "{what} failed (OSStatus {status})"
        )))
    }
}

/// Interleaved f32 samples decoded by Core Audio.
pub(super) struct SystemSource {
    file: File,
    channels: ChannelCount,
    rate: SampleRate,
    frames: Option<u64>,
    buffer: Vec<f32>,
    read: usize,
    done: bool,
}

impl SystemSource {
    pub(super) fn open(path: &Path) -> Result<Self, AudioError> {
        let url = CFURL::from_file_path(path).ok_or_else(|| AudioError::new("bad file path"))?;
        let mut file: ExtAudioFileRef = std::ptr::null_mut();
        check(
            // SAFETY: `url` is a live file URL and `file` is a valid out pointer.
            unsafe { ExtAudioFileOpenURL(&url, NonNull::from(&mut file)) },
            "opening the audio file",
        )?;
        let file = File(file);

        let mut format = AudioStreamBasicDescription {
            mSampleRate: 0.0,
            mFormatID: 0,
            mFormatFlags: 0,
            mBytesPerPacket: 0,
            mFramesPerPacket: 0,
            mBytesPerFrame: 0,
            mChannelsPerFrame: 0,
            mBitsPerChannel: 0,
            mReserved: 0,
        };
        let mut size = saturate::<u32>(size_of::<AudioStreamBasicDescription>());
        check(
            // SAFETY: `file.0` is the open file; the property is an AudioStreamBasicDescription
            // of `size` bytes, which is what `format` is.
            unsafe {
                ExtAudioFileGetProperty(
                    file.0,
                    kExtAudioFileProperty_FileDataFormat,
                    NonNull::from(&mut size),
                    NonNull::from(&mut format).cast::<c_void>(),
                )
            },
            "reading the audio format",
        )?;
        let channels = u16::try_from(format.mChannelsPerFrame)
            .ok()
            .and_then(ChannelCount::new)
            .ok_or_else(|| AudioError::new("audio without channels"))?;
        let rate = SampleRate::new(saturate::<u32>(format.mSampleRate.round()))
            .ok_or_else(|| AudioError::new("audio without a sample rate"))?;

        // Decode to interleaved native-endian f32 at the file's own rate.
        let bytes_per_frame = 4 * format.mChannelsPerFrame;
        let client = AudioStreamBasicDescription {
            mSampleRate: format.mSampleRate,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: bytes_per_frame,
            mFramesPerPacket: 1,
            mBytesPerFrame: bytes_per_frame,
            mChannelsPerFrame: format.mChannelsPerFrame,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        check(
            // SAFETY: `file.0` is the open file; the property is an AudioStreamBasicDescription,
            // and `client` is one, alive for the call.
            unsafe {
                ExtAudioFileSetProperty(
                    file.0,
                    kExtAudioFileProperty_ClientDataFormat,
                    saturate::<u32>(size_of::<AudioStreamBasicDescription>()),
                    NonNull::from(&client).cast::<c_void>(),
                )
            },
            "choosing the decode format",
        )?;

        let mut frames: i64 = 0;
        let mut size = saturate::<u32>(size_of::<i64>());
        // SAFETY: the property is an SInt64.
        let length = unsafe {
            ExtAudioFileGetProperty(
                file.0,
                kExtAudioFileProperty_FileLengthFrames,
                NonNull::from(&mut size),
                NonNull::from(&mut frames).cast::<c_void>(),
            )
        };
        let frames = (length == 0 && frames > 0).then_some(saturate::<u64>(frames));

        let mut source = Self {
            file,
            channels,
            rate,
            frames,
            buffer: Vec::with_capacity(CHUNK * channels.get() as usize),
            read: 0,
            done: false,
        };
        // Fail now, not on the audio thread, when the codec can't be decoded.
        source.fill()?;
        if source.buffer.is_empty() {
            return Err(AudioError::new("the audio file is empty"));
        }
        Ok(source)
    }

    /// Decodes the next chunk into `buffer`; leaves it empty at the end.
    fn fill(&mut self) -> Result<(), AudioError> {
        let channels = self.channels.get() as usize;
        self.buffer.clear();
        self.buffer.resize(CHUNK * channels, 0.0);
        self.read = 0;
        let mut frames = saturate::<u32>(CHUNK);
        let mut list = AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [AudioBuffer {
                mNumberChannels: saturate::<u32>(channels),
                mDataByteSize: saturate::<u32>(self.buffer.len() * 4),
                mData: self.buffer.as_mut_ptr().cast::<c_void>(),
            }],
        };
        // SAFETY: the buffer list points at `buffer`, sized for `frames` frames.
        let status = unsafe {
            ExtAudioFileRead(
                self.file.0,
                NonNull::from(&mut frames),
                NonNull::from(&mut list),
            )
        };
        self.buffer.truncate(frames as usize * channels);
        if self.buffer.is_empty() {
            self.done = true;
        }
        check(status, "decoding audio")
    }
}

impl Iterator for SystemSource {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<Self::Item> {
        if self.read == self.buffer.len() {
            if self.done {
                return None;
            }
            if let Err(error) = self.fill() {
                log::warn!("{error}");
                self.done = true;
                return None;
            }
            if self.buffer.is_empty() {
                return None;
            }
        }
        let sample = self.buffer[self.read];
        self.read += 1;
        Some(sample)
    }
}

impl Source for SystemSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        self.channels
    }

    fn sample_rate(&self) -> SampleRate {
        self.rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.frames
            .map(|frames| Duration::from_secs_f64(frames as f64 / self.rate.get() as f64))
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let frame = saturate::<i64>(pos.as_secs_f64() * self.rate.get() as f64);
        let frame = match self.frames {
            Some(frames) => frame.min(saturate::<i64>(frames)),
            None => frame,
        };
        // SAFETY: the file is open.
        let status = unsafe { ExtAudioFileSeek(self.file.0, frame) };
        check(status, "seeking").map_err(|error| SeekError::Other(Arc::new(error)))?;
        self.buffer.clear();
        self.read = 0;
        self.done = false;
        Ok(())
    }
}
