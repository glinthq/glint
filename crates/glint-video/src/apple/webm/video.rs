//! VideoToolbox decoding of Matroska video tracks into `'420f'` frames.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::Mutex;

use glint_platform::num::saturate;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFDictionary, CFRetained};
use objc2_core_media::{
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMSampleTimingInfo, CMTime,
    CMVideoCodecType, CMVideoFormatDescription, CMVideoFormatDescriptionCreate,
    kCMBlockBufferAssureMemoryNowFlag, kCMFormatDescriptionExtension_FullRangeVideo,
    kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms, kCMTimeInvalid,
};
use objc2_core_video::{
    CVImageBuffer, kCVImageBufferColorPrimaries_DCI_P3, kCVImageBufferColorPrimaries_EBU_3213,
    kCVImageBufferColorPrimaries_ITU_R_709_2, kCVImageBufferColorPrimaries_ITU_R_2020,
    kCVImageBufferColorPrimaries_P3_D65, kCVImageBufferColorPrimaries_SMPTE_C,
    kCVImageBufferColorPrimariesKey, kCVImageBufferTransferFunction_ITU_R_709_2,
    kCVImageBufferTransferFunction_ITU_R_2020, kCVImageBufferTransferFunction_ITU_R_2100_HLG,
    kCVImageBufferTransferFunction_Linear, kCVImageBufferTransferFunction_SMPTE_240M_1995,
    kCVImageBufferTransferFunction_SMPTE_ST_428_1, kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ,
    kCVImageBufferTransferFunction_sRGB, kCVImageBufferTransferFunctionKey,
    kCVImageBufferYCbCrMatrix_ITU_R_601_4, kCVImageBufferYCbCrMatrix_ITU_R_709_2,
    kCVImageBufferYCbCrMatrix_ITU_R_2020, kCVImageBufferYCbCrMatrix_SMPTE_240M_1995,
    kCVImageBufferYCbCrMatrixKey,
};
use objc2_foundation::{NSData, NSDictionary, NSNumber, NSString};
use objc2_video_toolbox::{
    VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionOutputCallbackRecord,
    VTDecompressionSession, VTRegisterSupplementalVideoDecoderIfAvailable, VTSessionSetProperty,
    kVTDecompressionPropertyKey_PixelTransferProperties,
    kVTPixelTransferPropertyKey_DestinationColorPrimaries,
    kVTPixelTransferPropertyKey_DestinationTransferFunction,
    kVTPixelTransferPropertyKey_DestinationYCbCrMatrix,
};

use super::super::error::PlayError;
use super::super::util::{cf_dictionary, fourcc_text, ns_string, surface_pixel_buffer_attributes};
use super::SendFrame;
use crate::bitstream::{ColourCodes, parse_vp9_keyframe, vpcc};
use crate::codec::matroska_codec_name;
use crate::matroska::Track;

/// `kVTInvalidSessionErr`: the session died (e.g. GPU reset); make a new one.
const INVALID_SESSION: i32 = -12903;

/// A decoded frame and its presentation time in nanoseconds.
pub(crate) struct Decoded {
    pub time: i64,
    pub frame: SendFrame,
}

pub(crate) struct VideoDecoder {
    format: CFRetained<CMVideoFormatDescription>,
    session: CFRetained<VTDecompressionSession>,
    /// Filled by the output callback; boxed so its address is stable.
    output: Box<Mutex<Vec<Decoded>>>,
    /// Size frames are scaled to, when it differs from the coded size.
    output_size: Option<(u32, u32)>,
    /// Display name, for messages ("VP9").
    pub codec: String,
    /// Size of the frames it outputs: the display size (pixel aspect ratio
    /// applied), so frames need no further scaling.
    pub display_size: (u32, u32),
}

// SAFETY: the session and format description are thread-safe CF objects; the
// decoder is used by one thread at a time (the player's worker).
unsafe impl Send for VideoDecoder {}

