//! A small Matroska / WebM demuxer: track headers, cues, and the frames of
//! every block in file order. Pure Rust, no allocation beyond the frames.
//!
//! It reads what a player needs and skips the rest: unknown-size segments and
//! clusters (live recordings such as `MediaRecorder` output), all three lacing
//! modes, `SimpleBlock` and `BlockGroup`. Seeking uses the `Cues` index or, when
//! a file has none, an index built by scanning the cluster headers once.

use std::io::{self, Read, Seek, SeekFrom};

use glint_platform::num::saturate;

// Element IDs (with their length marker, as written in the file).
const EBML: u32 = 0x1A45_DFA3;
const DOC_TYPE: u32 = 0x4282;
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114D_9B74;
const SEEK: u32 = 0x4DBB;
const SEEK_ID: u32 = 0x53AB;
const SEEK_POSITION: u32 = 0x53AC;
const INFO: u32 = 0x1549_A966;
const TIMESTAMP_SCALE: u32 = 0x2AD7B1;
const DURATION: u32 = 0x4489;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const TRACK_NUMBER: u32 = 0xD7;
const TRACK_TYPE: u32 = 0x83;
const FLAG_ENABLED: u32 = 0xB9;
const FLAG_DEFAULT: u32 = 0x88;
const DEFAULT_DURATION: u32 = 0x23E383;
const CODEC_ID: u32 = 0x86;
const CODEC_PRIVATE: u32 = 0x63A2;
const CODEC_DELAY: u32 = 0x56AA;
const SEEK_PRE_ROLL: u32 = 0x56BB;
const CONTENT_ENCODINGS: u32 = 0x6D80;
const VIDEO: u32 = 0xE0;
const PIXEL_WIDTH: u32 = 0xB0;
const PIXEL_HEIGHT: u32 = 0xBA;
const DISPLAY_WIDTH: u32 = 0x54B0;
const DISPLAY_HEIGHT: u32 = 0x54BA;
const DISPLAY_UNIT: u32 = 0x54B2;
const PIXEL_CROP_BOTTOM: u32 = 0x54AA;
const PIXEL_CROP_TOP: u32 = 0x54BB;
const PIXEL_CROP_LEFT: u32 = 0x54CC;
const PIXEL_CROP_RIGHT: u32 = 0x54DD;
const COLOUR: u32 = 0x55B0;
const MATRIX_COEFFICIENTS: u32 = 0x55B1;
const BITS_PER_CHANNEL: u32 = 0x55B2;
const RANGE: u32 = 0x55B9;
const TRANSFER_CHARACTERISTICS: u32 = 0x55BA;
const PRIMARIES: u32 = 0x55BB;
const AUDIO: u32 = 0xE1;
const SAMPLING_FREQUENCY: u32 = 0xB5;
const OUTPUT_SAMPLING_FREQUENCY: u32 = 0x78B5;
const CHANNELS: u32 = 0x9F;
const BIT_DEPTH: u32 = 0x6264;
const CUES: u32 = 0x1C53_BB6B;
const CUE_POINT: u32 = 0xBB;
const CUE_TIME: u32 = 0xB3;
const CUE_TRACK_POSITIONS: u32 = 0xB7;
const CUE_TRACK: u32 = 0xF7;
const CUE_CLUSTER_POSITION: u32 = 0xF1;
const CLUSTER: u32 = 0x1F43_B675;
const TIMESTAMP: u32 = 0xE7;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const BLOCK_DURATION: u32 = 0x9B;
const REFERENCE_BLOCK: u32 = 0xFB;

/// Largest element payload we read into memory (frames, codec private data).
const MAX_ELEMENT: u64 = 256 << 20;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Kind of a track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackKind {
    Video,
    Audio,
    Other,
}

/// `Colour` element of a video track (values as in ISO/IEC 23091-4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Colour {
    pub matrix_coefficients: Option<u8>,
    pub transfer_characteristics: Option<u8>,
    pub primaries: Option<u8>,
    pub bits_per_channel: Option<u8>,
    /// 1 = broadcast (limited) range, 2 = full range.
    pub range: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct VideoParams {
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub display_width: Option<u32>,
    pub display_height: Option<u32>,
    /// 0 = pixels (the only unit that gives a size), others are ratios.
    pub display_unit: u64,
    pub crop: [u32; 4],
    pub colour: Colour,
}

