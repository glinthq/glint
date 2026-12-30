//! Text encodings: how a file's bytes become text and back.
//!
//! Text in memory is UTF-8. A file is read as UTF-8 unless it starts with a
//! UTF-16 byte-order mark, or the person reopens it with another encoding
//! (the info bar's encoding, "Reopen with Encoding"); it is written in the
//! encoding it was read in, or the one picked with "Save with Encoding".
//!
//! The list is VS Code's (names and ids), as far as the decoders at hand go:
//! UTF-8 (with and without a BOM), UTF-16 LE and BE, ISO 8859-1, and the
//! encodings of the WHATWG Encoding Standard (`encoding_rs`): the Windows code
//! pages, the ISO 8859 family, KOI8, the Mac ones, and the East Asian ones.
//! The DOS code pages VS Code also lists (CP 437, 850, 852, 865, 1125) and
//! KOI8-RU / KOI8-T are not in that standard and are left out.

/// How an [`Encoding`] turns bytes into text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Codec {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// ISO 8859-1: each byte is the code point of the same number.
    Latin1,
    /// An encoding of the WHATWG Encoding Standard, by its label.
    Standard(&'static str),
}

struct Entry {
    id: &'static str,
    name: &'static str,
    codec: Codec,
}

const fn entry(id: &'static str, name: &'static str, codec: Codec) -> Entry {
    Entry { id, name, codec }
}

/// Every encoding offered, in VS Code's order.
const TABLE: &[Entry] = &[
    entry("utf8", "UTF-8", Codec::Utf8),
    entry("utf8bom", "UTF-8 with BOM", Codec::Utf8Bom),
    entry("utf16le", "UTF-16 LE", Codec::Utf16Le),
    entry("utf16be", "UTF-16 BE", Codec::Utf16Be),
    entry(
        "windows1252",
        "Western (Windows 1252)",
        Codec::Standard("windows-1252"),
    ),
    entry("iso88591", "Western (ISO 8859-1)", Codec::Latin1),
    entry(
        "iso88593",
        "Western (ISO 8859-3)",
        Codec::Standard("iso-8859-3"),
    ),
    entry(
        "iso885915",
        "Western (ISO 8859-15)",
        Codec::Standard("iso-8859-15"),
    ),
    entry(
        "macroman",
        "Western (Mac Roman)",
        Codec::Standard("macintosh"),
    ),
    entry(
        "windows1256",
        "Arabic (Windows 1256)",
        Codec::Standard("windows-1256"),
    ),
    entry(
        "iso88596",
        "Arabic (ISO 8859-6)",
        Codec::Standard("iso-8859-6"),
    ),
    entry(
        "windows1257",
        "Baltic (Windows 1257)",
        Codec::Standard("windows-1257"),
    ),
    entry(
        "iso88594",
        "Baltic (ISO 8859-4)",
        Codec::Standard("iso-8859-4"),
    ),
    entry(
        "iso885914",
        "Celtic (ISO 8859-14)",
        Codec::Standard("iso-8859-14"),
    ),
    entry(
        "windows1250",
        "Central European (Windows 1250)",
        Codec::Standard("windows-1250"),
    ),
    entry(
        "iso88592",
        "Central European (ISO 8859-2)",
        Codec::Standard("iso-8859-2"),
    ),
    entry(
        "windows1251",
        "Cyrillic (Windows 1251)",
        Codec::Standard("windows-1251"),
    ),
    entry("cp866", "Cyrillic (CP 866)", Codec::Standard("ibm866")),
    entry(
        "iso88595",
        "Cyrillic (ISO 8859-5)",
        Codec::Standard("iso-8859-5"),
    ),
    entry("koi8r", "Cyrillic (KOI8-R)", Codec::Standard("koi8-r")),
    entry("koi8u", "Cyrillic (KOI8-U)", Codec::Standard("koi8-u")),
    entry(
        "maccyrillic",
        "Cyrillic (Mac)",
        Codec::Standard("x-mac-cyrillic"),
    ),
    entry(
        "iso885913",
        "Estonian (ISO 8859-13)",
        Codec::Standard("iso-8859-13"),
    ),
    entry(
        "windows1253",
        "Greek (Windows 1253)",
        Codec::Standard("windows-1253"),
    ),
    entry(
        "iso88597",
        "Greek (ISO 8859-7)",
        Codec::Standard("iso-8859-7"),
    ),
    entry(
        "windows1255",
        "Hebrew (Windows 1255)",
        Codec::Standard("windows-1255"),
    ),
    entry(
        "iso88598",
        "Hebrew (ISO 8859-8)",
        Codec::Standard("iso-8859-8"),
    ),
    entry(
        "iso885910",
        "Nordic (ISO 8859-10)",
        Codec::Standard("iso-8859-10"),
    ),
    entry(
        "iso885916",
        "Romanian (ISO 8859-16)",
        Codec::Standard("iso-8859-16"),
    ),
    entry(
        "windows1254",
        "Turkish (Windows 1254)",
        Codec::Standard("windows-1254"),
    ),
    entry(
        "windows1258",
        "Vietnamese (Windows 1258)",
        Codec::Standard("windows-1258"),
    ),
    entry("gbk", "Simplified Chinese (GBK)", Codec::Standard("gbk")),
    entry(
        "gb18030",
        "Simplified Chinese (GB18030)",
        Codec::Standard("gb18030"),
    ),
    entry(
        "cp950",
        "Traditional Chinese (Big5)",
        Codec::Standard("big5"),
    ),
    entry(
        "shiftjis",
        "Japanese (Shift JIS)",
        Codec::Standard("shift_jis"),
    ),
    entry("eucjp", "Japanese (EUC-JP)", Codec::Standard("euc-jp")),
    entry("euckr", "Korean (EUC-KR)", Codec::Standard("euc-kr")),
    entry(
        "windows874",
        "Thai (Windows 874)",
        Codec::Standard("windows-874"),
    ),
];

