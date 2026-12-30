//! Human-readable codec names for [`crate::Info`].

/// Name of a QuickTime / ISO-BMFF sample description FourCC (`avc1`, `mp4a`, ...).
///
/// Unknown codes are returned verbatim (printable bytes only), so the UI always
/// has something to show.
pub(crate) fn fourcc_name(code: u32) -> String {
    let bytes = code.to_be_bytes();
    let name = match &bytes {
        b"avc1" | b"avc3" => "H.264",
        b"hvc1" | b"hev1" => "HEVC",
        b"dvh1" | b"dvhe" | b"dva1" | b"dvav" => "Dolby Vision",
        b"av01" => "AV1",
        b"vp08" => "VP8",
        b"vp09" => "VP9",
        b"mp4v" => "MPEG-4 Part 2",
        b"mp2v" | b"mpg2" => "MPEG-2",
        b"jpeg" | b"mjpa" | b"mjpb" => "Motion JPEG",
        b"apco" => "ProRes 422 Proxy",
        b"apcs" => "ProRes 422 LT",
        b"apcn" => "ProRes 422",
        b"apch" => "ProRes 422 HQ",
        b"ap4h" => "ProRes 4444",
        b"ap4x" => "ProRes 4444 XQ",
        b"aprn" | b"aprh" => "ProRes RAW",
        b"s263" | b"h263" => "H.263",
        b"mp4a" => "AAC",
        b"aac " => "AAC",
        b"ac-3" => "AC-3",
        b"ec-3" => "E-AC-3",
        b"ac-4" => "AC-4",
        b"alac" => "ALAC",
        b"fLaC" | b"flac" => "FLAC",
        b"opus" | b"Opus" => "Opus",
        b".mp3" | b"mp3 " => "MP3",
        b"lpcm" | b"sowt" | b"twos" | b"in24" | b"in32" | b"fl32" | b"fl64" | b"raw " => "PCM",
        b"ulaw" => "\u{3bc}-law",
        b"alaw" => "A-law",
        b"samr" => "AMR",
        b"ima4" => "IMA ADPCM",
        _ => {
            let raw: String = bytes
                .iter()
                .filter(|b| b.is_ascii_graphic() || **b == b' ')
                .map(|b| *b as char)
                .collect();
            let raw = raw.trim();
            return if raw.is_empty() {
                format!("{code:#010x}")
            } else {
                raw.to_owned()
            };
        }
    };
    name.to_owned()
}

/// Name of a Matroska `CodecID` (`V_VP9`, `A_OPUS`, ...).
pub(crate) fn matroska_codec_name(codec_id: &str) -> String {
    let name = match codec_id {
        "V_VP8" => "VP8",
        "V_VP9" => "VP9",
        "V_AV1" => "AV1",
        "V_MPEG4/ISO/AVC" => "H.264",
        "V_MPEGH/ISO/HEVC" => "HEVC",
        "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/AP" => "MPEG-4 Part 2",
        "V_MPEG1" => "MPEG-1",
        "V_MPEG2" => "MPEG-2",
        "V_THEORA" => "Theora",
        "V_PRORES" => "ProRes",
        "V_MJPEG" => "Motion JPEG",
        "A_OPUS" => "Opus",
        "A_VORBIS" => "Vorbis",
        "A_AAC" => "AAC",
        "A_FLAC" => "FLAC",
        "A_MPEG/L3" => "MP3",
        "A_MPEG/L2" => "MP2",
        "A_AC3" => "AC-3",
        "A_EAC3" => "E-AC-3",
        "A_DTS" => "DTS",
        "A_TRUEHD" => "TrueHD",
        "A_ALAC" => "ALAC",
        _ if codec_id.starts_with("A_AAC") => "AAC",
        _ if codec_id.starts_with("A_PCM") => "PCM",
        _ => return codec_id.to_owned(),
    };
    name.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_codec_without_a_name_shows_its_code() {
        assert_eq!(fourcc_name(u32::from_be_bytes(*b"zzzz")), "zzzz");
        assert_eq!(fourcc_name(1), "0x00000001", "no byte of it is a letter");
        assert_eq!(matroska_codec_name("V_SOMETHING"), "V_SOMETHING");
        // The profile is behind the name.
        assert_eq!(matroska_codec_name("A_AAC/MPEG4/LC"), "AAC");
    }
}
