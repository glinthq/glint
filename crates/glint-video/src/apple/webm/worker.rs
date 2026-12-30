//! The WebM decoding thread: demux ahead, decode video into the shared frame
//! queue, decode audio into the renderer, handle seeks.

use std::collections::VecDeque;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::time::Duration;

use glint_platform::num::saturate;
use objc2_av_foundation::AVQueuedSampleBufferRendering;

use super::super::error::PlayError;
use super::audio::AudioDecoder;
use super::video::{Decoded, VideoDecoder};
use super::{Renderer, Shared, Status};
use crate::Info;
use crate::bitstream::parse_vp9_keyframe;
use crate::codec::matroska_codec_name;
use crate::matroska::{Demuxer, Packet, Track, TrackKind};

/// Decoded frames kept ready for the main thread.
const MAX_FRAMES: usize = 6;
/// Compressed packets read ahead per track (soft and hard limits).
const VIDEO_AHEAD: usize = 24;
const AUDIO_AHEAD: usize = 48;
const VIDEO_AHEAD_MAX: usize = 300;
const AUDIO_AHEAD_MAX: usize = 600;
/// Audio queued before playback may start after opening or seeking.
const AUDIO_PRIME: i64 = 300_000_000;
/// How long to sleep while audio waits for room in the renderer, which does
/// not wake us.
const AUDIO_POLL: Duration = Duration::from_millis(5);
/// How long to sleep otherwise; the main thread wakes us when it takes a
/// frame, seeks or stops.
const IDLE: Duration = Duration::from_millis(250);
/// Packets to search for the first video keyframe before giving up.
const KEYFRAME_SEARCH: usize = 5000;
/// Video packets used to estimate the frame rate when the file has none.
const RATE_SAMPLES: usize = 12;

type Reader = BufReader<File>;

pub(crate) fn run(path: &Path, shared: &Shared, renderer: &Renderer) {
    match Worker::start(path, shared, renderer) {
        Ok(Some(mut worker)) => worker.run(),
        Ok(None) => {}
        Err(error) => shared.lock().status = Status::Failed(error.to_string()),
    }
}

struct Worker<'a> {
    shared: &'a Shared,
    renderer: &'a Renderer,
    demuxer: Demuxer<Reader>,
    video_track: u64,
    audio_track: Option<u64>,
    video: VideoDecoder,
    audio: Option<AudioDecoder>,
    audio_pre_roll: i64,
    video_packets: VecDeque<Packet>,
    audio_packets: VecDeque<Packet>,
    demux_done: bool,
    // Per generation (reset by every seek).
    generation: u64,
    /// Seek target; frames and audio before it are not shown.
    target: Option<i64>,
    /// After a seek, video packets are dropped until a keyframe.
    need_keyframe: bool,
    /// The newest decoded frame before `target`: shown if no frame lands
    /// exactly on the target.
    hold: Option<Decoded>,
    video_started: bool,
    audio_queued: i64,
    finished: bool,
    primed: bool,
}

/// Whether `packet` starts a decodable sequence.
fn is_keyframe(track: &Track, packet: &Packet) -> bool {
    if track.codec_id == "V_VP9" {
        // Trust the bitstream: some muxers flag every block.
        return parse_vp9_keyframe(&packet.data).is_some();
    }
    packet.keyframe
}

