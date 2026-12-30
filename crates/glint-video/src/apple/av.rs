//! AVFoundation backend: `AVPlayer` plays (and outputs audio), an
//! `AVPlayerItemVideoOutput` hands out `'420f'` pixel buffers.
//!
//! Everything is polled from the main thread; there is no KVO. AVFoundation
//! updates the item's status through the main run loop, which the UI keeps
//! spinning.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::ptr;
use std::time::Duration;

use glint_platform::num::saturate;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker};
use objc2_av_foundation::{
    AVAsset, AVAssetTrack, AVMediaType, AVMediaTypeAudio, AVMediaTypeVideo, AVPlayer,
    AVPlayerActionAtItemEnd, AVPlayerItem, AVPlayerItemStatus, AVPlayerItemVideoOutput,
    AVVideoColorPrimaries_ITU_R_709_2, AVVideoColorPrimariesKey, AVVideoColorPropertiesKey,
    AVVideoComposition, AVVideoTransferFunction_ITU_R_709_2, AVVideoTransferFunctionKey,
    AVVideoYCbCrMatrix_ITU_R_601_4, AVVideoYCbCrMatrixKey,
};
use objc2_core_foundation::{CFRetained, CGAffineTransform};
use objc2_core_media::{
    CMFormatDescription, CMTime, CMVideoFormatDescriptionGetDimensions, kCMMediaType_Video,
    kCMTimeZero,
};
use objc2_core_video::{CVPixelBufferGetHeight, CVPixelBufferGetWidth};
use objc2_foundation::{NSDictionary, NSString, NSURL};

use super::error::PlayError;
use super::util::{
    cmtime_from_duration, cmtime_is_numeric, duration_from_cmtime, error_message,
    surface_pixel_buffer_attributes,
};
use crate::codec::fourcc_name;
use crate::{Error, Frame, Info, State};

/// Positions within this distance of the duration count as "at the end".
const END_TOLERANCE: Duration = Duration::from_millis(1);

enum Status {
    Loading,
    Ready(Info),
    Failed(String),
}

pub(crate) struct AvPlayer {
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    output: Retained<AVPlayerItemVideoOutput>,
    status: RefCell<Status>,
    /// The user wants playback to run (it may still be loading).
    playing: Cell<bool>,
    ended: Cell<bool>,
    looping: Cell<bool>,
    /// Frame size when a video composition renders the frames (rotated or
    /// non-square-pixel video); frames of any other size were decoded before
    /// the composition took effect and are skipped.
    composed_size: Cell<Option<(usize, usize)>>,
    last_frame: Option<Frame>,
}

