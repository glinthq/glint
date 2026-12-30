//! Small helpers shared by the macOS backends.

use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFDictionary, CFString};
use objc2_core_media::CMTime;
use objc2_core_video::{
    kCVPixelBufferHeightKey, kCVPixelBufferIOSurfacePropertiesKey,
    kCVPixelBufferMetalCompatibilityKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
    kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
};
use objc2_foundation::{NSDictionary, NSError, NSNumber, NSString};

/// Timescale for times we create: nanoseconds, so `Duration`s convert exactly.
pub(crate) const NANOS_TIMESCALE: i32 = 1_000_000_000;

/// `CMTime` -> `Duration`; invalid, indefinite and negative times become zero.
pub(crate) fn duration_from_cmtime(time: CMTime) -> Duration {
    // SAFETY: CMTimeGetSeconds is a pure function of the struct.
    let seconds = unsafe { time.seconds() };
    if seconds.is_finite() && seconds > 0.0 {
        Duration::from_secs_f64(seconds)
    } else {
        Duration::ZERO
    }
}

/// Whether `time` is a numeric (valid, finite) time.
pub(crate) fn cmtime_is_numeric(time: CMTime) -> bool {
    // SAFETY: CMTimeGetSeconds is a pure function of the struct.
    unsafe { time.seconds() }.is_finite()
}

/// `Duration` -> `CMTime` in nanoseconds (saturating at ~292 years).
pub(crate) fn cmtime_from_duration(duration: Duration) -> CMTime {
    let nanos = i64::try_from(duration.as_nanos()).unwrap_or(i64::MAX);
    // SAFETY: CMTimeMake is a pure constructor.
    unsafe { CMTime::new(nanos, NANOS_TIMESCALE) }
}

/// Views a CoreFoundation string as the toll-free bridged `NSString`.
pub(crate) fn ns_string(string: &CFString) -> &NSString {
    // SAFETY: CFString and NSString are toll-free bridged.
    unsafe { &*(string as *const CFString).cast::<NSString>() }
}

/// Views an `NSDictionary` as the toll-free bridged `CFDictionary`.
pub(crate) fn cf_dictionary<K: objc2::Message, V: objc2::Message>(
    dictionary: &NSDictionary<K, V>,
) -> &CFDictionary {
    // SAFETY: NSDictionary and CFDictionary are toll-free bridged.
    unsafe { &*(dictionary as *const NSDictionary<K, V>).cast::<CFDictionary>() }
}

/// Pixel buffer attributes for frames GPUI can draw: `'420f'`, IOSurface-backed,
/// Metal-compatible; optionally of a given size (decoders scale to it).
pub(crate) fn surface_pixel_buffer_attributes(
    size: Option<(u32, u32)>,
) -> Retained<NSDictionary<NSString, AnyObject>> {
    // SAFETY: the CoreVideo keys are immutable framework constants.
    let (format_key, metal_key, iosurface_key, width_key, height_key) = unsafe {
        (
            ns_string(kCVPixelBufferPixelFormatTypeKey),
            ns_string(kCVPixelBufferMetalCompatibilityKey),
            ns_string(kCVPixelBufferIOSurfacePropertiesKey),
            ns_string(kCVPixelBufferWidthKey),
            ns_string(kCVPixelBufferHeightKey),
        )
    };
    let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange);
    let metal = NSNumber::new_bool(true);
    let iosurface = NSDictionary::<NSString, AnyObject>::new();
    let mut keys = vec![format_key, metal_key, iosurface_key];
    let mut values: Vec<Retained<AnyObject>> = vec![format.into(), metal.into(), iosurface.into()];
    if let Some((width, height)) = size {
        keys.extend([width_key, height_key]);
        values.extend([
            NSNumber::new_u32(width).into(),
            NSNumber::new_u32(height).into(),
        ]);
    }
    let values: Vec<&AnyObject> = values.iter().map(|value| &**value).collect();
    NSDictionary::from_slices(&keys, &values)
}

/// A user-facing message for an `NSError`: its description plus the failure
/// reason when that adds something.
pub(crate) fn error_message(error: &NSError) -> String {
    let description = error.localizedDescription().to_string();
    let reason = error
        .localizedFailureReason()
        .map(|reason| reason.to_string())
        .filter(|reason| !reason.is_empty() && *reason != description);
    match reason {
        Some(reason) => format!("{description}: {reason}"),
        None => description,
    }
}

/// Four-character code as text, for messages.
pub(crate) fn fourcc_text(code: u32) -> String {
    code.to_be_bytes()
        .iter()
        .map(|b| {
            if b.is_ascii_graphic() || *b == b' ' {
                *b as char
            } else {
                '?'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_survive_core_media_and_bad_ones_are_zero() {
        let time = Duration::from_millis(1234);
        assert_eq!(duration_from_cmtime(cmtime_from_duration(time)), time);
        // SAFETY: plain struct constructors.
        let (invalid, negative) = unsafe { (objc2_core_media::kCMTimeInvalid, CMTime::new(-5, 1)) };
        assert_eq!(duration_from_cmtime(invalid), Duration::ZERO);
        assert!(!cmtime_is_numeric(invalid));
        assert_eq!(duration_from_cmtime(negative), Duration::ZERO);
    }
}
