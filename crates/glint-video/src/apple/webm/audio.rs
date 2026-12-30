//! AudioToolbox decoding of Matroska audio tracks into interleaved 32-bit
//! float PCM, packaged as `CMSampleBuffer`s for `AVSampleBufferAudioRenderer`.

use std::ffi::c_void;
use std::ptr::{self, NonNull};

use glint_platform::num::saturate;
use objc2_audio_toolbox::{
    AudioConverterDispose, AudioConverterFillComplexBuffer, AudioConverterGetProperty,
    AudioConverterGetPropertyInfo, AudioConverterNew, AudioConverterRef, AudioConverterReset,
    AudioConverterSetProperty, kAudioConverterDecompressionMagicCookie,
    kAudioConverterOutputChannelLayout,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioChannelLayout, AudioStreamBasicDescription,
    AudioStreamPacketDescription, kAudioFormatAC3, kAudioFormatEnhancedAC3,
    kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked, kAudioFormatLinearPCM, kAudioFormatMPEG4AAC,
    kAudioFormatMPEGLayer3, kAudioFormatOpus,
};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{
    CMAudioFormatDescription, CMAudioFormatDescriptionCreate,
    CMAudioSampleBufferCreateReadyWithPacketDescriptions, CMSampleBuffer, CMTime,
};

use super::super::error::PlayError;
use super::video::block_buffer;
use crate::bitstream::{aac_config, aac_esds, opus_head};
use crate::codec::matroska_codec_name;
use crate::matroska::Track;

/// Status our input callback returns once it has handed over its packet.
const NO_MORE_INPUT: i32 = i32::from_be_bytes(*b"nmor");
/// Output frames per `AudioConverterFillComplexBuffer` call: more than any
/// supported codec produces per packet (Opus: 5760, Vorbis: 4096).
const CHUNK_FRAMES: u32 = 8192;
/// Matroska ID of Vorbis audio (AudioToolbox has a decoder on current macOS).
const VORBIS: u32 = u32::from_be_bytes(*b"vorb");

/// Decoded audio: interleaved float samples starting at `time` (ns).
pub(crate) struct Pcm {
    pub time: i64,
    pub samples: Vec<f32>,
}

pub(crate) struct AudioDecoder {
    converter: AudioConverterRef,
    format: CFRetained<CMAudioFormatDescription>,
    pub channels: u32,
    pub sample_rate: f64,
    /// Samples still to drop from the start of the stream (Opus pre-skip).
    skip: u64,
    pre_skip: u64,
    codec_delay: i64,
    /// Time of the next output sample, once known.
    next_time: Option<i64>,
}

// SAFETY: the converter and format description are only used from the thread
// that owns the decoder (the player's worker).
unsafe impl Send for AudioDecoder {}