impl VideoDecoder {
    /// Whether this track's codec can be decoded at all (cheap check, before
    /// reading any frames).
    pub fn check_supported(track: &Track) -> Result<(), PlayError> {
        let codec = matroska_codec_name(&track.codec_id);
        if track.encoded {
            return Err(PlayError::EncodedVideo { codec });
        }
        match track.codec_id.as_str() {
            "V_VP9" | "V_AV1" | "V_MPEG4/ISO/AVC" | "V_MPEGH/ISO/HEVC" => Ok(()),
            "V_VP8" => Err(PlayError::Vp8),
            _ => Err(PlayError::VideoCodec { codec }),
        }
    }

    /// Creates a decoder for `track`, configured from its first keyframe.
    pub fn new(track: &Track, keyframe: &[u8]) -> Result<Self, PlayError> {
        Self::check_supported(track)?;
        let codec = matroska_codec_name(&track.codec_id);
        let params = track.video.clone().unwrap_or_default();
        let mut size = (params.pixel_width, params.pixel_height);
        let colour = &params.colour;
        let mut vp9_profile = None;
        // What the container says about colour; VP9 adds its bitstream's view.
        let container_colour = (colour.primaries.is_some()
            || colour.transfer_characteristics.is_some()
            || colour.matrix_coefficients.is_some())
        .then(|| ColourCodes {
            primaries: colour.primaries.unwrap_or(2),
            transfer: colour.transfer_characteristics.unwrap_or(2),
            matrix: colour.matrix_coefficients.unwrap_or(2),
        });
        let mut source_colour = container_colour;
        let (codec_type, atom, record, full_range): (CMVideoCodecType, &str, Vec<u8>, bool) =
            match track.codec_id.as_str() {
                "V_VP9" => {
                    // SAFETY: plain registration call; a no-op when unavailable.
                    unsafe { VTRegisterSupplementalVideoDecoderIfAvailable(fourcc(b"vp09")) };
                    let header = parse_vp9_keyframe(keyframe).ok_or(PlayError::Vp9Start)?;
                    size = (header.width, header.height);
                    vp9_profile = Some(header.profile);
                    let mut codes = ColourCodes::from_vp9_color_space(header.color_space);
                    if let Some(primaries) = colour.primaries.filter(|v| *v != 2) {
                        codes.primaries = primaries;
                    }
                    if let Some(transfer) = colour.transfer_characteristics.filter(|v| *v != 2) {
                        codes.transfer = transfer;
                    }
                    if let Some(matrix) = colour.matrix_coefficients.filter(|v| *v != 2) {
                        codes.matrix = matrix;
                    }
                    let full = header.full_range || colour.range == Some(2);
                    source_colour = Some(codes);
                    (fourcc(b"vp09"), "vpcC", vpcc(&header, codes, full), full)
                }
                "V_AV1" => {
                    if track.codec_private.len() < 4 || track.codec_private[0] & 0x80 == 0 {
                        return Err(PlayError::Av1Configuration);
                    }
                    (
                        fourcc(b"av01"),
                        "av1C",
                        track.codec_private.clone(),
                        colour.range == Some(2),
                    )
                }
                "V_MPEG4/ISO/AVC" => (
                    fourcc(b"avc1"),
                    "avcC",
                    track.codec_private.clone(),
                    colour.range == Some(2),
                ),
                _ => (
                    fourcc(b"hvc1"),
                    "hvcC",
                    track.codec_private.clone(),
                    colour.range == Some(2),
                ),
            };
        if size.0 == 0 || size.1 == 0 {
            return Err(PlayError::NoSize { codec });
        }
        let source_colour = source_colour.map(|codes| codes.or_default_for_height(size.1));
        let format = video_format(codec_type, size, atom, &record, full_range, source_colour)
            .map_err(|status| PlayError::VideoFormat {
                codec: codec.clone(),
                status,
            })?;
        let display_size = if params.pixel_width > 0 && params.pixel_height > 0 {
            params.display_size()
        } else {
            size
        };
        // VideoToolbox scales to the display size (non-square pixels).
        let output_size = (display_size != size).then_some(display_size);
        let output: Box<Mutex<Vec<Decoded>>> = Box::default();
        let session = create_session(&format, &output, output_size).map_err(|status| {
            let detail = match track.codec_id.as_str() {
                "V_VP9" if vp9_profile.is_some_and(|profile| profile % 2 == 1) => {
                    " (VP9 profile 1/3: 4:4:4 or RGB video is not supported by the system decoder)"
                }
                "V_AV1" => " (AV1 needs a Mac with hardware AV1 decoding: Apple M3 or later)",
                _ => "",
            };
            PlayError::VideoDecoder {
                codec: codec.clone(),
                detail,
                fourcc: fourcc_text(codec_type),
                status,
            }
        })?;
        Ok(Self {
            format,
            session,
            output,
            output_size,
            codec,
            display_size,
        })
    }

