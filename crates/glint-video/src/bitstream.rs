//! Codec configuration records built from WebM/Matroska data: what the
//! platform decoders need but WebM does not store (VP9 `vpcC`, AAC `esds`),
//! and small header parsers (VP9 keyframes, `OpusHead`).

use glint_platform::num::saturate;

/// Facts from a VP9 keyframe's uncompressed header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Vp9Keyframe {
    pub profile: u8,
    pub bit_depth: u8,
    /// VP9 `color_space` (0 unknown, 1 BT.601, 2 BT.709, 3 SMPTE 170,
    /// 4 SMPTE 240, 5 BT.2020, 6 reserved, 7 sRGB).
    pub color_space: u8,
    pub full_range: bool,
    pub subsampling_x: bool,
    pub subsampling_y: bool,
    pub width: u32,
    pub height: u32,
}

struct BitReader<'a> {
    data: &'a [u8],
    position: usize,
}

impl BitReader<'_> {
    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.position / 8)?;
        let bit = (byte >> (7 - self.position % 8)) & 1;
        self.position += 1;
        Some(u32::from(bit))
    }

    fn bits(&mut self, count: u32) -> Option<u32> {
        (0..count).try_fold(0, |value, _| Some((value << 1) | self.bit()?))
    }
}

/// Parses the uncompressed header of a VP9 frame; `Some` only for keyframes.
pub(crate) fn parse_vp9_keyframe(frame: &[u8]) -> Option<Vp9Keyframe> {
    let mut r = BitReader {
        data: frame,
        position: 0,
    };
    if r.bits(2)? != 2 {
        return None; // frame_marker
    }
    let low = r.bit()?;
    let high = r.bit()?;
    let profile = saturate::<u8>((high << 1) | low);
    if profile == 3 {
        r.bit()?; // reserved_zero
    }
    if r.bit()? == 1 {
        return None; // show_existing_frame
    }
    if r.bit()? != 0 {
        return None; // frame_type: not a keyframe
    }
    r.bit()?; // show_frame
    r.bit()?; // error_resilient_mode
    if r.bits(24)? != 0x49_8342 {
        return None; // frame_sync_code
    }
    let bit_depth = if profile >= 2 {
        if r.bit()? == 1 { 12 } else { 10 }
    } else {
        8
    };
    let color_space = saturate::<u8>(r.bits(3)?);
    let (full_range, subsampling_x, subsampling_y);
    if color_space != 7 {
        full_range = r.bit()? == 1;
        if profile == 1 || profile == 3 {
            subsampling_x = r.bit()? == 1;
            subsampling_y = r.bit()? == 1;
            r.bit()?; // reserved_zero
        } else {
            subsampling_x = true;
            subsampling_y = true;
        }
    } else {
        full_range = true;
        subsampling_x = false;
        subsampling_y = false;
        if profile == 1 || profile == 3 {
            r.bit()?; // reserved_zero
        }
    }
    let width = r.bits(16)? + 1;
    let height = r.bits(16)? + 1;
    Some(Vp9Keyframe {
        profile,
        bit_depth,
        color_space,
        full_range,
        subsampling_x,
        subsampling_y,
        width,
        height,
    })
}

/// Colour description in ISO/IEC 23091-4 code points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColourCodes {
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
}

impl ColourCodes {
    /// Code points implied by a VP9 `color_space`.
    pub fn from_vp9_color_space(color_space: u8) -> Self {
        let (primaries, transfer, matrix) = match color_space {
            1 | 3 => (6, 6, 6), // BT.601 / SMPTE 170M
            2 => (1, 1, 1),     // BT.709
            4 => (7, 7, 7),     // SMPTE 240M
            5 => (9, 14, 9),    // BT.2020 (non-constant luminance)
            7 => (1, 13, 0),    // sRGB / identity matrix
            _ => (2, 2, 2),     // unspecified
        };
        Self {
            primaries,
            transfer,
            matrix,
        }
    }
}

impl ColourCodes {
    /// Fills unspecified code points (2) with the usual convention for the
    /// picture height: BT.709 for HD, BT.601 (SMPTE 170M) below.
    pub fn or_default_for_height(self, height: u32) -> Self {
        let default = if height >= 720 { 1 } else { 6 };
        // For primaries and transfer, 0 is reserved: treat it as unspecified.
        let pick = |code: u8| {
            if code == 2 || code == 0 {
                default
            } else {
                code
            }
        };
        Self {
            primaries: pick(self.primaries),
            transfer: pick(self.transfer),
            // Matrix 0 is meaningful (identity, RGB); only 2 is unspecified.
            matrix: if self.matrix == 2 {
                default
            } else {
                self.matrix
            },
        }
    }
}