impl AvPlayer {
    pub(crate) fn open(path: &Path) -> Result<Self, Error> {
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| Error::new("glint-video: open the player on the main thread"))?;
        let url = NSURL::from_file_path(path)
            .ok_or_else(|| Error::new(format!("Invalid file path: {}", path.display())))?;
        let settings = output_settings();
        // SAFETY: plain AVFoundation object construction on the main thread; the
        // settings hold CoreVideo / AVVideoSettings keys with matching value types.
        unsafe {
            let item = AVPlayerItem::playerItemWithURL(&url, mtm);
            let output = AVPlayerItemVideoOutput::initWithOutputSettings(
                AVPlayerItemVideoOutput::alloc(),
                Some(&settings),
            );
            // Nobody else renders this player, so skip the player's own rendering.
            output.setSuppressesPlayerRendering(true);
            item.addOutput(&output);
            let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
            // A local file never stalls; start immediately on play().
            player.setAutomaticallyWaitsToMinimizeStalling(false);
            player.setActionAtItemEnd(AVPlayerActionAtItemEnd::Pause);
            Ok(Self {
                player,
                item,
                output,
                status: RefCell::new(Status::Loading),
                playing: Cell::new(false),
                ended: Cell::new(false),
                looping: Cell::new(false),
                composed_size: Cell::new(None),
                last_frame: None,
            })
        }
    }

    /// Advances the state machine: loading -> ready/failed, end of playback.
    fn poll(&self) {
        if matches!(*self.status.borrow(), Status::Loading) {
            // SAFETY: status/error are plain property reads on the main thread.
            let status = unsafe { self.item.status() };
            if status == AVPlayerItemStatus::ReadyToPlay {
                let next = match self.read_info() {
                    Ok(info) => Status::Ready(info),
                    Err(error) => Status::Failed(error.to_string()),
                };
                if matches!(next, Status::Failed(_)) {
                    // SAFETY: plain method call.
                    unsafe { self.player.pause() };
                    self.playing.set(false);
                }
                *self.status.borrow_mut() = next;
            } else if status == AVPlayerItemStatus::Failed {
                // SAFETY: plain property read.
                let message = unsafe { self.item.error() }
                    .map(|error| error_message(&error))
                    .unwrap_or_else(|| "The file cannot be played".to_owned());
                *self.status.borrow_mut() = Status::Failed(message);
                self.playing.set(false);
            }
            return;
        }
        let duration = match &*self.status.borrow() {
            Status::Ready(info) => info.duration,
            _ => return,
        };
        if !self.playing.get() {
            return;
        }
        // SAFETY: plain property reads.
        let (rate, now) = unsafe { (self.player.rate(), self.item.currentTime()) };
        // The player pauses itself (rate 0) at the end of the item.
        let at_end = duration_from_cmtime(now) + END_TOLERANCE >= duration;
        if rate == 0.0 && at_end {
            if self.looping.get() {
                self.seek_to(Duration::ZERO);
                // SAFETY: plain method call.
                unsafe { self.player.play() };
            } else {
                self.playing.set(false);
                self.ended.set(true);
            }
        }
    }

    /// Reads [`Info`] once the item is ready.
    fn read_info(&self) -> Result<Info, PlayError> {
        // SAFETY: the item is ready, so the asset's tracks are loaded and these
        // synchronous property reads do not block. All on the main thread.
        unsafe {
            let asset: Retained<AVAsset> = self.item.asset();
            let video_type = AVMediaTypeVideo.ok_or(PlayError::NoAvFoundation)?;
            let audio_type = AVMediaTypeAudio.ok_or(PlayError::NoAvFoundation)?;
            let tracks: Vec<Retained<AVAssetTrack>> = self
                .item
                .tracks()
                .iter()
                .filter_map(|track| track.assetTrack())
                .collect();
            let first_of = |media_type: &AVMediaType| {
                tracks
                    .iter()
                    .find(|track| &*track.mediaType() == media_type)
                    .cloned()
            };
            let video = first_of(video_type).ok_or(PlayError::NoVideo)?;
            let (video_codec, coded_size) = track_format(&video);
            if !video.isPlayable() {
                return Err(PlayError::CannotPlay { codec: video_codec });
            }
            // naturalSize already applies pixel aspect ratio and clean aperture.
            let natural = video.naturalSize();
            let transform = video.preferredTransform();
            let (width, height) = transformed_size(natural.width, natural.height, &transform);
            let natural_px = (
                saturate::<u32>(natural.width.round()),
                saturate::<u32>(natural.height.round()),
            );
            let anamorphic = coded_size.is_some_and(|coded| coded != natural_px);
            if !is_identity_rotation(&transform) || anamorphic {
                // AVPlayerItemVideoOutput hands out frames as stored. A video
                // composition renders them upright and with square pixels, so
                // frames come out exactly `width` x `height`.
                #[allow(deprecated)]
                let composition = AVVideoComposition::videoCompositionWithPropertiesOfAsset(&asset);
                self.item.setVideoComposition(Some(&composition));
                self.composed_size
                    .set(Some((width as usize, height as usize)));
                // A frame may already have been decoded without the composition;
                // re-render the current one through it.
                self.player.seekToTime_toleranceBefore_toleranceAfter(
                    self.item.currentTime(),
                    kCMTimeZero,
                    kCMTimeZero,
                );
            }
            let audio = first_of(audio_type);
            let audio_codec = audio.as_ref().map(|track| track_format(track).0);
            let has_audio = audio.as_ref().is_some_and(|track| track.isPlayable());
            let mut duration = self.item.duration();
            if !cmtime_is_numeric(duration) {
                duration = asset.duration();
            }
            Ok(Info {
                width,
                height,
                duration: duration_from_cmtime(duration),
                frame_rate: video.nominalFrameRate(),
                has_audio,
                video_codec,
                audio_codec,
            })
        }
    }

    fn duration(&self) -> Option<Duration> {
        match &*self.status.borrow() {
            Status::Ready(info) => Some(info.duration),
            _ => None,
        }
    }

    fn seek_to(&self, to: Duration) {
        let to = self.duration().map_or(to, |duration| to.min(duration));
        // SAFETY: plain method call; zero tolerances ask for an exact seek.
        unsafe {
            self.player.seekToTime_toleranceBefore_toleranceAfter(
                cmtime_from_duration(to),
                kCMTimeZero,
                kCMTimeZero,
            );
        }
    }

    pub(crate) fn state(&self) -> State {
        self.poll();
        match &*self.status.borrow() {
            Status::Loading => State::Loading,
            Status::Ready(_) => State::Ready,
            Status::Failed(message) => State::Failed(message.clone()),
        }
    }

    pub(crate) fn info(&self) -> Option<Info> {
        self.poll();
        match &*self.status.borrow() {
            Status::Ready(info) => Some(info.clone()),
            _ => None,
        }
    }

    pub(crate) fn play(&self) {
        self.poll();
        if matches!(*self.status.borrow(), Status::Failed(_)) {
            return;
        }
        let restart = self.ended.get()
            || self
                .duration()
                .is_some_and(|duration| self.position() + END_TOLERANCE >= duration);
        if restart {
            self.seek_to(Duration::ZERO);
        }
        self.ended.set(false);
        self.playing.set(true);
        // SAFETY: plain method call; before the item is ready the player starts
        // as soon as it is.
        unsafe { self.player.play() };
    }

    pub(crate) fn pause(&self) {
        self.playing.set(false);
        // SAFETY: plain method call.
        unsafe { self.player.pause() };
    }

    pub(crate) fn is_playing(&self) -> bool {
        self.poll();
        self.playing.get()
    }

    pub(crate) fn ended(&self) -> bool {
        self.poll();
        self.ended.get()
    }

    pub(crate) fn seek(&self, to: Duration) {
        self.ended.set(false);
        self.seek_to(to);
    }

    pub(crate) fn position(&self) -> Duration {
        // SAFETY: plain property read.
        let now = duration_from_cmtime(unsafe { self.item.currentTime() });
        self.duration().map_or(now, |duration| now.min(duration))
    }

    pub(crate) fn set_volume(&self, volume: f32) {
        // SAFETY: plain property write.
        unsafe { self.player.setVolume(volume) };
    }

    pub(crate) fn volume(&self) -> f32 {
        // SAFETY: plain property read.
        unsafe { self.player.volume() }
    }

    pub(crate) fn set_muted(&self, muted: bool) {
        // SAFETY: plain property write.
        unsafe { self.player.setMuted(muted) };
    }

    pub(crate) fn muted(&self) -> bool {
        // SAFETY: plain property read.
        unsafe { self.player.isMuted() }
    }

    pub(crate) fn set_looping(&self, looping: bool) {
        self.looping.set(looping);
    }

    pub(crate) fn looping(&self) -> bool {
        self.looping.get()
    }

    pub(crate) fn frame(&mut self) -> Option<Frame> {
        self.poll();
        if matches!(*self.status.borrow(), Status::Ready(_)) {
            // SAFETY: the output belongs to our item; a null display-time pointer
            // is allowed. The returned buffer is +1 (copy rule) and owned by us.
            unsafe {
                let now: CMTime = self.item.currentTime();
                if self.output.hasNewPixelBufferForItemTime(now)
                    && let Some(buffer) = self
                        .output
                        .copyPixelBufferForItemTime_itemTimeForDisplay(now, ptr::null_mut())
                {
                    let size = (
                        CVPixelBufferGetWidth(&buffer),
                        CVPixelBufferGetHeight(&buffer),
                    );
                    if self
                        .composed_size
                        .get()
                        .is_none_or(|composed| composed == size)
                    {
                        self.last_frame = Some(CFRetained::from(buffer));
                    }
                }
            }
        }
        self.last_frame.clone()
    }
}