    /// Decodes one compressed frame (decode order) and returns the images it
    /// produced (in decode order; codecs with B-frames need reordering by
    /// time). `output: false` only updates the decoder state (frames skipped
    /// while seeking). A damaged frame yields nothing rather than an error.
    pub fn decode(&mut self, data: &[u8], time: i64, output: bool) -> Vec<Decoded> {
        let Ok(sample) = sample_buffer(&self.format, data, time) else {
            return Vec::new();
        };
        let flags = if output {
            VTDecodeFrameFlags(0)
        } else {
            VTDecodeFrameFlags::Frame_DoNotOutputFrame
        };
        let status = self.decode_sample(&sample, flags);
        if status == INVALID_SESSION
            && let Ok(session) = create_session(&self.format, &self.output, self.output_size)
        {
            // The old session died (e.g. after a GPU reset); a new one picks
            // up at the next keyframe.
            self.session = session;
            self.decode_sample(&sample, flags);
        }
        std::mem::take(&mut *self.output.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn decode_sample(&self, sample: &CMSampleBuffer, flags: VTDecodeFrameFlags) -> i32 {
        // SAFETY: synchronous decode (no async flag): the callback runs before
        // the call returns, and we also wait for any stragglers below.
        unsafe {
            let status = self
                .session
                .decode_frame(sample, flags, ptr::null_mut(), ptr::null_mut());
            self.session.wait_for_asynchronous_frames();
            status
        }
    }

    /// Drops any frames held inside the decoder (after a seek).
    pub fn flush(&mut self) {
        // SAFETY: plain calls on a live session.
        unsafe {
            self.session.wait_for_asynchronous_frames();
        }
        self.output
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        // SAFETY: invalidating stops callbacks before `output` is freed.
        unsafe {
            self.session.wait_for_asynchronous_frames();
            self.session.invalidate();
        }
    }
}

fn fourcc(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

fn video_format(
    codec_type: CMVideoCodecType,
    (width, height): (u32, u32),
    atom: &str,
    record: &[u8],
    full_range: bool,
    colour: Option<ColourCodes>,
) -> Result<CFRetained<CMVideoFormatDescription>, i32> {
    let atoms = NSDictionary::<NSString, AnyObject>::from_slices(
        &[&*NSString::from_str(atom)],
        &[&*NSData::with_bytes(record) as &AnyObject],
    );
    // SAFETY: framework constants.
    let (atoms_key, full_range_key) = unsafe {
        (
            ns_string(kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms),
            ns_string(kCMFormatDescriptionExtension_FullRangeVideo),
        )
    };
    let full = NSNumber::new_bool(full_range);
    let mut keys = vec![atoms_key, full_range_key];
    let mut values: Vec<&AnyObject> = vec![&*atoms, &*full];
    // Format-description colour keys are the CVImageBuffer ones.
    for (key, value) in colour.map(colour_attachments).unwrap_or_default() {
        keys.push(key);
        values.push(value);
    }
    let extensions = NSDictionary::<NSString, AnyObject>::from_slices(&keys, &values);
    let mut out: *const CMVideoFormatDescription = ptr::null();
    // SAFETY: valid arguments; `out` receives a +1 reference on success.
    let status = unsafe {
        CMVideoFormatDescriptionCreate(
            None,
            codec_type,
            saturate::<i32>(width),
            saturate::<i32>(height),
            Some(cf_dictionary(&extensions)),
            NonNull::from(&mut out),
        )
    };
    match NonNull::new(out.cast_mut()) {
        // SAFETY: created with a +1 retain count.
        Some(format) if status == 0 => Ok(unsafe { CFRetained::from_raw(format) }),
        _ => Err(status),
    }
}

fn create_session(
    format: &CMVideoFormatDescription,
    output: &Mutex<Vec<Decoded>>,
    size: Option<(u32, u32)>,
) -> Result<CFRetained<VTDecompressionSession>, i32> {
    let attributes = surface_pixel_buffer_attributes(size);
    let callback = VTDecompressionOutputCallbackRecord {
        decompressionOutputCallback: Some(output_callback),
        decompressionOutputRefCon: (output as *const Mutex<Vec<Decoded>>).cast_mut().cast(),
    };
    let mut session: *mut VTDecompressionSession = ptr::null_mut();
    // SAFETY: valid arguments; the refcon outlives the session (the decoder
    // invalidates the session before dropping `output`).
    let status = unsafe {
        VTDecompressionSession::create(
            None,
            format,
            None,
            Some(cf_dictionary::<NSString, AnyObject>(&attributes) as &CFDictionary),
            &callback,
            NonNull::from(&mut session),
        )
    };
    let session = match NonNull::new(session) {
        // SAFETY: created with a +1 retain count.
        Some(session) if status == 0 => unsafe { CFRetained::from_raw(session) },
        _ => return Err(status),
    };
    // GPUI's surface shader converts YCbCr with the full-range BT.601 matrix
    // whatever the buffer says, so have VideoToolbox convert to exactly that
    // (with BT.709 primaries and transfer: the sRGB gamut). HD video (BT.709)
    // would otherwise show visibly shifted colours.
    // SAFETY: framework constants and a valid session; a failure only leaves
    // the colours unconverted.
    unsafe {
        let transfer = NSDictionary::<NSString, AnyObject>::from_slices(
            &[
                ns_string(kVTPixelTransferPropertyKey_DestinationColorPrimaries),
                ns_string(kVTPixelTransferPropertyKey_DestinationTransferFunction),
                ns_string(kVTPixelTransferPropertyKey_DestinationYCbCrMatrix),
            ],
            &[
                ns_string(kCVImageBufferColorPrimaries_ITU_R_709_2).as_ref(),
                ns_string(kCVImageBufferTransferFunction_ITU_R_709_2).as_ref(),
                ns_string(kCVImageBufferYCbCrMatrix_ITU_R_601_4).as_ref(),
            ],
        );
        VTSessionSetProperty(
            &session,
            kVTDecompressionPropertyKey_PixelTransferProperties,
            Some(cf_dictionary(&transfer).as_ref()),
        );
    }
    Ok(session)
}

/// CoreVideo colour attachments (keys and values) for ISO/IEC 23091-4 code
/// points; unknown code points are left out.
fn colour_attachments(codes: ColourCodes) -> Vec<(&'static NSString, &'static AnyObject)> {
    // SAFETY: immutable framework constants.
    unsafe {
        let primaries = match codes.primaries {
            1 => Some(kCVImageBufferColorPrimaries_ITU_R_709_2),
            5 => Some(kCVImageBufferColorPrimaries_EBU_3213),
            6 | 7 => Some(kCVImageBufferColorPrimaries_SMPTE_C),
            9 => Some(kCVImageBufferColorPrimaries_ITU_R_2020),
            11 => Some(kCVImageBufferColorPrimaries_DCI_P3),
            12 => Some(kCVImageBufferColorPrimaries_P3_D65),
            _ => None,
        };
        let transfer = match codes.transfer {
            1 | 6 => Some(kCVImageBufferTransferFunction_ITU_R_709_2),
            7 => Some(kCVImageBufferTransferFunction_SMPTE_240M_1995),
            8 => Some(kCVImageBufferTransferFunction_Linear),
            13 => Some(kCVImageBufferTransferFunction_sRGB),
            14 | 15 => Some(kCVImageBufferTransferFunction_ITU_R_2020),
            16 => Some(kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ),
            17 => Some(kCVImageBufferTransferFunction_SMPTE_ST_428_1),
            18 => Some(kCVImageBufferTransferFunction_ITU_R_2100_HLG),
            _ => None,
        };
        let matrix = match codes.matrix {
            1 => Some(kCVImageBufferYCbCrMatrix_ITU_R_709_2),
            5 | 6 => Some(kCVImageBufferYCbCrMatrix_ITU_R_601_4),
            7 => Some(kCVImageBufferYCbCrMatrix_SMPTE_240M_1995),
            9 | 10 => Some(kCVImageBufferYCbCrMatrix_ITU_R_2020),
            _ => None,
        };
        [
            (kCVImageBufferColorPrimariesKey, primaries),
            (kCVImageBufferTransferFunctionKey, transfer),
            (kCVImageBufferYCbCrMatrixKey, matrix),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((ns_string(key), ns_string(value?).as_ref())))
        .collect()
    }
}

unsafe extern "C-unwind" fn output_callback(
    refcon: *mut c_void,
    _frame_refcon: *mut c_void,
    status: i32,
    _flags: VTDecodeInfoFlags,
    image: *mut CVImageBuffer,
    time: CMTime,
    _duration: CMTime,
) {
    // Errors and dropped frames come without an image.
    let Some(image) = NonNull::new(image) else {
        return;
    };
    if status != 0 || refcon.is_null() {
        return;
    }
    // SAFETY: refcon is the decoder's boxed output, alive while the session is;
    // the image is valid for the callback and we take our own reference.
    unsafe {
        let output = &*(refcon as *const Mutex<Vec<Decoded>>);
        let frame = CFRetained::retain(image);
        let time = cmtime_nanos(time);
        output
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Decoded {
                time,
                frame: SendFrame(frame),
            });
    }
}

/// `CMTime` -> nanoseconds (0 for non-numeric times).
pub(crate) fn cmtime_nanos(time: CMTime) -> i64 {
    // SAFETY: pure function of the struct.
    let seconds = unsafe { time.seconds() };
    if seconds.is_finite() {
        saturate::<i64>((seconds * 1e9).round())
    } else {
        0
    }
}

/// Wraps one compressed frame in a `CMSampleBuffer`.
fn sample_buffer(
    format: &CMFormatDescription,
    data: &[u8],
    time: i64,
) -> Result<CFRetained<CMSampleBuffer>, i32> {
    let block = block_buffer(data)?;
    let timing = CMSampleTimingInfo {
        // SAFETY: a constant CoreMedia exports, read and copied.
        duration: unsafe { kCMTimeInvalid },
        // SAFETY: `CMTimeMake` only builds a value from two integers.
        presentationTimeStamp: unsafe { CMTime::new(time, 1_000_000_000) },
        // SAFETY: a constant CoreMedia exports, read and copied.
        decodeTimeStamp: unsafe { kCMTimeInvalid },
    };
    let size = data.len();
    let mut sample: *mut CMSampleBuffer = ptr::null_mut();
    // SAFETY: valid arguments; `sample` receives a +1 reference on success.
    let status = unsafe {
        CMSampleBuffer::create_ready(
            None,
            Some(&block),
            Some(format),
            1,
            1,
            &timing,
            1,
            &size,
            NonNull::from(&mut sample),
        )
    };
    match NonNull::new(sample) {
        // SAFETY: created with a +1 retain count.
        Some(sample) if status == 0 => Ok(unsafe { CFRetained::from_raw(sample) }),
        _ => Err(status),
    }
}

/// Copies `data` into a new `CMBlockBuffer`.
pub(crate) fn block_buffer(data: &[u8]) -> Result<CFRetained<CMBlockBuffer>, i32> {
    if data.is_empty() {
        return Err(-1);
    }
    let mut block: *mut CMBlockBuffer = ptr::null_mut();
    // SAFETY: CoreMedia allocates `data.len()` bytes; we then copy into them.
    unsafe {
        let status = CMBlockBuffer::create_with_memory_block(
            None,
            ptr::null_mut(),
            data.len(),
            None,
            ptr::null(),
            0,
            data.len(),
            kCMBlockBufferAssureMemoryNowFlag,
            NonNull::from(&mut block),
        );
        let block = match NonNull::new(block) {
            Some(block) if status == 0 => CFRetained::from_raw(block),
            _ => return Err(status),
        };
        let status = CMBlockBuffer::replace_data_bytes(
            NonNull::new_unchecked(data.as_ptr().cast_mut().cast()),
            &block,
            0,
            data.len(),
        );
        if status != 0 {
            return Err(status);
        }
        Ok(block)
    }
}