impl<'a> Worker<'a> {
    /// Opens and probes the file, then publishes `Info`. `Ok(None)` when the
    /// player was dropped meanwhile.
    fn start(
        path: &Path,
        shared: &'a Shared,
        renderer: &'a Renderer,
    ) -> Result<Option<Self>, PlayError> {
        let file = File::open(path).map_err(PlayError::Open)?;
        let reader = BufReader::with_capacity(256 * 1024, file);
        let mut demuxer = Demuxer::open(reader).map_err(PlayError::Container)?;

        let tracks = demuxer.tracks().to_vec();
        let pick = |kind: TrackKind| -> Option<Track> {
            let all: Vec<&Track> = tracks
                .iter()
                .filter(|t| t.kind == kind && t.enabled)
                .collect();
            all.iter()
                .find(|t| t.default)
                .or(all.first())
                .map(|t| (*t).clone())
        };
        let video_track = pick(TrackKind::Video).ok_or(PlayError::NoVideo)?;
        VideoDecoder::check_supported(&video_track)?;
        let audio_track = pick(TrackKind::Audio);
        let audio_codec = audio_track
            .as_ref()
            .map(|t| matroska_codec_name(&t.codec_id));
        let audio = audio_track
            .as_ref()
            .and_then(|track| AudioDecoder::new(track).ok());
        let audio_number = audio.as_ref().and(audio_track.as_ref()).map(|t| t.number);

        // Read up to the first video keyframe: the decoder is configured from it.
        let mut video_packets = VecDeque::new();
        let mut audio_packets = VecDeque::new();
        let mut keyframe = None;
        for _ in 0..KEYFRAME_SEARCH {
            let Some(packet) = demuxer.next_packet().map_err(PlayError::Read)? else {
                break;
            };
            if packet.track == video_track.number {
                if keyframe.is_none() && is_keyframe(&video_track, &packet) {
                    keyframe = Some(packet.data.clone());
                }
                if keyframe.is_some() {
                    video_packets.push_back(packet);
                }
            } else if Some(packet.track) == audio_number {
                audio_packets.push_back(packet);
            }
            if keyframe.is_some() && video_packets.len() >= RATE_SAMPLES {
                break;
            }
        }
        let keyframe = keyframe.ok_or(PlayError::NoKeyframe)?;
        let video = VideoDecoder::new(&video_track, &keyframe)?;

        // Seeking needs an index and the timeline needs a duration; files from
        // live recorders have neither, so scan them once.
        if !demuxer.has_index(video_track.number) || demuxer.duration().is_none() {
            demuxer
                .scan(video_track.number, || !shared.lock().stop)
                .map_err(PlayError::Read)?;
        }
        let duration = demuxer
            .duration()
            .or_else(|| video_packets.back().map(|p: &Packet| p.time))
            .unwrap_or(0)
            .max(0);
        let frame_rate = match video_track.default_duration {
            Some(nanos) => fps(1e9 / nanos as f64),
            None => estimate_frame_rate(&video_packets),
        };
        let (width, height) = video.display_size;
        let info = Info {
            width,
            height,
            duration: Duration::from_nanos(saturate::<u64>(duration)),
            frame_rate,
            has_audio: audio.is_some(),
            video_codec: video.codec.clone(),
            audio_codec,
        };
        {
            let mut state = shared.lock();
            if state.stop {
                return Ok(None);
            }
            state.status = Status::Ready(info);
        }
        Ok(Some(Self {
            shared,
            renderer,
            demuxer,
            video_track: video_track.number,
            audio_track: audio_number,
            video,
            audio,
            audio_pre_roll: audio_track
                .as_ref()
                .map_or(0, |t| saturate::<i64>(t.seek_pre_roll)),
            video_packets,
            audio_packets,
            demux_done: false,
            generation: 0,
            target: None,
            need_keyframe: false,
            hold: None,
            video_started: false,
            audio_queued: 0,
            finished: false,
            primed: false,
        }))
    }

    fn run(&mut self) {
        loop {
            {
                let mut state = self.shared.lock();
                if state.stop {
                    return;
                }
                if let Some(target) = state.seek.take() {
                    let generation = state.generation;
                    drop(state);
                    self.begin_seek(generation, target);
                    continue;
                }
            }
            let mut busy = false;
            if self.queued_frames() < MAX_FRAMES
                && let Some(packet) = self.video_packets.pop_front()
            {
                self.decode_video(&packet);
                busy = true;
            }
            if self.audio.is_some()
                && !self.audio_packets.is_empty()
                // SAFETY: plain property read (thread-safe by design).
                && unsafe { self.renderer.0.isReadyForMoreMediaData() }
                && let Some(packet) = self.audio_packets.pop_front()
            {
                self.decode_audio(&packet);
                busy = true;
            }
            if self.wants_packets() {
                self.read_packet();
                busy = true;
            }
            if self.demux_done
                && !self.finished
                && self.video_packets.is_empty()
                && self.audio_packets.is_empty()
            {
                self.finish();
            }
            self.update_primed();
            if !busy {
                let timeout = if self.audio_packets.is_empty() {
                    IDLE
                } else {
                    AUDIO_POLL
                };
                // Re-check under the lock so a wake-up between the checks above
                // and the wait is not lost.
                let state = self.shared.lock();
                let can_decode = state.frames.len() < MAX_FRAMES && !self.video_packets.is_empty();
                if !state.stop && state.seek.is_none() && !can_decode {
                    self.shared.wake.wait_timeout(state, timeout).ok();
                }
            }
        }
    }