/// VP9 level (10 = 1.0 ... 62 = 6.2) for a picture size, by luma samples.
pub(crate) fn vp9_level(width: u32, height: u32) -> u8 {
    let samples = u64::from(width) * u64::from(height);
    const LEVELS: [(u64, u8); 9] = [
        (36_864, 10),
        (73_728, 11),
        (122_880, 20),
        (245_760, 21),
        (552_960, 30),
        (983_040, 31),
        (2_228_224, 41),
        (8_912_896, 51),
        (35_651_584, 62),
    ];
    LEVELS
        .iter()
        .find(|(max, _)| samples <= *max)
        .map_or(62, |(_, level)| *level)
}

/// Payload of a `vpcC` box (version 1, including the version/flags word),
/// as VideoToolbox expects in `SampleDescriptionExtensionAtoms`.
pub(crate) fn vpcc(keyframe: &Vp9Keyframe, colour: ColourCodes, full_range: bool) -> Vec<u8> {
    let chroma = match (keyframe.subsampling_x, keyframe.subsampling_y) {
        (true, true) => 1, // 4:2:0 co-located with luma
        (true, false) => 2,
        _ => 3,
    };
    vec![
        1, // version
        0,
        0,
        0, // flags
        keyframe.profile,
        vp9_level(keyframe.width, keyframe.height),
        (keyframe.bit_depth << 4) | (chroma << 1) | u8::from(full_range),
        colour.primaries,
        colour.transfer,
        colour.matrix,
        0,
        0, // codecInitializationDataSize
    ]
}

/// MPEG-4 `ES_Descriptor` (the payload of an `esds` box after its version and
/// flags) wrapping an AAC `AudioSpecificConfig`: the magic cookie
/// AudioToolbox's AAC decoder takes.
pub(crate) fn aac_esds(audio_specific_config: &[u8]) -> Vec<u8> {
    fn descriptor(tag: u8, payload: &[u8]) -> Vec<u8> {
        let len = saturate::<u32>(payload.len());
        let mut out = vec![
            tag,
            0x80 | ((len >> 21) & 0x7F) as u8,
            0x80 | ((len >> 14) & 0x7F) as u8,
            0x80 | ((len >> 7) & 0x7F) as u8,
            (len & 0x7F) as u8,
        ];
        out.extend_from_slice(payload);
        out
    }
    let decoder_specific = descriptor(0x05, audio_specific_config);
    let mut decoder_config = vec![
        0x40, // objectTypeIndication: MPEG-4 audio
        0x15, // streamType: audio, upstream 0, reserved 1
        0, 0, 0, // bufferSizeDB
        0, 0, 0, 0, // maxBitrate
        0, 0, 0, 0, // avgBitrate
    ];
    decoder_config.extend(decoder_specific);
    let mut es = vec![0, 0, 0]; // ES_ID, flags
    es.extend(descriptor(0x04, &decoder_config));
    es.extend(descriptor(0x06, &[0x02]));
    descriptor(0x03, &es)
}

/// Sample rate and channel count from an AAC `AudioSpecificConfig`.
pub(crate) fn aac_config(audio_specific_config: &[u8]) -> Option<(u32, u32)> {
    const RATES: [u32; 13] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    let mut r = BitReader {
        data: audio_specific_config,
        position: 0,
    };
    let mut object_type = r.bits(5)?;
    if object_type == 31 {
        object_type = 32 + r.bits(6)?;
    }
    let _ = object_type;
    let index = r.bits(4)?;
    let rate = if index == 15 {
        r.bits(24)?
    } else {
        *RATES.get(index as usize)?
    };
    let channels = r.bits(4)?;
    Some((rate, channels))
}

