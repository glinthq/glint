//! What the two sides send each other: frames, each a length, a kind and its bytes.
//!
//! A frame is `u32` big-endian length (of the kind byte and the payload), one kind byte, then
//! the payload. A control frame carries a [`Msg`] as JSON; the others carry bytes as they are
//! (a program's output, its input, a file's body), so a file or a stream is never re-encoded.

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

/// The largest frame either side accepts: a file is sent whole, so this bounds a file too.
pub const MAX_FRAME: usize = 64 << 20;

/// One frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    /// A request, an answer or a step of a running program.
    Control(Msg),
    /// What the program there wrote to stdout.
    Stdout(Vec<u8>),
    /// What the program there wrote to stderr.
    Stderr(Vec<u8>),
    /// What the program there gets on stdin.
    Stdin(Vec<u8>),
    /// A file's bytes, or a pairing step's.
    Body(Vec<u8>),
}

/// The requests and answers of a link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Msg {
    /// The first request on a connection: the asking Glint's version.
    Hello {
        /// Its Glint version.
        version: String,
    },
    /// The host's answer to [`Msg::Hello`] when the versions match.
    Welcome {
        /// The host's version.
        version: String,
        /// The host's name ("Home PC").
        name: String,
        /// Its system: `mac`, `windows` or `linux`.
        platform: String,
        /// Where its projects go (`glint.host.folder`), as it writes paths.
        folder: String,
        /// Its home folder: what a relative path is taken from.
        home: String,
    },
    /// The host's answer to [`Msg::Hello`] when the versions differ: its own.
    VersionsDiffer {
        /// The host's version.
        version: String,
    },
    /// Run a program there.
    Run {
        /// A name on the host's `PATH`, or its path there.
        program: String,
        /// Its arguments, as they are: no shell reads them.
        args: Vec<String>,
        /// The folder it runs in; none: the home folder.
        cwd: Option<String>,
        /// The variables it gets on top of the host's own.
        env: Vec<(String, String)>,
    },
    /// The program's stdin has ended.
    StdinClosed,
    /// End the program.
    Kill,
    /// The program ended, with its exit code (none: ended by a signal).
    Exited {
        /// Its exit code.
        code: Option<i32>,
    },
    /// Read a file: the answer is a [`Frame::Body`], or [`Msg::Missing`].
    Read {
        /// Its path there.
        path: String,
    },
    /// Write a file, its folders made first: its bytes follow in a [`Frame::Body`].
    Write {
        /// Its path there.
        path: String,
    },
    /// List the files under a folder, relative to it with `/`, sorted; none for no folder. For the
    /// path of a file: that file alone.
    List {
        /// Its path there.
        path: String,
    },
    /// Make a folder and the folders above it.
    MakeDir {
        /// Its path there.
        path: String,
    },
    /// Remove a folder with what is in it; a missing one is no error.
    RemoveDir {
        /// Its path there.
        path: String,
    },
    /// Whether a folder is there: the answer is [`Msg::Done`] or [`Msg::Missing`].
    IsDir {
        /// Its path there.
        path: String,
    },
    /// The request was done.
    Done,
    /// The file or folder asked for is not there.
    Missing,
    /// The files under a folder.
    Files {
        /// Each one, sorted by name.
        files: Vec<FileInfo>,
    },
    /// The request failed there, with why.
    Failed {
        /// Why, in a sentence.
        why: String,
    },
    /// Run a program in a session that outlives this connection, or take up the one of this id
    /// again. The answer is [`Msg::Done`], then the program's output from `from` on as
    /// [`Frame::Stdout`] and [`Frame::Stderr`], [`Msg::Live`] once what was kept is sent, and
    /// [`Msg::Exited`] at its end, with [`Msg::Got`] in between; [`Msg::Missing`] when there is no such session and `start` is
    /// false.
    Attach {
        /// The session's id, chosen by the asking Glint: letters, digits, `-`, `_` and `.`.
        session: String,
        /// How many bytes of its output (stdout and stderr together, in order) the asking
        /// Glint already has.
        from: u64,
        /// Whether to start the program when there is no session of this id.
        start: bool,
        /// The most sessions the asking Glint may keep running there (0: no limit).
        max: u32,
        /// A name on the host's `PATH`, or its path there.
        program: String,
        /// Its arguments, as they are.
        args: Vec<String>,
        /// The folder it runs in; none: the home folder.
        cwd: Option<String>,
        /// The variables it gets on top of the host's own.
        env: Vec<(String, String)>,
    },
    /// Everything the session had kept was sent: what follows is live.
    Live,
    /// How many bytes of input the session has been given since it started, by all connections so
    /// far: right after the [`Msg::Done`] of an [`Msg::Attach`], after each [`Frame::Stdin`], and as
    /// the answer to [`Msg::Ping`]. What the other Glint sent past this did not arrive.
    Got {
        /// The bytes.
        input: u64,
    },
    /// Asks a session's host whether it is still there: a machine that falls asleep says no goodbye,
    /// and its connection looks open for minutes.
    Ping,
    /// The sessions the asking Glint has there: the answer is [`Msg::SessionList`].
    Sessions,
    /// The asking Glint's sessions there.
    SessionList {
        /// Each one.
        sessions: Vec<SessionInfo>,
    },
    /// The asking Glint has all of a session: the host ends it if it runs and removes its log.
    EndSession {
        /// Its id.
        session: String,
    },
    /// Tell how busy the host is, now and then every few seconds while the connection lasts.
    Watch,
    /// How busy the host is.
    Load {
        /// CPU in use over the last minute, 0–100.
        cpu: u8,
        /// Memory in use, 0–100.
        memory: u8,
        /// Seconds since the last keyboard or mouse input there; none: the system does not say.
        idle: Option<u64>,
        /// Whether the host takes no new tasks now because someone is using it
        /// (`glint.host.onlyWhenIdle`).
        in_use: bool,
    },
    /// Pairing: the asking Glint's version; the SPAKE2 message follows in a [`Frame::Body`].
    Pair {
        /// Its Glint version.
        version: String,
    },
    /// Pairing: the host shows no code now.
    NoCode,
    /// Pairing: the code was wrong, with the tries it has left (0: it is gone).
    WrongCode {
        /// Tries left.
        left: u32,
    },
}