impl Drop for AvPlayer {
    fn drop(&mut self) {
        // SAFETY: plain method calls on objects we own, on the main thread.
        unsafe {
            self.player.pause();
            self.item.removeOutput(&self.output);
            self.player.replaceCurrentItemWithPlayerItem(None);
        }
    }
}

/// Video output settings: GPUI-drawable pixel buffers (see
/// [`surface_pixel_buffer_attributes`]) in the colour encoding GPUI's shader
/// assumes: GPUI converts YCbCr with the full-range BT.601 matrix whatever the
/// buffer says, so AVFoundation converts to BT.601 YCbCr with BT.709
/// primaries and transfer (the sRGB gamut). Without this, HD video (BT.709)
/// shows visibly shifted colours.
fn output_settings() -> Retained<NSDictionary<NSString, AnyObject>> {
    let (keys, mut values) = surface_pixel_buffer_attributes(None).to_vecs();
    let mut keys: Vec<&NSString> = keys.iter().map(|key| &**key).collect();
    // SAFETY: framework constants.
    let colour = unsafe {
        (
            AVVideoColorPropertiesKey,
            AVVideoColorPrimariesKey,
            AVVideoColorPrimaries_ITU_R_709_2,
            AVVideoTransferFunctionKey,
            AVVideoTransferFunction_ITU_R_709_2,
            AVVideoYCbCrMatrixKey,
            AVVideoYCbCrMatrix_ITU_R_601_4,
        )
    };
    if let (
        Some(colour_key),
        Some(primaries_key),
        Some(primaries),
        Some(transfer_key),
        Some(transfer),
        Some(matrix_key),
        Some(matrix),
    ) = colour
    {
        let properties = NSDictionary::<NSString, AnyObject>::from_slices(
            &[primaries_key, transfer_key, matrix_key],
            &[primaries.as_ref(), transfer.as_ref(), matrix.as_ref()],
        );
        keys.push(colour_key);
        values.push(properties.into());
    }
    let values: Vec<&AnyObject> = values.iter().map(|value| &**value).collect();
    NSDictionary::from_slices(&keys, &values)
}