/// `OpusHead` facts: channel count and pre-skip (samples at 48 kHz).
pub(crate) fn opus_head(codec_private: &[u8]) -> Option<(u32, u32)> {
    if codec_private.len() < 19 || &codec_private[..8] != b"OpusHead" {
        return None;
    }
    let channels = u32::from(codec_private[9]);
    let pre_skip = u32::from(u16::from_le_bytes([codec_private[10], codec_private[11]]));
    Some((channels, pre_skip))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The uncompressed header of a VP9 frame that says what `frame` is, up to its size.
    fn vp9_header(frame: &Vp9Keyframe) -> Vec<u8> {
        let mut bits: Vec<u32> = Vec::new();
        let mut push = |value: u32, count: u32| {
            for i in (0..count).rev() {
                bits.push((value >> i) & 1);
            }
        };
        let odd = frame.profile & 1 == 1;
        push(2, 2); // frame_marker
        push(u32::from(odd), 1); // profile_low_bit
        push(u32::from(frame.profile >> 1), 1); // profile_high_bit
        if frame.profile == 3 {
            push(0, 1); // reserved_zero
        }
        push(0, 1); // show_existing_frame
        push(0, 1); // frame_type = KEY_FRAME
        push(1, 1); // show_frame
        push(0, 1); // error_resilient_mode
        push(0x49_8342, 24);
        if frame.profile >= 2 {
            push(u32::from(frame.bit_depth == 12), 1);
        }
        push(u32::from(frame.color_space), 3);
        if frame.color_space != 7 {
            push(u32::from(frame.full_range), 1);
            if odd {
                push(u32::from(frame.subsampling_x), 1);
                push(u32::from(frame.subsampling_y), 1);
            }
        }
        if odd {
            push(0, 1); // reserved_zero
        }
        push(frame.width - 1, 16);
        push(frame.height - 1, 16);
        bits.chunks(8)
            .map(|chunk| {
                chunk.iter().enumerate().fold(0u8, |byte, (i, bit)| {
                    byte | (saturate::<u8>(*bit) << (7 - i))
                })
            })
            .collect()
    }

    #[test]
    fn a_vp9_keyframe_gives_the_decoders_record() {
        // Profile, depth, color space, full range, color halved across and down, size; then the
        // level, the depth with the colors, and what the color space stands for.
        #[rustfmt::skip]
        let rows = [
            ((0, 8, 2, false, (true, true), (640, 360)), [21, 0x82, 1, 1, 1]),
            ((0, 8, 0, false, (true, true), (16384, 16384)), [62, 0x82, 2, 2, 2]),
            ((1, 8, 7, true, (false, false), (320, 180)), [11, 0x87, 1, 13, 0]),
            ((2, 10, 5, false, (true, true), (3840, 2160)), [51, 0xA2, 9, 14, 9]),
            ((3, 12, 2, true, (true, false), (1920, 1080)), [41, 0xC5, 1, 1, 1]),
        ];
        for ((profile, bit_depth, color_space, full_range, halved, size), said) in rows {
            let frame = Vp9Keyframe {
                profile,
                bit_depth,
                color_space,
                full_range,
                subsampling_x: halved.0,
                subsampling_y: halved.1,
                width: size.0,
                height: size.1,
            };
            let header = vp9_header(&frame);
            assert_eq!(parse_vp9_keyframe(&header), Some(frame));
            let colour = ColourCodes::from_vp9_color_space(color_space);
            let [level, picture, primaries, transfer, matrix] = said;
            #[rustfmt::skip]
            let record = [1, 0, 0, 0, profile, level, picture, primaries, transfer, matrix, 0, 0];
            assert_eq!(vpcc(&frame, colour, full_range), record, "{frame:?}");

            // A frame that needs another is where decoding cannot start.
            let mut inter = header;
            inter[0] |= if profile == 3 { 0b10 } else { 0b100 };
            assert_eq!(parse_vp9_keyframe(&inter), None, "{frame:?}");
        }
        assert_eq!(parse_vp9_keyframe(&[]), None);
        assert_eq!(parse_vp9_keyframe(&[0xFF; 16]), None);
    }

    #[test]
    fn unspecified_colour_follows_the_picture_height() {
        let unspecified = ColourCodes::from_vp9_color_space(0);
        assert_eq!(
            unspecified.or_default_for_height(1080),
            ColourCodes {
                primaries: 1,
                transfer: 1,
                matrix: 1
            }
        );
        assert_eq!(
            unspecified.or_default_for_height(480),
            ColourCodes {
                primaries: 6,
                transfer: 6,
                matrix: 6
            }
        );
        let bt2020 = ColourCodes::from_vp9_color_space(5);
        assert_eq!(bt2020.or_default_for_height(480), bt2020);
        let rgb = ColourCodes::from_vp9_color_space(7);
        assert_eq!(rgb.or_default_for_height(480).matrix, 0);
    }

    #[test]
    fn esds_wraps_the_audio_specific_config() {
        let asc = [0x12, 0x10]; // AAC LC, 44.1 kHz, stereo
        assert_eq!(aac_config(&asc), Some((44100, 2)));
        let esds = aac_esds(&asc);
        assert_eq!(esds[0], 0x03);
        // The outer length covers everything after its 5-byte header.
        assert_eq!(usize::from(esds[4]), esds.len() - 5);
        // DecoderSpecificInfo (tag 5, length 2) carries the config, followed
        // by the SLConfigDescriptor.
        let tail = &esds[esds.len() - 13..];
        assert_eq!(
            tail,
            &[
                0x05, 0x80, 0x80, 0x80, 2, 0x12, 0x10, 0x06, 0x80, 0x80, 0x80, 1, 2
            ]
        );
    }

    #[test]
    fn opus_head_fields() {
        let mut head = b"OpusHead".to_vec();
        head.extend([1, 2, 0x38, 0x01, 0x80, 0xBB, 0, 0, 0, 0, 0]);
        assert_eq!(opus_head(&head), Some((2, 312)));
        assert_eq!(opus_head(b"OpusTags"), None);
    }
}