impl AudioDecoder {
    /// Creates a decoder for `track`.
    pub fn new(track: &Track) -> Result<Self, PlayError> {
        let codec = matroska_codec_name(&track.codec_id);
        if track.encoded {
            return Err(PlayError::EncodedAudio { codec });
        }
        let params = track.audio.clone().unwrap_or_default();
        let mut rate = params
            .output_sampling_frequency
            .unwrap_or(params.sampling_frequency);
        let mut channels = params.channels.max(1);
        let mut cookie: Option<Vec<u8>> = None;
        let mut pre_skip = 0u64;
        let (format_id, frames_per_packet) = match track.codec_id.as_str() {
            "A_OPUS" => {
                if let Some((head_channels, skip)) = opus_head(&track.codec_private) {
                    channels = head_channels.max(1);
                    pre_skip = u64::from(skip);
                }
                rate = 48000.0;
                if channels > 2 {
                    cookie = Some(track.codec_private.clone());
                }
                (kAudioFormatOpus, 960)
            }
            "A_VORBIS" => {
                cookie = Some(track.codec_private.clone());
                (VORBIS, 0)
            }
            id if id.starts_with("A_AAC") => {
                if let Some((asc_rate, asc_channels)) = aac_config(&track.codec_private) {
                    rate = f64::from(asc_rate);
                    if asc_channels > 0 {
                        channels = asc_channels;
                    }
                }
                cookie = Some(aac_esds(&track.codec_private));
                (kAudioFormatMPEG4AAC, 1024)
            }
            "A_MPEG/L3" => (kAudioFormatMPEGLayer3, 1152),
            "A_AC3" => (kAudioFormatAC3, 1536),
            "A_EAC3" => (kAudioFormatEnhancedAC3, 1536),
            _ => return Err(PlayError::AudioCodec { codec }),
        };
        if !(rate.is_finite() && rate > 0.0) {
            return Err(PlayError::NoSampleRate { codec });
        }
        let input = AudioStreamBasicDescription {
            mSampleRate: rate,
            mFormatID: format_id,
            mFormatFlags: 0,
            mBytesPerPacket: 0,
            mFramesPerPacket: frames_per_packet,
            mBytesPerFrame: 0,
            mChannelsPerFrame: channels,
            mBitsPerChannel: 0,
            mReserved: 0,
        };
        let output = pcm_format(rate, channels);
        let mut converter: AudioConverterRef = ptr::null_mut();
        // SAFETY: valid descriptions; `converter` receives the new object.
        let status = unsafe {
            AudioConverterNew(
                NonNull::from(&input),
                NonNull::from(&output),
                NonNull::from(&mut converter),
            )
        };
        if status != 0 || converter.is_null() {
            return Err(PlayError::AudioDecoder { codec, status });
        }
        if let Some(cookie) = cookie.filter(|cookie| !cookie.is_empty()) {
            // SAFETY: the cookie bytes outlive the call, which copies them.
            let status = unsafe {
                AudioConverterSetProperty(
                    converter,
                    kAudioConverterDecompressionMagicCookie,
                    saturate::<u32>(cookie.len()),
                    NonNull::new_unchecked(cookie.as_ptr().cast_mut().cast()),
                )
            };
            if status != 0 {
                // SAFETY: we own the converter.
                unsafe { AudioConverterDispose(converter) };
                return Err(PlayError::AudioConfiguration { codec, status });
            }
        }
        let layout = output_channel_layout(converter);
        let format = match audio_format(&output, layout.as_ref()) {
            Ok(format) => format,
            Err(status) => {
                // SAFETY: we own the converter.
                unsafe { AudioConverterDispose(converter) };
                return Err(PlayError::AudioFormat { codec, status });
            }
        };
        Ok(Self {
            converter,
            format,
            channels,
            sample_rate: rate,
            skip: pre_skip,
            pre_skip,
            codec_delay: saturate::<i64>(track.codec_delay),
            next_time: None,
        })
    }

    /// Forgets the decoder state (after a seek): the next packet starts a new
    /// timeline. `from_start` re-arms the stream's pre-skip.
    pub fn reset(&mut self, from_start: bool) {
        // SAFETY: we own the converter.
        unsafe { AudioConverterReset(self.converter) };
        self.next_time = None;
        self.skip = if from_start { self.pre_skip } else { 0 };
    }