/// A text encoding. See the [module docs](self).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Encoding(usize);

impl std::fmt::Debug for Encoding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Encoding({})", self.id())
    }
}

impl Default for Encoding {
    fn default() -> Self {
        Self::UTF8
    }
}

/// What decoding gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    /// The text, without a byte-order mark.
    pub text: String,
    /// Some bytes were not text in this encoding (shown as U+FFFD): writing
    /// the text back would change the file.
    pub lossy: bool,
}

/// What encoding gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoded {
    /// The bytes, with the byte-order mark the encoding writes.
    pub bytes: Vec<u8>,
    /// How many characters the encoding has no bytes for (written as `?`).
    pub unmappable: usize,
    /// The first of them.
    pub first_unmappable: Option<char>,
}

impl Encoding {
    /// UTF-8, no byte-order mark.
    pub const UTF8: Encoding = Encoding(0);
    /// UTF-8 with a byte-order mark.
    pub const UTF8_BOM: Encoding = Encoding(1);
    /// UTF-16, little endian.
    pub const UTF16_LE: Encoding = Encoding(2);
    /// UTF-16, big endian.
    pub const UTF16_BE: Encoding = Encoding(3);

    /// Every encoding, in the order a picker lists them.
    pub fn all() -> impl Iterator<Item = Encoding> {
        (0..TABLE.len()).map(Encoding)
    }

    /// The encoding with VS Code's id (`utf8`, `windows1251`, …).
    pub fn from_id(id: &str) -> Option<Encoding> {
        TABLE
            .iter()
            .position(|entry| entry.id.eq_ignore_ascii_case(id))
            .map(Encoding)
    }