impl VideoParams {
    /// Display size in square pixels: crop applied, then `DisplayWidth/Height`
    /// (as a size when in pixels, as an aspect ratio otherwise).
    pub fn display_size(&self) -> (u32, u32) {
        let [top, bottom, left, right] = self.crop;
        let width = self.pixel_width.saturating_sub(left + right).max(1);
        let height = self.pixel_height.saturating_sub(top + bottom).max(1);
        match (self.display_width, self.display_height) {
            (Some(dw), Some(dh)) if dw > 0 && dh > 0 => {
                if self.display_unit == 0 {
                    (dw, dh)
                } else {
                    // An aspect ratio: keep the height, stretch the width.
                    let w: u32 =
                        saturate((f64::from(height) * f64::from(dw) / f64::from(dh)).round());
                    (w.max(1), height)
                }
            }
            _ => (width, height),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AudioParams {
    pub sampling_frequency: f64,
    pub output_sampling_frequency: Option<f64>,
    pub channels: u32,
    pub bit_depth: Option<u32>,
}

#[derive(Clone, Debug)]
pub(crate) struct Track {
    pub number: u64,
    pub kind: TrackKind,
    pub enabled: bool,
    pub default: bool,
    pub codec_id: String,
    pub codec_private: Vec<u8>,
    /// Nanoseconds per frame, when constant.
    pub default_duration: Option<u64>,
    /// Nanoseconds to subtract from every timestamp (Opus pre-skip).
    pub codec_delay: u64,
    /// Nanoseconds of data to decode before a seek target for the output to
    /// be correct (Opus: 80 ms).
    pub seek_pre_roll: u64,
    /// Compression or encryption is applied to the frames (unsupported).
    pub encoded: bool,
    pub video: Option<VideoParams>,
    pub audio: Option<AudioParams>,
}

/// One frame of one track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Packet {
    pub track: u64,
    /// Presentation time in nanoseconds (block timestamp, not yet corrected
    /// for the track's codec delay).
    pub time: i64,
    /// Duration in nanoseconds, when the file says.
    pub duration: Option<u64>,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// Where decoding can start: a keyframe time and the cluster that holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SeekPoint {
    time: i64,
    cluster: u64,
}

pub(crate) struct Demuxer<R> {
    reader: R,
    /// Nanoseconds per timestamp unit.
    timestamp_scale: u64,
    /// Segment duration in nanoseconds, from the header.
    duration: Option<i64>,
    tracks: Vec<Track>,
    /// Absolute file offset of the segment's payload.
    segment_start: u64,
    /// Absolute file offset of the first cluster.
    first_cluster: u64,
    /// Cue points (time in ns, absolute cluster offset, track).
    cues: Vec<(i64, u64, u64)>,
    /// Keyframe index of the seek track, built by [`Demuxer::scan`].
    scanned: Option<Vec<SeekPoint>>,
    cluster_time: i64,
    queued: std::collections::VecDeque<Packet>,
    at_end: bool,
}

impl<R: Read + Seek> Demuxer<R> {
    /// Parses the headers and positions the reader at the first cluster.
    pub fn open(mut reader: R) -> io::Result<Self> {
        reader.seek(SeekFrom::Start(0))?;
        let (id, size) = read_element_header(&mut reader)?;
        if id != EBML {
            return Err(invalid("not a Matroska or WebM file"));
        }
        let size = size.ok_or_else(|| invalid("bad EBML header"))?;
        let header = read_payload(&mut reader, size)?;
        let mut doc_type = String::new();
        for child in children(&header) {
            let (id, data) = child?;
            if id == DOC_TYPE {
                doc_type = string(data);
            }
        }
        if doc_type != "webm" && doc_type != "matroska" {
            return Err(invalid(format!("unsupported document type {doc_type:?}")));
        }

        // Find the segment (skipping anything before it, e.g. Void).
        let (segment_start, segment_end) = loop {
            let (id, size) = read_element_header(&mut reader)?;
            let start = reader.stream_position()?;
            if id == SEGMENT {
                break (start, size.map(|size| start + size));
            }
            let size = size.ok_or_else(|| invalid("unknown-size element before the segment"))?;
            reader.seek(SeekFrom::Start(start + size))?;
        };

        let mut demuxer = Self {
            reader,
            timestamp_scale: 1_000_000,
            duration: None,
            tracks: Vec::new(),
            segment_start,
            first_cluster: 0,
            cues: Vec::new(),
            scanned: None,
            cluster_time: 0,
            queued: Default::default(),
            at_end: false,
        };

        // Walk the top-level elements up to the first cluster.
        let mut seek_head: Vec<(u32, u64)> = Vec::new();
        let (mut have_info, mut have_tracks, mut have_cues) = (false, false, false);
        let mut info_duration = None;
        loop {
            let position = demuxer.reader.stream_position()?;
            if segment_end.is_some_and(|end| position >= end) {
                break;
            }
            let (id, size) = match read_element_header(&mut demuxer.reader) {
                Ok(header) => header,
                Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => break,
                Err(err) => return Err(err),
            };
            if id == CLUSTER {
                demuxer.first_cluster = position;
                break;
            }
            let size = size.ok_or_else(|| invalid("unknown-size element in the segment header"))?;
            match id {
                SEEK_HEAD => {
                    seek_head = parse_seek_head(&read_payload(&mut demuxer.reader, size)?)?
                }
                INFO => {
                    let (scale, duration) = parse_info(&read_payload(&mut demuxer.reader, size)?)?;
                    demuxer.timestamp_scale = scale;
                    info_duration = duration;
                    have_info = true;
                }
                TRACKS => {
                    demuxer.tracks = parse_tracks(&read_payload(&mut demuxer.reader, size)?)?;
                    have_tracks = true;
                }
                CUES => {
                    let payload = read_payload(&mut demuxer.reader, size)?;
                    have_cues = demuxer.cues_from(&payload).is_ok();
                }
                _ => {
                    demuxer.reader.seek(SeekFrom::Current(saturate(size)))?;
                }
            }
        }
        if demuxer.first_cluster == 0 {
            return Err(invalid("the file has no media data"));
        }

        // Elements the SeekHead points to that come after the first cluster
        // (typically Cues at the end of the file).
        for (id, offset) in seek_head {
            let wanted = match id {
                INFO => !have_info,
                TRACKS => !have_tracks,
                CUES => !have_cues,
                _ => false,
            };
            if !wanted {
                continue;
            }
            // A place past what a file can have is a broken entry: the element is not there.
            let Some(position) = segment_start.checked_add(offset) else {
                continue;
            };
            if demuxer.reader.seek(SeekFrom::Start(position)).is_err() {
                continue;
            }
            let Ok((found, Some(size))) = read_element_header(&mut demuxer.reader) else {
                continue;
            };
            if found != id {
                continue;
            }
            let Ok(payload) = read_payload(&mut demuxer.reader, size) else {
                continue;
            };
            match id {
                INFO => {
                    let (scale, duration) = parse_info(&payload)?;
                    demuxer.timestamp_scale = scale;
                    info_duration = duration;
                    have_info = true;
                }
                TRACKS => {
                    demuxer.tracks = parse_tracks(&payload)?;
                    have_tracks = true;
                }
                // Damaged cues only cost seek speed.
                _ => have_cues = demuxer.cues_from(&payload).is_ok(),
            }
        }
        let _ = have_cues;
        if !have_tracks || demuxer.tracks.is_empty() {
            return Err(invalid("the file has no tracks"));
        }
        demuxer.duration = info_duration
            .map(|units| units * demuxer.timestamp_scale as f64)
            .filter(|ns| ns.is_finite() && *ns > 0.0)
            .map(saturate);
        demuxer
            .reader
            .seek(SeekFrom::Start(demuxer.first_cluster))?;
        Ok(demuxer)
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// Duration in nanoseconds from the header, or from [`Demuxer::scan`].
    pub fn duration(&self) -> Option<i64> {
        self.duration
    }

    /// Whether seeking has an index (cues or a scan) for `track`.
    pub fn has_index(&self, track: u64) -> bool {
        self.cues.iter().any(|cue| cue.2 == track) || self.scanned.is_some()
    }

    fn cues_from(&mut self, payload: &[u8]) -> io::Result<()> {
        let mut cues = Vec::new();
        for point in children(payload) {
            let (id, data) = point?;
            if id != CUE_POINT {
                continue;
            }
            let mut time = None;
            let mut positions = Vec::new();
            for child in children(data) {
                let (id, data) = child?;
                match id {
                    CUE_TIME => time = Some(uint(data)),
                    CUE_TRACK_POSITIONS => {
                        let (mut track, mut cluster) = (None, None);
                        for child in children(data) {
                            let (id, data) = child?;
                            match id {
                                CUE_TRACK => track = Some(uint(data)),
                                CUE_CLUSTER_POSITION => cluster = Some(uint(data)),
                                _ => {}
                            }
                        }
                        if let (Some(track), Some(cluster)) = (track, cluster) {
                            positions.push((track, cluster));
                        }
                    }
                    _ => {}
                }
            }
            if let Some(time) = time {
                let time = saturate(time.saturating_mul(self.timestamp_scale));
                for (track, cluster) in positions {
                    if let Some(position) = self.segment_start.checked_add(cluster) {
                        cues.push((time, position, track));
                    }
                }
            }
        }
        cues.sort_unstable();
        self.cues = cues;
        Ok(())
    }

    /// Reads the next frame in file order; `None` at the end of the file.
    ///
    /// A truncated or damaged tail ends the stream instead of failing; a
    /// damaged block is skipped.
    pub fn next_packet(&mut self) -> io::Result<Option<Packet>> {
        loop {
            if let Some(packet) = self.queued.pop_front() {
                return Ok(Some(packet));
            }
            if self.at_end {
                return Ok(None);
            }
            match self.read_element() {
                Ok(()) => {}
                Err(err)
                    if err.kind() == io::ErrorKind::UnexpectedEof
                        || err.kind() == io::ErrorKind::InvalidData =>
                {
                    self.at_end = true;
                }
                Err(err) => return Err(err),
            }
        }
    }

    /// Reads one element at the current position, queueing any frames.
    fn read_element(&mut self) -> io::Result<()> {
        let (id, size) = read_element_header(&mut self.reader)?;
        match (id, size) {
            // Enter clusters: their children are read in turn.
            (CLUSTER, _) => {}
            (TIMESTAMP, Some(size)) => {
                let data = read_payload(&mut self.reader, size)?;
                self.cluster_time =
                    saturate::<i64>(uint(&data)).saturating_mul(saturate(self.timestamp_scale));
            }
            (SIMPLE_BLOCK, Some(size)) => {
                let data = read_payload(&mut self.reader, size)?;
                // A damaged block is dropped; the stream goes on.
                self.queue_block(&data, true, None, true).ok();
            }
            (BLOCK_GROUP, Some(size)) => {
                let data = read_payload(&mut self.reader, size)?;
                let mut block = None;
                let mut duration = None;
                let mut referenced = false;
                for child in children(&data) {
                    let Ok((id, data)) = child else { break };
                    match id {
                        BLOCK => block = Some(data),
                        BLOCK_DURATION => duration = Some(uint(data)),
                        REFERENCE_BLOCK => referenced = true,
                        _ => {}
                    }
                }
                if let Some(block) = block {
                    let duration = duration.map(|d| d.saturating_mul(self.timestamp_scale));
                    // A damaged block is dropped; the stream goes on.
                    self.queue_block(block, false, duration, !referenced).ok();
                }
            }
            // A second EBML document (chained file): stop.
            (EBML | SEGMENT, _) => self.at_end = true,
            (_, Some(size)) => {
                self.reader.seek(SeekFrom::Current(saturate(size)))?;
            }
            // Unknown-size element that is not a cluster: cannot skip it.
            (_, None) => self.at_end = true,
        }
        Ok(())
    }

    /// Splits a (Simple)Block into frames and queues them.
    fn queue_block(
        &mut self,
        data: &[u8],
        simple: bool,
        duration: Option<u64>,
        keyframe_if_group: bool,
    ) -> io::Result<()> {
        let mut cursor = data;
        let track = read_vint(&mut cursor)?.ok_or_else(|| invalid("bad block track"))?;
        if cursor.len() < 3 {
            return Err(invalid("short block"));
        }
        let relative = i64::from(i16::from_be_bytes([cursor[0], cursor[1]]));
        let flags = cursor[2];
        cursor = &cursor[3..];
        let keyframe = if simple {
            flags & 0x80 != 0
        } else {
            keyframe_if_group
        };
        // Times past what an `i64` of nanoseconds holds (292 years) come from a broken file: they
        // stop there instead of wrapping round.
        let time = self
            .cluster_time
            .saturating_add(relative.saturating_mul(saturate(self.timestamp_scale)));
        let frames = unlace(cursor, (flags >> 1) & 0x03)?;
        let step: i64 = self
            .tracks
            .iter()
            .find(|t| t.number == track)
            .and_then(|t| t.default_duration)
            .map_or(0, saturate);
        let count = frames.len();
        for (index, frame) in frames.into_iter().enumerate() {
            self.queued.push_back(Packet {
                track,
                time: time.saturating_add(step.saturating_mul(saturate(index))),
                duration: if count == 1 { duration } else { None },
                keyframe: keyframe && index == 0,
                data: frame.to_vec(),
            });
        }
        Ok(())
    }

    /// Scans the whole file once (cluster and block headers only) to index
    /// the keyframes of `track` and measure the duration. Needed for files
    /// without cues or duration. `keep_going` is polled to allow cancelling.
    pub fn scan(&mut self, track: u64, mut keep_going: impl FnMut() -> bool) -> io::Result<()> {
        let resume = self.reader.stream_position()?;
        self.reader.seek(SeekFrom::Start(self.first_cluster))?;
        let mut points: Vec<SeekPoint> = Vec::new();
        let mut cluster_time = 0i64;
        let mut cluster_start = self.first_cluster;
        let mut cluster_indexed = false;
        let mut end = 0i64;
        let scale = saturate(self.timestamp_scale);
        let mut blocks = 0u32;
        loop {
            blocks = blocks.wrapping_add(1);
            if blocks.is_multiple_of(1024) && !keep_going() {
                break;
            }
            let position = self.reader.stream_position()?;
            let (id, size) = match read_element_header(&mut self.reader) {
                Ok(header) => header,
                Err(_) => break,
            };
            match (id, size) {
                (CLUSTER, _) => {
                    cluster_start = position;
                    cluster_indexed = false;
                }
                (TIMESTAMP, Some(size)) => {
                    cluster_time = saturate::<i64>(uint(&read_payload(&mut self.reader, size)?))
                        .saturating_mul(scale);
                }
                (SIMPLE_BLOCK | BLOCK_GROUP, Some(size)) => {
                    let data_start = self.reader.stream_position()?;
                    let (block_track, relative, keyframe, block_duration) = if id == SIMPLE_BLOCK {
                        let (t, r, flags) = read_block_header(&mut self.reader)?;
                        (t, r, flags & 0x80 != 0, None)
                    } else {
                        scan_block_group(&mut self.reader, size, scale)?
                    };
                    let time = cluster_time.saturating_add(relative.saturating_mul(scale));
                    let duration = block_duration
                        .or_else(|| {
                            self.tracks
                                .iter()
                                .find(|t| t.number == block_track)
                                .and_then(|t| t.default_duration)
                                .map(saturate)
                        })
                        .unwrap_or(0);
                    end = end.max(time.saturating_add(duration));
                    if block_track == track && keyframe && !cluster_indexed {
                        points.push(SeekPoint {
                            time,
                            cluster: cluster_start,
                        });
                        cluster_indexed = true;
                    }
                    self.reader.seek(SeekFrom::Start(data_start + size))?;
                }
                (EBML | SEGMENT, _) | (_, None) => break,
                (_, Some(size)) => {
                    self.reader.seek(SeekFrom::Current(saturate(size)))?;
                }
            }
        }
        points.sort_by_key(|point| point.time);
        self.scanned = Some(points);
        if self.duration.is_none() && end > 0 {
            self.duration = Some(end);
        }
        self.reader.seek(SeekFrom::Start(resume))?;
        Ok(())
    }

    /// Positions the reader so that the next packets start at a keyframe of
    /// `track` at or before `time` (nanoseconds). Frames before the keyframe
    /// in its cluster may still come first; callers skip to the keyframe.
    pub fn seek(&mut self, time: i64, track: u64) -> io::Result<()> {
        let cluster = self.seek_cluster(time, track);
        self.queued.clear();
        self.at_end = false;
        self.cluster_time = 0;
        self.reader.seek(SeekFrom::Start(cluster))?;
        Ok(())
    }

    fn seek_cluster(&self, time: i64, track: u64) -> u64 {
        let from_cues: Vec<SeekPoint> = self
            .cues
            .iter()
            .filter(|cue| cue.2 == track)
            .map(|cue| SeekPoint {
                time: cue.0,
                cluster: cue.1,
            })
            .collect();
        let points = if !from_cues.is_empty() {
            &from_cues
        } else if let Some(scanned) = &self.scanned {
            scanned
        } else {
            return self.first_cluster;
        };
        let index = points.partition_point(|point| point.time <= time);
        if index == 0 {
            self.first_cluster
        } else {
            points[index - 1].cluster
        }
    }
}

/// Reads an element ID (marker kept) and size (`None` = unknown size).
fn read_element_header(reader: &mut impl Read) -> io::Result<(u32, Option<u64>)> {
    let mut first = [0u8];
    reader.read_exact(&mut first)?;
    let length = first[0].leading_zeros() as usize + 1;
    if length > 4 {
        return Err(invalid("bad element ID"));
    }
    let mut id = u32::from(first[0]);
    for _ in 1..length {
        let mut byte = [0u8];
        reader.read_exact(&mut byte)?;
        id = (id << 8) | u32::from(byte[0]);
    }
    let size = read_size(reader)?;
    Ok((id, size))
}

/// Reads an element data size; all value bits set means "unknown".
fn read_size(reader: &mut impl Read) -> io::Result<Option<u64>> {
    let mut first = [0u8];
    reader.read_exact(&mut first)?;
    let length = first[0].leading_zeros() as usize + 1;
    if length > 8 {
        return Err(invalid("bad element size"));
    }
    let mask = if length == 8 { 0 } else { 0xFFu8 >> length };
    let mut value = u64::from(first[0] & mask);
    let mut all_ones = first[0] & mask == mask;
    for _ in 1..length {
        let mut byte = [0u8];
        reader.read_exact(&mut byte)?;
        value = (value << 8) | u64::from(byte[0]);
        all_ones &= byte[0] == 0xFF;
    }
    Ok(if all_ones { None } else { Some(value) })
}

/// Reads a variable-length integer (marker removed) from a byte slice.
fn read_vint(cursor: &mut &[u8]) -> io::Result<Option<u64>> {
    let mut reader = *cursor;
    let value = read_size(&mut reader)?;
    *cursor = reader;
    Ok(value)
}

fn read_payload(reader: &mut impl Read, size: u64) -> io::Result<Vec<u8>> {
    if size > MAX_ELEMENT {
        return Err(invalid("element too large"));
    }
    let mut data = vec![0; saturate(size)];
    reader.read_exact(&mut data)?;
    Ok(data)
}

/// Iterates the child elements of a master element's payload.
fn children(mut data: &[u8]) -> impl Iterator<Item = io::Result<(u32, &[u8])>> {
    std::iter::from_fn(move || {
        if data.is_empty() {
            return None;
        }
        let mut reader = data;
        let result = read_element_header(&mut reader).and_then(|(id, size)| {
            let size = size.ok_or_else(|| invalid("unknown-size child element"))?;
            let size = saturate::<usize>(size);
            if size > reader.len() {
                return Err(invalid("child element overruns its parent"));
            }
            let (payload, rest) = reader.split_at(size);
            Ok((id, payload, rest))
        });
        match result {
            Ok((id, payload, rest)) => {
                data = rest;
                Some(Ok((id, payload)))
            }
            Err(err) => {
                data = &[];
                Some(Err(err))
            }
        }
    })
}

fn uint(data: &[u8]) -> u64 {
    data.iter()
        .take(8)
        .fold(0, |value, byte| (value << 8) | u64::from(*byte))
}

fn float(data: &[u8]) -> Option<f64> {
    match data.len() {
        4 => Some(f64::from(f32::from_be_bytes(data.try_into().ok()?))),
        8 => Some(f64::from_be_bytes(data.try_into().ok()?)),
        _ => None,
    }
}

fn string(data: &[u8]) -> String {
    let end = data.iter().position(|b| *b == 0).unwrap_or(data.len());
    String::from_utf8_lossy(&data[..end]).into_owned()
}

fn small(data: &[u8]) -> u8 {
    uint(data).min(255) as u8
}

fn parse_seek_head(payload: &[u8]) -> io::Result<Vec<(u32, u64)>> {
    let mut entries = Vec::new();
    for seek in children(payload) {
        let (id, data) = seek?;
        if id != SEEK {
            continue;
        }
        let (mut target, mut position) = (None, None);
        for child in children(data) {
            let (id, data) = child?;
            match id {
                SEEK_ID => target = u32::try_from(uint(data)).ok(),
                SEEK_POSITION => position = Some(uint(data)),
                _ => {}
            }
        }
        if let (Some(target), Some(position)) = (target, position) {
            entries.push((target, position));
        }
    }
    Ok(entries)
}

fn parse_info(payload: &[u8]) -> io::Result<(u64, Option<f64>)> {
    let mut scale = 1_000_000;
    let mut duration = None;
    for child in children(payload) {
        let (id, data) = child?;
        match id {
            TIMESTAMP_SCALE => scale = uint(data).max(1),
            DURATION => duration = float(data),
            _ => {}
        }
    }
    Ok((scale, duration))
}

fn parse_tracks(payload: &[u8]) -> io::Result<Vec<Track>> {
    let mut tracks = Vec::new();
    for entry in children(payload) {
        let (id, data) = entry?;
        if id == TRACK_ENTRY {
            tracks.push(parse_track(data)?);
        }
    }
    Ok(tracks)
}

fn parse_track(payload: &[u8]) -> io::Result<Track> {
    let mut track = Track {
        number: 0,
        kind: TrackKind::Other,
        enabled: true,
        default: true,
        codec_id: String::new(),
        codec_private: Vec::new(),
        default_duration: None,
        codec_delay: 0,
        seek_pre_roll: 0,
        encoded: false,
        video: None,
        audio: None,
    };
    for child in children(payload) {
        let (id, data) = child?;
        match id {
            TRACK_NUMBER => track.number = uint(data),
            TRACK_TYPE => {
                track.kind = match uint(data) {
                    1 => TrackKind::Video,
                    2 => TrackKind::Audio,
                    _ => TrackKind::Other,
                }
            }
            FLAG_ENABLED => track.enabled = uint(data) != 0,
            FLAG_DEFAULT => track.default = uint(data) != 0,
            DEFAULT_DURATION => track.default_duration = Some(uint(data)).filter(|d| *d > 0),
            CODEC_ID => track.codec_id = string(data),
            CODEC_PRIVATE => track.codec_private = data.to_vec(),
            CODEC_DELAY => track.codec_delay = uint(data),
            SEEK_PRE_ROLL => track.seek_pre_roll = uint(data),
            CONTENT_ENCODINGS => track.encoded = !data.is_empty(),
            VIDEO => track.video = Some(parse_video(data)?),
            AUDIO => track.audio = Some(parse_audio(data)?),
            _ => {}
        }
    }
    Ok(track)
}

fn parse_video(payload: &[u8]) -> io::Result<VideoParams> {
    let mut video = VideoParams::default();
    for child in children(payload) {
        let (id, data) = child?;
        let value = saturate::<u32>(uint(data));
        match id {
            PIXEL_WIDTH => video.pixel_width = value,
            PIXEL_HEIGHT => video.pixel_height = value,
            DISPLAY_WIDTH => video.display_width = Some(value),
            DISPLAY_HEIGHT => video.display_height = Some(value),
            DISPLAY_UNIT => video.display_unit = uint(data),
            PIXEL_CROP_TOP => video.crop[0] = value,
            PIXEL_CROP_BOTTOM => video.crop[1] = value,
            PIXEL_CROP_LEFT => video.crop[2] = value,
            PIXEL_CROP_RIGHT => video.crop[3] = value,
            COLOUR => {
                for child in children(data) {
                    let (id, data) = child?;
                    match id {
                        MATRIX_COEFFICIENTS => video.colour.matrix_coefficients = Some(small(data)),
                        TRANSFER_CHARACTERISTICS => {
                            video.colour.transfer_characteristics = Some(small(data))
                        }
                        PRIMARIES => video.colour.primaries = Some(small(data)),
                        BITS_PER_CHANNEL => video.colour.bits_per_channel = Some(small(data)),
                        RANGE => video.colour.range = Some(small(data)),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(video)
}

fn parse_audio(payload: &[u8]) -> io::Result<AudioParams> {
    let mut audio = AudioParams {
        sampling_frequency: 8000.0,
        channels: 1,
        ..Default::default()
    };
    for child in children(payload) {
        let (id, data) = child?;
        match id {
            SAMPLING_FREQUENCY => {
                if let Some(rate) = float(data).filter(|rate| *rate > 0.0) {
                    audio.sampling_frequency = rate;
                }
            }
            OUTPUT_SAMPLING_FREQUENCY => {
                audio.output_sampling_frequency = float(data).filter(|rate| *rate > 0.0)
            }
            CHANNELS => audio.channels = (uint(data).clamp(1, 64)) as u32,
            BIT_DEPTH => audio.bit_depth = Some(uint(data).min(64) as u32),
            _ => {}
        }
    }
    Ok(audio)
}

/// Reads a block header (track, relative timestamp, flags) from a reader.
fn read_block_header(reader: &mut impl Read) -> io::Result<(u64, i64, u8)> {
    let track = read_size(reader)?.ok_or_else(|| invalid("bad block track"))?;
    let mut rest = [0u8; 3];
    reader.read_exact(&mut rest)?;
    Ok((
        track,
        i64::from(i16::from_be_bytes([rest[0], rest[1]])),
        rest[2],
    ))
}

/// Reads the headers of a BlockGroup's children without reading frame data.
/// Returns (track, relative timestamp, keyframe, duration in ns).
fn scan_block_group(
    reader: &mut (impl Read + Seek),
    size: u64,
    scale: i64,
) -> io::Result<(u64, i64, bool, Option<i64>)> {
    let end = reader.stream_position()? + size;
    let mut header = None;
    let mut referenced = false;
    let mut duration = None;
    while reader.stream_position()? < end {
        let (id, child_size) = read_element_header(reader)?;
        let child_size = child_size.ok_or_else(|| invalid("unknown-size block child"))?;
        let child_start = reader.stream_position()?;
        match id {
            BLOCK => {
                let (track, relative, _) = read_block_header(reader)?;
                header = Some((track, relative));
            }
            BLOCK_DURATION => {
                let units: i64 = saturate(uint(&read_payload(reader, child_size)?));
                duration = Some(units.saturating_mul(scale));
            }
            REFERENCE_BLOCK => referenced = true,
            _ => {}
        }
        reader.seek(SeekFrom::Start(child_start + child_size))?;
    }
    let (track, relative) = header.ok_or_else(|| invalid("block group without a block"))?;
    Ok((track, relative, !referenced, duration))
}

/// Splits laced block data into frames. `lacing`: 0 none, 1 Xiph, 2 fixed, 3 EBML.
fn unlace(data: &[u8], lacing: u8) -> io::Result<Vec<&[u8]>> {
    if lacing == 0 {
        return Ok(vec![data]);
    }
    let (&count, mut rest) = data
        .split_first()
        .ok_or_else(|| invalid("short laced block"))?;
    let count = usize::from(count) + 1;
    let mut sizes = Vec::with_capacity(count);
    match lacing {
        1 => {
            for _ in 0..count - 1 {
                let mut size = 0usize;
                loop {
                    let (&byte, tail) = rest
                        .split_first()
                        .ok_or_else(|| invalid("short Xiph lace"))?;
                    rest = tail;
                    size += usize::from(byte);
                    if byte != 255 {
                        break;
                    }
                }
                sizes.push(size);
            }
        }
        3 => {
            let first = read_vint(&mut rest)?.ok_or_else(|| invalid("bad EBML lace"))?;
            let mut previous: i64 = saturate(first);
            sizes.push(saturate(first));
            for _ in 1..count - 1 {
                let before = rest.len();
                let raw = read_vint(&mut rest)?.ok_or_else(|| invalid("bad EBML lace"))?;
                let length = before - rest.len();
                let bias = (1i64 << (7 * length - 1)) - 1;
                previous = previous.saturating_add(saturate::<i64>(raw) - bias);
                if previous < 0 {
                    return Err(invalid("negative EBML lace size"));
                }
                sizes.push(saturate(previous));
            }
        }
        _ => {
            let each = rest.len() / count;
            sizes.extend(std::iter::repeat_n(each, count - 1));
        }
    }
    let used: usize = sizes.iter().sum();
    if used > rest.len() {
        return Err(invalid("lace sizes overrun the block"));
    }
    sizes.push(rest.len() - used);
    let mut frames = Vec::with_capacity(count);
    for size in sizes {
        let (frame, tail) = rest.split_at(size);
        frames.push(frame);
        rest = tail;
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    // ---- A tiny Matroska writer for building test files. ----

    fn vint_size(size: u64) -> Vec<u8> {
        // Always 8 bytes: simple and valid.
        let mut out = vec![0x01];
        out.extend_from_slice(&size.to_be_bytes()[1..]);
        out
    }

    fn id_bytes(id: u32) -> Vec<u8> {
        let bytes = id.to_be_bytes();
        let skip = bytes.iter().position(|b| *b != 0).unwrap_or(3);
        bytes[skip..].to_vec()
    }

    fn element(id: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = id_bytes(id);
        out.extend(vint_size(payload.len() as u64));
        out.extend_from_slice(payload);
        out
    }

    fn unknown_size(id: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = id_bytes(id);
        out.push(0xFF);
        out.extend_from_slice(payload);
        out
    }

    fn uint_el(id: u32, value: u64) -> Vec<u8> {
        element(id, &value.to_be_bytes())
    }

    fn block(track: u8, relative: i16, flags: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0x80 | track];
        out.extend_from_slice(&relative.to_be_bytes());
        out.push(flags);
        out.extend_from_slice(payload);
        out
    }

    fn header(doc_type: &str) -> Vec<u8> {
        element(EBML, &element(DOC_TYPE, doc_type.as_bytes()))
    }

    fn tracks() -> Vec<u8> {
        let video = [
            uint_el(TRACK_NUMBER, 1),
            uint_el(TRACK_TYPE, 1),
            element(CODEC_ID, b"V_VP9"),
            element(
                VIDEO,
                &[uint_el(PIXEL_WIDTH, 640), uint_el(PIXEL_HEIGHT, 360)].concat(),
            ),
        ]
        .concat();
        let audio = [
            uint_el(TRACK_NUMBER, 2),
            uint_el(TRACK_TYPE, 2),
            element(CODEC_ID, b"A_OPUS"),
            uint_el(CODEC_DELAY, 6_500_000),
            element(
                AUDIO,
                &[
                    element(SAMPLING_FREQUENCY, &48000f64.to_be_bytes()),
                    uint_el(CHANNELS, 2),
                ]
                .concat(),
            ),
        ]
        .concat();
        element(
            TRACKS,
            &[element(TRACK_ENTRY, &video), element(TRACK_ENTRY, &audio)].concat(),
        )
    }

    fn cluster(time: u64, blocks: &[Vec<u8>], unknown: bool) -> Vec<u8> {
        let mut payload = uint_el(TIMESTAMP, time);
        for b in blocks {
            payload.extend(element(SIMPLE_BLOCK, b));
        }
        if unknown {
            unknown_size(CLUSTER, &payload)
        } else {
            element(CLUSTER, &payload)
        }
    }

    fn file(segment: &[u8]) -> Vec<u8> {
        [header("webm"), element(SEGMENT, segment)].concat()
    }

    fn sample(unknown_clusters: bool, with_duration: bool) -> Vec<u8> {
        let mut info = uint_el(TIMESTAMP_SCALE, 1_000_000);
        if with_duration {
            info.extend(element(DURATION, &2000f64.to_be_bytes()));
        }
        let c1 = cluster(
            0,
            &[
                block(1, 0, 0x80, b"key0"),
                block(2, 0, 0x80, b"aud0"),
                block(1, 40, 0, b"p40"),
            ],
            unknown_clusters,
        );
        let c2 = cluster(
            1000,
            &[
                block(1, 0, 0x80, b"key1000"),
                block(1, 40, 0, b"p1040"),
                block(2, 20, 0x80, b"aud1020"),
            ],
            unknown_clusters,
        );
        file(&[element(INFO, &info), tracks(), c1, c2].concat())
    }

    fn all_packets(demuxer: &mut Demuxer<Cursor<Vec<u8>>>) -> Vec<Packet> {
        std::iter::from_fn(|| demuxer.next_packet().unwrap()).collect()
    }

    #[test]
    fn parses_tracks_and_info() {
        let demuxer = Demuxer::open(Cursor::new(sample(false, true))).unwrap();
        assert_eq!(demuxer.duration(), Some(2_000_000_000));
        let tracks = demuxer.tracks();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].kind, TrackKind::Video);
        assert_eq!(tracks[0].codec_id, "V_VP9");
        assert_eq!(tracks[0].video.as_ref().unwrap().display_size(), (640, 360));
        assert_eq!(tracks[1].kind, TrackKind::Audio);
        assert_eq!(tracks[1].codec_delay, 6_500_000);
        assert_eq!(tracks[1].audio.as_ref().unwrap().channels, 2);
    }

    #[test]
    fn reads_packets_in_file_order() {
        for unknown in [false, true] {
            let mut demuxer = Demuxer::open(Cursor::new(sample(unknown, true))).unwrap();
            let packets = all_packets(&mut demuxer);
            let summary: Vec<(u64, i64, bool, &[u8])> = packets
                .iter()
                .map(|p| (p.track, p.time / 1_000_000, p.keyframe, p.data.as_slice()))
                .collect();
            assert_eq!(
                summary,
                vec![
                    (1, 0, true, &b"key0"[..]),
                    (2, 0, true, &b"aud0"[..]),
                    (1, 40, false, &b"p40"[..]),
                    (1, 1000, true, &b"key1000"[..]),
                    (1, 1040, false, &b"p1040"[..]),
                    (2, 1020, true, &b"aud1020"[..]),
                ],
                "unknown-size clusters: {unknown}"
            );
        }
    }

    #[test]
    fn rejects_other_files() {
        assert!(Demuxer::open(Cursor::new(b"not a video".to_vec())).is_err());
        let wrong_doc = [header("other"), element(SEGMENT, &tracks())].concat();
        assert!(Demuxer::open(Cursor::new(wrong_doc)).is_err());
    }

    #[test]
    fn scan_finds_keyframes_and_duration() {
        let mut demuxer = Demuxer::open(Cursor::new(sample(true, false))).unwrap();
        assert_eq!(demuxer.duration(), None);
        assert!(!demuxer.has_index(1));
        demuxer.scan(1, || true).unwrap();
        assert!(demuxer.has_index(1));
        assert_eq!(demuxer.duration(), Some(1_040_000_000));
        // Seeking to 1.5 s lands on the cluster with the keyframe at 1.0 s.
        demuxer.seek(1_500_000_000, 1).unwrap();
        let first = demuxer.next_packet().unwrap().unwrap();
        assert_eq!((first.time, first.keyframe), (1_000_000_000, true));
        // Seeking before the second keyframe goes back to the start.
        demuxer.seek(999_000_000, 1).unwrap();
        assert_eq!(demuxer.next_packet().unwrap().unwrap().time, 0);
    }

    #[test]
    fn seeks_with_cues() {
        // Cues at the end of the file, found through the SeekHead; they point
        // to the second cluster for t = 1000 ms. Positions are relative to the
        // segment payload.
        let seek_head = |cues_position: u64| {
            element(
                SEEK_HEAD,
                &element(
                    SEEK,
                    &[
                        element(SEEK_ID, &id_bytes(CUES)),
                        uint_el(SEEK_POSITION, cues_position),
                    ]
                    .concat(),
                ),
            )
        };
        let head_len = seek_head(0).len();
        let info = element(INFO, &uint_el(TIMESTAMP_SCALE, 1_000_000));
        let tracks = tracks();
        let c1 = cluster(0, &[block(1, 0, 0x80, b"key0")], false);
        let c2 = cluster(1000, &[block(1, 0, 0x80, b"key1000")], false);
        let c1_offset = (head_len + info.len() + tracks.len()) as u64;
        let c2_offset = c1_offset + c1.len() as u64;
        let cues_offset = c2_offset + c2.len() as u64;
        let cue = |time: u64, position: u64| {
            element(
                CUE_POINT,
                &[
                    uint_el(CUE_TIME, time),
                    element(
                        CUE_TRACK_POSITIONS,
                        &[
                            uint_el(CUE_TRACK, 1),
                            uint_el(CUE_CLUSTER_POSITION, position),
                        ]
                        .concat(),
                    ),
                ]
                .concat(),
            )
        };
        let cues = element(CUES, &[cue(0, c1_offset), cue(1000, c2_offset)].concat());
        let data = file(&[seek_head(cues_offset), info, tracks, c1, c2, cues].concat());
        let mut demuxer = Demuxer::open(Cursor::new(data)).unwrap();
        assert!(demuxer.has_index(1));
        demuxer.seek(1_200_000_000, 1).unwrap();
        assert_eq!(demuxer.next_packet().unwrap().unwrap().data, b"key1000");
        demuxer.seek(10_000_000, 1).unwrap();
        assert_eq!(demuxer.next_packet().unwrap().unwrap().data, b"key0");
        // Reading on after the last cluster ends cleanly (the cues are skipped).
        demuxer.seek(1_000_000_000, 1).unwrap();
        assert_eq!(all_packets(&mut demuxer).len(), 1);
    }

    #[test]
    fn block_groups_use_reference_blocks_for_keyframes() {
        let group = |relative: i16, referenced: bool| {
            let mut payload = element(BLOCK, &block(1, relative, 0, b"frame"));
            payload.extend(uint_el(BLOCK_DURATION, 33));
            if referenced {
                payload.extend(element(REFERENCE_BLOCK, &[0xDF]));
            }
            element(BLOCK_GROUP, &payload)
        };
        let cluster = element(
            CLUSTER,
            &[uint_el(TIMESTAMP, 0), group(0, false), group(33, true)].concat(),
        );
        let data = file(&[tracks(), cluster].concat());
        let mut demuxer = Demuxer::open(Cursor::new(data)).unwrap();
        let packets = all_packets(&mut demuxer);
        assert_eq!(packets.len(), 2);
        assert!(packets[0].keyframe);
        assert!(!packets[1].keyframe);
        assert_eq!(packets[1].duration, Some(33_000_000));
    }

    #[test]
    fn unlaces_all_modes() {
        // Xiph: 3 frames of 2, 300, rest.
        let mut xiph = vec![2, 2, 255, 45];
        xiph.extend(vec![7u8; 2 + 300 + 4]);
        let frames = unlace(&xiph, 1).unwrap();
        assert_eq!(
            frames.iter().map(|f| f.len()).collect::<Vec<_>>(),
            vec![2, 300, 4]
        );

        // Fixed: 4 frames of 3 bytes.
        let mut fixed = vec![3];
        fixed.extend(vec![1u8; 12]);
        assert_eq!(unlace(&fixed, 2).unwrap().len(), 4);

        // EBML: sizes 10, 12 (diff +2), rest 5.
        let mut ebml = vec![2, 0x8A, 0xC1]; // 10, then +2 (0xC1 = 65 - 63)
        ebml.extend(vec![0u8; 10 + 12 + 5]);
        let frames = unlace(&ebml, 3).unwrap();
        assert_eq!(
            frames.iter().map(|f| f.len()).collect::<Vec<_>>(),
            vec![10, 12, 5]
        );

        unlace(&[5, 200], 1).unwrap_err();
    }

    #[test]
    fn element_sizes() {
        assert_eq!(read_size(&mut &[0x81][..]).unwrap(), Some(1));
        assert_eq!(read_size(&mut &[0x40, 0x02][..]).unwrap(), Some(2));
        assert_eq!(read_size(&mut &[0xFF][..]).unwrap(), None);
        assert_eq!(
            read_size(&mut &[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF][..]).unwrap(),
            None
        );
        read_size(&mut &[0x00][..]).unwrap_err();
    }

    /// Places past the end of what a file can have, in a broken file: the elements named there
    /// are not there, and the rest opens.
    #[test]
    fn places_no_file_can_have_are_passed_over() {
        let target = element(SEEK_ID, &id_bytes(INFO));
        let place = element(SEEK_POSITION, &[0xFF; 8]);
        let head = element(SEEK_HEAD, &element(SEEK, &[target, place].concat()));
        let positions = [
            element(CUE_TRACK, &[1]),
            element(CUE_CLUSTER_POSITION, &[0xFF; 8]),
        ];
        let positions = element(CUE_TRACK_POSITIONS, &positions.concat());
        let point = element(CUE_POINT, &[element(CUE_TIME, &[0]), positions].concat());
        let cues = element(CUES, &point);
        let media = cluster(0, &[block(1, 0, 0x80, b"key0")], false);
        let bytes = file(&[head, tracks(), cues, media].concat());
        let demuxer = Demuxer::open(Cursor::new(bytes)).expect("it opens");
        assert!(!demuxer.has_index(1), "a cue that leads nowhere");
    }

    #[test]
    fn display_size_applies_crop_and_aspect() {
        let mut video = VideoParams {
            pixel_width: 1920,
            pixel_height: 1088,
            ..Default::default()
        };
        video.crop = [0, 8, 0, 0];
        assert_eq!(video.display_size(), (1920, 1080));
        video.display_width = Some(1280);
        video.display_height = Some(720);
        assert_eq!(video.display_size(), (1280, 720));
        video.display_unit = 3; // aspect ratio 16:9 on a 1440x1080 picture
        video.pixel_width = 1440;
        video.crop = [0; 4];
        video.pixel_height = 1080;
        video.display_width = Some(16);
        video.display_height = Some(9);
        assert_eq!(video.display_size(), (1920, 1080));
    }
}