    /// Decodes one packet (`time` in ns). Returns the PCM it produced, if any.
    pub fn decode(&mut self, data: &[u8], time: i64) -> Option<Pcm> {
        if data.is_empty() {
            return None;
        }
        let start_time = time - self.codec_delay;
        let channels = self.channels as usize;
        let mut input = Input {
            data: data.as_ptr(),
            len: saturate::<u32>(data.len()),
            channels: self.channels,
            description: AudioStreamPacketDescription {
                mStartOffset: 0,
                mVariableFramesInPacket: 0,
                mDataByteSize: saturate::<u32>(data.len()),
            },
            consumed: false,
        };
        let mut samples: Vec<f32> = Vec::new();
        loop {
            let offset = samples.len();
            samples.resize(offset + CHUNK_FRAMES as usize * channels, 0.0);
            let mut list = AudioBufferList {
                mNumberBuffers: 1,
                mBuffers: [AudioBuffer {
                    mNumberChannels: self.channels,
                    mDataByteSize: saturate::<u32>(CHUNK_FRAMES as usize * channels * 4),
                    mData: samples[offset..].as_mut_ptr().cast(),
                }],
            };
            let mut frames = CHUNK_FRAMES;
            // SAFETY: `list` points into `samples`, sized for `frames` frames;
            // `input` outlives the call.
            let status = unsafe {
                AudioConverterFillComplexBuffer(
                    self.converter,
                    Some(supply_packet),
                    (&mut input as *mut Input).cast(),
                    NonNull::from(&mut frames),
                    NonNull::from(&mut list),
                    ptr::null_mut(),
                )
            };
            samples.truncate(offset + frames as usize * channels);
            if status == NO_MORE_INPUT || frames == 0 {
                break;
            }
            if status != 0 {
                // A damaged packet: drop it, keep the stream going.
                self.reset(false);
                return None;
            }
        }
        // Drop the stream's leading pre-skip samples.
        let mut frames = (samples.len() / channels) as u64;
        let mut skipped = 0;
        if self.skip > 0 {
            skipped = self.skip.min(frames);
            self.skip -= skipped;
            samples.drain(..saturate::<usize>(skipped) * channels);
            frames -= skipped;
        }
        let nanos_per_frame = 1e9 / self.sample_rate;
        // Keep a gapless timeline; resync only on a real discontinuity.
        let expected = start_time + saturate::<i64>(skipped as f64 * nanos_per_frame);
        let time = match self.next_time {
            Some(next) if (next - expected).abs() < 200_000_000 => next,
            _ => expected,
        };
        self.next_time = Some(time + saturate::<i64>(frames as f64 * nanos_per_frame));
        if frames == 0 {
            return None;
        }
        Some(Pcm { time, samples })
    }

    /// Duration of `pcm` in nanoseconds.
    pub fn duration(&self, pcm: &Pcm) -> i64 {
        let frames = pcm.samples.len() / self.channels as usize;
        saturate::<i64>(frames as f64 * 1e9 / self.sample_rate)
    }

    /// Drops the samples of `pcm` before `time`; `None` if nothing is left.
    pub fn trim_before(&self, mut pcm: Pcm, time: i64) -> Option<Pcm> {
        if pcm.time >= time {
            return Some(pcm);
        }
        let channels = self.channels as usize;
        let frames = pcm.samples.len() / channels;
        let drop = saturate::<usize>((((time - pcm.time) as f64) * self.sample_rate / 1e9).round());
        if drop >= frames {
            return None;
        }
        pcm.samples.drain(..drop * channels);
        pcm.time += saturate::<i64>(drop as f64 * 1e9 / self.sample_rate);
        Some(pcm)
    }

    /// Packages `pcm` for the audio renderer.
    pub fn sample_buffer(&self, pcm: &Pcm) -> Result<CFRetained<CMSampleBuffer>, i32> {
        // SAFETY: f32 has no padding; viewing it as bytes is sound.
        let bytes = unsafe {
            std::slice::from_raw_parts(pcm.samples.as_ptr().cast::<u8>(), pcm.samples.len() * 4)
        };
        let block = block_buffer(bytes)?;
        let frames = saturate::<isize>(pcm.samples.len() / self.channels as usize);
        let mut sample: *mut CMSampleBuffer = ptr::null_mut();
        // SAFETY: valid arguments; LPCM needs no packet descriptions; `sample`
        // receives a +1 reference on success.
        let status = unsafe {
            CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                None,
                &block,
                &self.format,
                frames,
                CMTime::new(pcm.time, 1_000_000_000),
                ptr::null(),
                NonNull::from(&mut sample),
            )
        };
        match NonNull::new(sample) {
            // SAFETY: created with a +1 retain count.
            Some(sample) if status == 0 => Ok(unsafe { CFRetained::from_raw(sample) }),
            _ => Err(status),
        }
    }
}