    fn queued_frames(&self) -> usize {
        self.shared.lock().frames.len()
    }

    fn wants_packets(&self) -> bool {
        if self.demux_done {
            return false;
        }
        let video = self.video_packets.len();
        let audio = self.audio_packets.len();
        if video >= VIDEO_AHEAD_MAX || audio >= AUDIO_AHEAD_MAX {
            return false;
        }
        video < VIDEO_AHEAD || (self.audio.is_some() && audio < AUDIO_AHEAD)
    }

    fn read_packet(&mut self) {
        match self.demuxer.next_packet() {
            Ok(Some(packet)) => {
                if packet.track == self.video_track {
                    if self.need_keyframe {
                        let track = self
                            .demuxer
                            .tracks()
                            .iter()
                            .find(|t| t.number == self.video_track);
                        if !track.is_some_and(|track| is_keyframe(track, &packet)) {
                            return;
                        }
                        self.need_keyframe = false;
                    }
                    self.video_packets.push_back(packet);
                } else if Some(packet.track) == self.audio_track {
                    self.audio_packets.push_back(packet);
                }
            }
            // End of file, or a read error: play what we have.
            Ok(None) | Err(_) => self.demux_done = true,
        }
    }

    fn decode_video(&mut self, packet: &Packet) {
        // While seeking, a frame followed (in decode order) by a later frame
        // that is still before the target can never be shown: decode it
        // without producing an image. Correct with B-frames too, since the
        // frame shown at the target is the latest one before it.
        let superseded = self.target.is_some_and(|target| {
            self.video_packets
                .front()
                .is_some_and(|next| packet.time < next.time && next.time <= target)
        });
        for decoded in self.video.decode(&packet.data, packet.time, !superseded) {
            self.deliver(decoded);
        }
    }

    /// Queues a decoded frame for the main thread, keeping the frame that
    /// covers the seek target.
    fn deliver(&mut self, decoded: Decoded) {
        if let Some(target) = self.target {
            if decoded.time < target {
                self.hold = Some(decoded);
                return;
            }
            if let Some(hold) = self.hold.take()
                && decoded.time > target
            {
                self.push(hold);
            }
        }
        self.push(decoded);
    }

    fn push(&mut self, decoded: Decoded) {
        let mut state = self.shared.lock();
        if state.generation != self.generation || state.seek.is_some() {
            return;
        }
        // Keep time order (codecs with B-frames output in decode order).
        let index = state
            .frames
            .partition_point(|(time, _)| *time <= decoded.time);
        state.frames.insert(index, (decoded.time, decoded.frame));
        self.video_started = true;
    }

    fn decode_audio(&mut self, packet: &Packet) {
        let Some(audio) = &mut self.audio else { return };
        let Some(pcm) = audio.decode(&packet.data, packet.time) else {
            return;
        };
        let pcm = match self.target {
            Some(target) => match audio.trim_before(pcm, target) {
                Some(pcm) => pcm,
                None => return,
            },
            None => pcm,
        };
        let Ok(sample) = audio.sample_buffer(&pcm) else {
            return;
        };
        // SAFETY: enqueueing a valid LPCM sample buffer from the feeding thread.
        unsafe { self.renderer.0.enqueueSampleBuffer(&sample) };
        self.audio_queued += audio.duration(&pcm);
    }