    fn entry(self) -> &'static Entry {
        &TABLE[self.0]
    }

    /// VS Code's id: `utf8`, `utf16le`, `windows1251`.
    pub fn id(self) -> &'static str {
        self.entry().id
    }

    /// The name shown: "UTF-8", "Cyrillic (Windows 1251)".
    pub fn name(self) -> &'static str {
        self.entry().name
    }

    /// UTF-8, with or without a byte-order mark: the text is stored as it is.
    pub fn is_utf8(self) -> bool {
        matches!(self.entry().codec, Codec::Utf8 | Codec::Utf8Bom)
    }

    /// The encoding a byte-order mark at the start of `head` names.
    pub fn sniff(head: &[u8]) -> Option<Encoding> {
        match head {
            [0xEF, 0xBB, 0xBF, ..] => Some(Self::UTF8_BOM),
            [0xFF, 0xFE, ..] => Some(Self::UTF16_LE),
            [0xFE, 0xFF, ..] => Some(Self::UTF16_BE),
            _ => None,
        }
    }

    fn standard(label: &'static str) -> &'static encoding_rs::Encoding {
        encoding_rs::Encoding::for_label(label.as_bytes())
            .expect("the table names encodings of the standard")
    }

    /// Reads `bytes` as text in this encoding. A byte-order mark at the start
    /// is not part of the text.
    pub fn decode(self, bytes: &[u8]) -> Decoded {
        match self.entry().codec {
            Codec::Utf8 | Codec::Utf8Bom => {
                let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
                match std::str::from_utf8(bytes) {
                    Ok(text) => Decoded {
                        text: text.to_string(),
                        lossy: false,
                    },
                    Err(_) => Decoded {
                        text: String::from_utf8_lossy(bytes).into_owned(),
                        lossy: true,
                    },
                }
            }
            codec @ (Codec::Utf16Le | Codec::Utf16Be) => {
                let little = codec == Codec::Utf16Le;
                let mark: &[u8] = if little { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] };
                let bytes = bytes.strip_prefix(mark).unwrap_or(bytes);
                let (pairs, _) = bytes.as_chunks::<2>();
                let units = pairs.iter().map(|pair| {
                    if little {
                        u16::from_le_bytes(*pair)
                    } else {
                        u16::from_be_bytes(*pair)
                    }
                });
                let mut lossy = bytes.len() % 2 == 1;
                let text = char::decode_utf16(units)
                    .map(|unit| {
                        unit.unwrap_or_else(|_| {
                            lossy = true;
                            char::REPLACEMENT_CHARACTER
                        })
                    })
                    .collect();
                Decoded { text, lossy }
            }
            Codec::Latin1 => Decoded {
                text: bytes.iter().map(|&byte| byte as char).collect(),
                lossy: false,
            },
            Codec::Standard(label) => {
                let (text, lossy) = Self::standard(label).decode_without_bom_handling(bytes);
                Decoded {
                    text: text.into_owned(),
                    lossy,
                }
            }
        }
    }

    /// Writes `text` in this encoding (with its byte-order mark, if it has
    /// one). A character it has no bytes for becomes `?`.
    pub fn encode(self, text: &str) -> Encoded {
        let mut bytes = Vec::with_capacity(text.len() + 3);
        let mut unmappable = 0;
        let mut first_unmappable = None;
        match self.entry().codec {
            Codec::Utf8 => bytes.extend_from_slice(text.as_bytes()),
            Codec::Utf8Bom => {
                bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
                bytes.extend_from_slice(text.as_bytes());
            }
            codec @ (Codec::Utf16Le | Codec::Utf16Be) => {
                let little = codec == Codec::Utf16Le;
                let put = |bytes: &mut Vec<u8>, unit: u16| {
                    bytes.extend_from_slice(&if little {
                        unit.to_le_bytes()
                    } else {
                        unit.to_be_bytes()
                    });
                };
                put(&mut bytes, 0xFEFF);
                for unit in text.encode_utf16() {
                    put(&mut bytes, unit);
                }
            }
            Codec::Latin1 => {
                for c in text.chars() {
                    match u8::try_from(u32::from(c)) {
                        Ok(byte) => bytes.push(byte),
                        Err(_) => {
                            bytes.push(b'?');
                            unmappable += 1;
                            first_unmappable.get_or_insert(c);
                        }
                    }
                }
            }
            Codec::Standard(label) => {
                let mut encoder = Self::standard(label).new_encoder();
                let mut rest = text;
                loop {
                    // Room for what is left, whatever the encoding (four
                    // bytes a character at most), plus the encoder's own.
                    bytes.reserve(rest.len() * 4 + 16);
                    let (result, read) =
                        encoder.encode_from_utf8_to_vec_without_replacement(rest, &mut bytes, true);
                    rest = &rest[read..];
                    match result {
                        encoding_rs::EncoderResult::InputEmpty => break,
                        encoding_rs::EncoderResult::OutputFull => {}
                        encoding_rs::EncoderResult::Unmappable(c) => {
                            bytes.push(b'?');
                            unmappable += 1;
                            first_unmappable.get_or_insert(c);
                        }
                    }
                }
            }
        }
        Encoded {
            bytes,
            unmappable,
            first_unmappable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every encoding of the table has an id of its own and reads back what it wrote; the mark
    /// it writes at the start names it.
    #[test]
    fn every_encoding_reads_back_what_it_writes() {
        let mut ids = std::collections::HashSet::new();
        for encoding in Encoding::all() {
            assert!(ids.insert(encoding.id()), "{encoding:?}");
            let found = Encoding::from_id(&encoding.id().to_uppercase());
            assert_eq!(found, Some(encoding));
            let written = encoding.encode("plain text");
            assert_eq!(written.unmappable, 0, "{encoding:?}");
            let read = encoding.decode(&written.bytes);
            assert_eq!((read.text.as_str(), read.lossy), ("plain text", false));
            let marks = matches!(encoding.id(), "utf8bom" | "utf16le" | "utf16be");
            let marked = marks.then_some(encoding);
            assert_eq!(Encoding::sniff(&written.bytes), marked, "{encoding:?}");
        }
        assert_eq!(Encoding::from_id("klingon"), None);

        let bytes: [(&str, &str, &[u8]); 10] = [
            ("utf8", "Я", &[0xD0, 0xAF]),
            ("utf8bom", "Я", &[0xEF, 0xBB, 0xBF, 0xD0, 0xAF]),
            // A character past the first 65,536 is two units.
            (
                "utf16le",
                "Я🙂",
                &[0xFF, 0xFE, 0x2F, 0x04, 0x3D, 0xD8, 0x42, 0xDE],
            ),
            (
                "utf16be",
                "Я🙂",
                &[0xFE, 0xFF, 0x04, 0x2F, 0xD8, 0x3D, 0xDE, 0x42],
            ),
            ("windows1251", "Я", &[0xDF]),
            ("koi8r", "Я", &[0xF1]),
            ("cp866", "Я", &[0x9F]),
            ("iso88595", "Я", &[0xCF]),
            ("maccyrillic", "Я", &[0x9F]),
            ("gb18030", "Я", &[0xA7, 0xC1]),
        ];
        for (id, text, bytes) in bytes {
            let encoding = Encoding::from_id(id).unwrap();
            assert_eq!(encoding.encode(text).bytes, bytes, "{id}");
            assert_eq!(encoding.decode(bytes).text, text, "{id}");
        }
        // Latin 1 is every byte as the character of its number.
        let latin1 = Encoding::from_id("iso88591").unwrap();
        let every: Vec<u8> = (0..=255).collect();
        let read = latin1.decode(&every);
        assert_eq!(
            read.text,
            every.iter().map(|b| char::from(*b)).collect::<String>()
        );
        assert_eq!(latin1.encode(&read.text).bytes, every);
    }

    /// What an encoding cannot write becomes `?`, and is counted.
    #[test]
    fn what_cannot_be_written_is_counted() {
        let western = Encoding::from_id("windows1252").unwrap();
        let written = western.encode("naïve Привет €");
        assert_eq!(written.unmappable, 6);
        assert_eq!(western.decode(&written.bytes).text, "naïve ?????? €");
        let latin1 = Encoding::from_id("iso88591").unwrap();
        assert_eq!(latin1.encode("€").bytes, b"?");
        assert_eq!(latin1.encode("€").unmappable, 1);
    }

    /// Bytes that are not text in an encoding are marked, not dropped.
    #[test]
    fn broken_input_is_lossy() {
        let read = Encoding::UTF8.decode(b"ok \xFF\xFE end");
        assert!(read.lossy);
        assert!(read.text.contains('\u{FFFD}'));
        // An odd byte, a lone surrogate.
        assert!(Encoding::UTF16_LE.decode(b"\xFF\xFEh\0x").lossy);
        assert!(Encoding::UTF16_LE.decode(&[0x00, 0xD8, b'a', 0]).lossy);
        // Cyrillic bytes read as Western are other letters, not an error.
        let western = Encoding::from_id("windows1252").unwrap();
        let read = western.decode(&[0xCF, 0xF0, 0xE8]);
        assert_eq!((read.text.as_str(), read.lossy), ("Ïðè", false));
    }
}