/// A file of a listing ([`Msg::Files`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileInfo {
    /// Its path in the listed folder, with `/` between folders.
    pub name: String,
    /// Its size.
    pub len: u64,
    /// When it was last written, in nanoseconds since the Unix epoch; 0: unknown.
    pub modified: u64,
}

/// A session on the host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// Its id.
    pub id: String,
    /// The program's name.
    pub program: String,
    /// Its exit code once it ended: `Some(None)` when it was killed. JSON has one `null` for both
    /// layers, so a session that runs is written without the field and a killed one with `null`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "ended"
    )]
    pub exited: Option<Option<i32>>,
    /// How many bytes of output it has kept.
    pub logged: u64,
}

/// [`SessionInfo::exited`] when the field is there: the session has ended, `null` when killed.
fn ended<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Option<i32>>, D::Error> {
    Option::<i32>::deserialize(from).map(Some)
}

const CONTROL: u8 = 0;
const STDOUT: u8 = 1;
const STDERR: u8 = 2;
const STDIN: u8 = 3;
const BODY: u8 = 4;

/// The bytes of `frame` on the wire.
pub fn encode(frame: &Frame) -> Vec<u8> {
    let (kind, payload): (u8, std::borrow::Cow<'_, [u8]>) = match frame {
        // A message of these plain types always serializes.
        Frame::Control(msg) => (CONTROL, serde_json::to_vec(msg).unwrap_or_default().into()),
        Frame::Stdout(bytes) => (STDOUT, bytes.as_slice().into()),
        Frame::Stderr(bytes) => (STDERR, bytes.as_slice().into()),
        Frame::Stdin(bytes) => (STDIN, bytes.as_slice().into()),
        Frame::Body(bytes) => (BODY, bytes.as_slice().into()),
    };
    let length = u32::try_from(payload.len() + 1).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(payload.len() + 5);
    out.extend_from_slice(&length.to_be_bytes());
    out.push(kind);
    out.extend_from_slice(&payload);
    out
}

