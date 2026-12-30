//! The base protocol: a header block (`Content-Length: N`, optionally
//! `Content-Type`), a blank line, then `N` bytes of JSON.
//!
//! Reading is lenient where servers are known to be sloppy: header names in
//! any case and order, unknown headers ignored, and lines that are not
//! headers at all (a server that logs to stdout before its first message)
//! skipped. Writing is strict.

use std::io::{self, BufRead, Write};

/// A message larger than this is refused (a broken stream, not a real reply).
pub(crate) const MAX_MESSAGE: usize = 256 << 20;

/// Reads the next message's body. `Ok(None)` at the end of the stream.
pub(crate) fn read_message(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut length: Option<usize> = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\r', '\n']);
        if text.is_empty() {
            // The blank line ends the headers; a stray one before them is skipped.
            if length.is_some() {
                break;
            }
            continue;
        }
        match text.split_once(':') {
            Some((name, value)) if name.trim().eq_ignore_ascii_case("content-length") => {
                length = value.trim().parse().ok();
            }
            // `Content-Type` (always UTF-8 JSON in practice), or a logged line
            // that happens to contain a colon.
            Some(_) => {}
            None => log::debug!("lsp: skipped a line that is not a header: {text:?}"),
        }
    }
    let length = length.unwrap_or(0);
    if length > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a message of {length} bytes"),
        ));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Some(body))
}

/// Writes one message (headers and body) and flushes it.
pub(crate) fn write_message(writer: &mut impl Write, body: &[u8]) -> io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(body)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is written is read back, by its length in bytes. Servers write the headers in any
    /// order and case, and some print a line before them.
    #[test]
    fn frames_are_read_as_servers_write_them() {
        let bodies = [r#"{"a":1}"#, r#"{"b":"ё"}"#];
        let mut written = Vec::new();
        for body in bodies {
            write_message(&mut written, body.as_bytes()).expect("writes");
        }
        assert!(written.starts_with(b"Content-Length: 7\r\n\r\n{\"a\":1}"));
        let loose = b"Starting server v1.2\n\
            \r\n\
            content-type: application/vscode-jsonrpc; charset=utf-8\r\n\
            CONTENT-LENGTH:  2\r\n\
            \r\n\
            {}Content-Length: 4\r\n\r\nnull";
        for (input, want) in [
            (&written[..], &bodies[..]),
            (&loose[..], &["{}", "null"]),
            (b"", &[]),
        ] {
            let mut reader = io::BufReader::new(input);
            let mut read = Vec::new();
            while let Some(body) = read_message(&mut reader).expect("reads") {
                read.push(String::from_utf8(body).expect("utf-8"));
            }
            assert_eq!(read, want);
        }
        let huge = format!("Content-Length: {}\r\n\r\n", MAX_MESSAGE + 1);
        for broken in ["Content-Length: 10\r\n\r\n{}", &huge] {
            read_message(&mut io::BufReader::new(broken.as_bytes())).expect_err(broken);
        }
    }
}