/// Codec name of a track's first format description and, for video, its coded
/// size in pixels (before pixel aspect ratio and clean aperture).
///
/// # Safety
/// Main thread; the track's format descriptions must be loaded.
unsafe fn track_format(track: &AVAssetTrack) -> (String, Option<(u32, u32)>) {
    // SAFETY: (caller) loaded track. The array holds CMFormatDescriptionRefs;
    // the dimensions getter is only used on video descriptions.
    unsafe {
        let descriptions = track.formatDescriptions();
        let Some(first) = descriptions.firstObject() else {
            return ("Unknown".to_owned(), None);
        };
        let description = &*(Retained::as_ptr(&first).cast::<CMFormatDescription>());
        let name = fourcc_name(description.media_sub_type());
        let coded = (description.media_type() == kCMMediaType_Video).then(|| {
            let dimensions = CMVideoFormatDescriptionGetDimensions(description);
            (
                saturate::<u32>(dimensions.width.max(0)),
                saturate::<u32>(dimensions.height.max(0)),
            )
        });
        (name, coded)
    }
}

/// Size of a `width` x `height` frame after `transform` (rotation/flip),
/// rounded to whole pixels.
fn transformed_size(width: f64, height: f64, transform: &CGAffineTransform) -> (u32, u32) {
    let w = (transform.a * width + transform.c * height).abs();
    let h = (transform.b * width + transform.d * height).abs();
    (saturate::<u32>(w.round()), saturate::<u32>(h.round()))
}

/// Whether `transform` leaves the picture as stored (ignoring translation).
fn is_identity_rotation(transform: &CGAffineTransform) -> bool {
    const EPS: f64 = 1e-6;
    (transform.a - 1.0).abs() < EPS
        && transform.b.abs() < EPS
        && transform.c.abs() < EPS
        && (transform.d - 1.0).abs() < EPS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transform(a: f64, b: f64, c: f64, d: f64) -> CGAffineTransform {
        CGAffineTransform {
            a,
            b,
            c,
            d,
            tx: 0.0,
            ty: 0.0,
        }
    }

    #[test]
    fn rotation_swaps_the_display_size() {
        let identity = transform(1.0, 0.0, 0.0, 1.0);
        assert_eq!(transformed_size(1920.0, 1080.0, &identity), (1920, 1080));
        assert!(is_identity_rotation(&identity));

        let quarter_turn = transform(0.0, 1.0, -1.0, 0.0);
        assert_eq!(
            transformed_size(1920.0, 1080.0, &quarter_turn),
            (1080, 1920)
        );
        assert!(!is_identity_rotation(&quarter_turn));

        let half_turn = transform(-1.0, 0.0, 0.0, -1.0);
        assert_eq!(transformed_size(640.0, 360.0, &half_turn), (640, 360));
        assert!(!is_identity_rotation(&half_turn));
    }
}