/// The frame of `kind` with `payload`.
fn decode(kind: u8, payload: Vec<u8>) -> io::Result<Frame> {
    Ok(match kind {
        CONTROL => Frame::Control(
            serde_json::from_slice(&payload)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
        ),
        STDOUT => Frame::Stdout(payload),
        STDERR => Frame::Stderr(payload),
        STDIN => Frame::Stdin(payload),
        BODY => Frame::Body(payload),
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("a frame of unknown kind {other}"),
            ));
        }
    })
}

/// Frames out of bytes that arrive in pieces.
#[derive(Default)]
pub struct Decoder {
    buffer: Vec<u8>,
}

impl Decoder {
    /// Takes in bytes as they came.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// The next whole frame, if one is in.
    pub fn next_frame(&mut self) -> io::Result<Option<Frame>> {
        if self.buffer.len() < 4 {
            return Ok(None);
        }
        let length = u32::from_be_bytes([
            self.buffer[0],
            self.buffer[1],
            self.buffer[2],
            self.buffer[3],
        ]) as usize;
        if length == 0 || length > MAX_FRAME + 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("a frame of {length} bytes"),
            ));
        }
        if self.buffer.len() < 4 + length {
            return Ok(None);
        }
        let kind = self.buffer[4];
        let payload = self.buffer[5..4 + length].to_vec();
        self.buffer.drain(..4 + length);
        decode(kind, payload).map(Some)
    }
}

/// Writes `frame` to `to`.
pub fn write_frame(to: &mut impl Write, frame: &Frame) -> io::Result<()> {
    to.write_all(&encode(frame))?;
    to.flush()
}

/// The largest frame of a pairing: before anyone is known, a peer gets no more memory than
/// a few keys and names take.
pub const MAX_PAIRING_FRAME: usize = 16 * 1024;

/// Reads one frame from `from`.
pub fn read_frame(from: &mut impl Read) -> io::Result<Frame> {
    read_frame_up_to(from, MAX_FRAME)
}

/// Reads one frame from `from`, refusing one longer than `max` bytes.
pub fn read_frame_up_to(from: &mut impl Read, max: usize) -> io::Result<Frame> {
    let mut head = [0u8; 5];
    from.read_exact(&mut head)?;
    let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if length == 0 || length > max + 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a frame of {length} bytes"),
        ));
    }
    let mut payload = vec![0u8; length - 1];
    from.read_exact(&mut payload)?;
    decode(head[4], payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_come_back_whole_in_any_pieces() {
        let run = Msg::Run {
            program: "git".into(),
            args: vec!["status".into()],
            cwd: Some("C:\\work".into()),
            env: vec![("A".into(), "b".into())],
        };
        // A session that runs, one that was killed and one that ended with a code. JSON has one
        // `null` for both layers of `Option`, so a killed one was read as one that still runs.
        let sessions = [None, Some(None), Some(Some(3))].map(|exited| SessionInfo {
            id: "s".into(),
            program: "git".into(),
            exited,
            logged: 0,
        });
        let frames = vec![
            Frame::Control(run),
            Frame::Stdout(b"line\n".to_vec()),
            Frame::Body(vec![0, 1, 2, 255]),
            Frame::Control(Msg::SessionList {
                sessions: sessions.into(),
            }),
        ];
        let bytes: Vec<u8> = frames.iter().flat_map(encode).collect();
        for piece in [1, 3, 7, bytes.len()] {
            let mut decoder = Decoder::default();
            let mut out = Vec::new();
            for chunk in bytes.chunks(piece) {
                decoder.push(chunk);
                while let Some(frame) = decoder.next_frame().expect("valid") {
                    out.push(frame);
                }
            }
            assert_eq!(out, frames, "in pieces of {piece}");
        }
        let mut reader = bytes.as_slice();
        for frame in &frames {
            assert_eq!(read_frame(&mut reader).expect("a frame"), *frame);
        }
    }
}