    fn finish(&mut self) {
        self.finished = true;
        if let Some(hold) = self.hold.take() {
            self.push(hold);
        }
        let mut state = self.shared.lock();
        if state.generation == self.generation && state.seek.is_none() {
            state.finished = true;
        }
    }

    fn update_primed(&mut self) {
        if self.primed {
            return;
        }
        let video_ready = self.video_started || self.finished;
        let audio_ready = self.audio.is_none()
            || self.audio_queued >= AUDIO_PRIME
            || self.finished
            || (self.demux_done && self.audio_packets.is_empty());
        if video_ready && audio_ready {
            self.primed = true;
            let mut state = self.shared.lock();
            if state.generation == self.generation && state.seek.is_none() {
                state.primed = true;
            }
        }
    }

    fn begin_seek(&mut self, generation: u64, target: i64) {
        self.generation = generation;
        self.target = Some(target);
        // SAFETY: plain method call; the clock is stopped during a seek.
        unsafe { self.renderer.0.flush() };
        self.video_packets.clear();
        self.audio_packets.clear();
        self.video.flush();
        if let Some(audio) = &mut self.audio {
            audio.reset(target == 0);
        }
        // Start early enough for the audio decoder to settle (Opus pre-roll).
        let from = (target - self.audio_pre_roll).max(0);
        // A failed seek (I/O error) ends the stream: what was shown stays.
        self.demux_done = self.demuxer.seek(from, self.video_track).is_err();
        self.need_keyframe = true;
        self.hold = None;
        self.video_started = false;
        self.audio_queued = 0;
        self.finished = false;
        self.primed = false;
    }
}

/// Frame rate from the spacing of the first video packets.
fn estimate_frame_rate(packets: &VecDeque<Packet>) -> f32 {
    let mut times: Vec<i64> = packets.iter().map(|p| p.time).collect();
    times.sort_unstable();
    times.dedup();
    // The mean interval over the span: millisecond-rounded timestamps make
    // single intervals jitter (41/42 ms at 24 fps).
    let (Some(first), Some(last)) = (times.first(), times.last()) else {
        return 0.0;
    };
    if times.len() < 2 || last <= first {
        return 0.0;
    }
    let interval = (last - first) as f64 / (times.len() - 1) as f64;
    let rate = 1e9 / interval;
    // Snap to a common rate within the measurement's precision (timestamps
    // are usually whole milliseconds, so the span is known to about 1 ms).
    // Integer rates come first: 30 and 29.97 fps look the same over a few
    // millisecond-rounded frames.
    let tolerance = 1e6 / (last - first) as f64 + 0.001;
    let rate = [
        24.0, 25.0, 30.0, 48.0, 50.0, 60.0, 120.0, 23.976, 29.97, 59.94,
    ]
    .into_iter()
    .find(|common: &f64| (rate - common).abs() / common <= tolerance)
    .unwrap_or(rate);
    fps(rate)
}

/// Frames a second as [`Info`] holds them.
// A rate is a small number, and an `f32` keeps seven digits of it: 23.976 stays 23.976.
#[allow(clippy::cast_possible_truncation)]
fn fps(rate: f64) -> f32 {
    rate as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packets(times_ms: &[i64]) -> VecDeque<Packet> {
        times_ms
            .iter()
            .map(|ms| Packet {
                track: 1,
                time: ms * 1_000_000,
                duration: None,
                keyframe: false,
                data: vec![],
            })
            .collect()
    }

    #[test]
    fn frame_rate_from_millisecond_timestamps() {
        assert_eq!(
            estimate_frame_rate(&packets(&[0, 33, 67, 100, 133, 167])),
            30.0
        );
        assert_eq!(
            estimate_frame_rate(&packets(&[0, 42, 83, 125, 167, 208])),
            24.0
        );
        assert_eq!(estimate_frame_rate(&packets(&[0, 40, 80, 120])), 25.0);
        assert_eq!(estimate_frame_rate(&packets(&[0])), 0.0);
    }
}