impl Drop for AudioDecoder {
    fn drop(&mut self) {
        // SAFETY: we own the converter.
        unsafe { AudioConverterDispose(self.converter) };
    }
}

/// Interleaved 32-bit float PCM.
fn pcm_format(rate: f64, channels: u32) -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mSampleRate: rate,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
        mBytesPerPacket: 4 * channels,
        mFramesPerPacket: 1,
        mBytesPerFrame: 4 * channels,
        mChannelsPerFrame: channels,
        mBitsPerChannel: 32,
        mReserved: 0,
    }
}

/// The decoder's output channel layout (an `AudioChannelLayout`, stored in
/// `u32`s for alignment, and its size in bytes), so multichannel audio reaches
/// the right speakers.
fn output_channel_layout(converter: AudioConverterRef) -> Option<(Vec<u32>, usize)> {
    let mut size = 0u32;
    // SAFETY: valid converter; out-pointers are ours.
    let status = unsafe {
        AudioConverterGetPropertyInfo(
            converter,
            kAudioConverterOutputChannelLayout,
            &mut size,
            ptr::null_mut(),
        )
    };
    if status != 0 || (size as usize) < std::mem::size_of::<AudioChannelLayout>() {
        return None;
    }
    let mut storage = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: `storage` holds at least `size` bytes.
    let status = unsafe {
        AudioConverterGetProperty(
            converter,
            kAudioConverterOutputChannelLayout,
            NonNull::from(&mut size),
            NonNull::new_unchecked(storage.as_mut_ptr().cast()),
        )
    };
    (status == 0).then_some((storage, size as usize))
}

fn audio_format(
    pcm: &AudioStreamBasicDescription,
    layout: Option<&(Vec<u32>, usize)>,
) -> Result<CFRetained<CMAudioFormatDescription>, i32> {
    let (layout_size, layout_ptr) = match layout {
        Some((storage, size)) => (*size, storage.as_ptr().cast::<AudioChannelLayout>()),
        None => (0, ptr::null()),
    };
    let mut format: *const CMAudioFormatDescription = ptr::null();
    // SAFETY: valid description and layout (or none), no cookie; `format`
    // receives a +1 reference on success.
    let status = unsafe {
        CMAudioFormatDescriptionCreate(
            None,
            NonNull::from(pcm),
            layout_size,
            layout_ptr,
            0,
            ptr::null(),
            None,
            NonNull::from(&mut format),
        )
    };
    match NonNull::new(format.cast_mut()) {
        // SAFETY: created with a +1 retain count.
        Some(format) if status == 0 => Ok(unsafe { CFRetained::from_raw(format) }),
        _ => Err(status),
    }
}

/// The one packet `AudioConverterFillComplexBuffer` may pull.
struct Input {
    data: *const u8,
    len: u32,
    channels: u32,
    description: AudioStreamPacketDescription,
    consumed: bool,
}

unsafe extern "C-unwind" fn supply_packet(
    _converter: AudioConverterRef,
    packets: NonNull<u32>,
    data: NonNull<AudioBufferList>,
    descriptions: *mut *mut AudioStreamPacketDescription,
    user: *mut c_void,
) -> i32 {
    // SAFETY: `user` is the `Input` passed to FillComplexBuffer, alive for the
    // call; the out-pointers are provided by AudioToolbox.
    unsafe {
        let input = &mut *user.cast::<Input>();
        if input.consumed {
            *packets.as_ptr() = 0;
            return NO_MORE_INPUT;
        }
        let list = &mut *data.as_ptr();
        list.mNumberBuffers = 1;
        list.mBuffers[0] = AudioBuffer {
            mNumberChannels: input.channels,
            mDataByteSize: input.len,
            mData: input.data.cast_mut().cast(),
        };
        *packets.as_ptr() = 1;
        if !descriptions.is_null() {
            *descriptions = &mut input.description;
        }
        input.consumed = true;
        0
    }
}
