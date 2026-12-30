//! A persistent `git cat-file --batch` child for cheap blob reads (no process spawn per read).
//!
//! `cat-file` caches the index on its first `:0:<path>` lookup, so index reads would go stale
//! after `git add`. We remember the index file's identity (mtime, size, inode) when the child
//! first reads the index and restart the child when it changes.

use std::io::{BufRead, BufReader, Read, Write};

use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::SystemTime;

use glint_platform::process::Spawn as _;

use super::GitError;

/// Identity of the index file, used to detect `git add`/`commit` between reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IndexStamp {
    modified: Option<SystemTime>,
    len: u64,
    inode: u64,
}

fn index_stamp(index: &std::path::Path) -> Option<IndexStamp> {
    let meta = std::fs::metadata(index).ok()?;
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    };
    #[cfg(not(unix))]
    let inode = 0;
    Some(IndexStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
        inode,
    })
}

pub(crate) struct CatFile {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    /// Index identity when this child first read the index (`None` = has not read it).
    index_seen: Option<Option<IndexStamp>>,
}

impl CatFile {
    pub(crate) fn spawn(mut command: Command) -> Result<Self, GitError> {
        command
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // An unread stderr pipe could block git; nothing useful is printed there.
            .stderr(Stdio::null());
        let mut child = command.spawn_alone().map_err(GitError::spawn)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            child.kill().ok();
            if let Err(error) = child.wait() {
                log::warn!("could not wait for a process: {error}");
            }
            return Err(GitError::Parse("cat-file pipes unavailable".into()));
        };
        Ok(Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            index_seen: None,
        })
    }

    /// True when this child may have cached an older version of the index.
    pub(crate) fn index_is_stale(&self, index: &std::path::Path) -> bool {
        match self.index_seen {
            None => false,
            Some(seen) => seen != index_stamp(index),
        }
    }

    /// Reads `spec` (`HEAD:<path>`, `:0:<path>`, `<oid>`). `Ok(None)` when the object is
    /// missing or not a blob.
    pub(crate) fn read(
        &mut self,
        spec: &str,
        index: Option<&std::path::Path>,
    ) -> Result<Option<Vec<u8>>, GitError> {
        if spec.contains('\n') {
            return Err(GitError::InvalidPath(spec.into()));
        }
        if let Some(index) = index
            && self.index_seen.is_none()
        {
            self.index_seen = Some(index_stamp(index));
        }
        self.stdin
            .write_all(spec.as_bytes())
            .map_err(GitError::Io)?;
        self.stdin.write_all(b"\n").map_err(GitError::Io)?;
        self.stdin.flush().map_err(GitError::Io)?;

        let mut header = Vec::with_capacity(64);
        self.stdout
            .read_until(b'\n', &mut header)
            .map_err(GitError::Io)?;
        if header.last() != Some(&b'\n') {
            return Err(GitError::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "git cat-file exited",
            )));
        }
        header.pop();
        if header.ends_with(b" missing") || header.ends_with(b" ambiguous") {
            return Ok(None);
        }
        // "<oid> <type> <size>"
        let text = String::from_utf8_lossy(&header);
        let mut parts = text.rsplitn(3, ' ');
        let size: usize = parts
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| GitError::Parse(format!("bad cat-file header: {text}")))?;
        let kind = parts.next().unwrap_or_default().to_owned();
        let mut data = vec![0; size];
        self.stdout.read_exact(&mut data).map_err(GitError::Io)?;
        let mut newline = [0u8; 1];
        self.stdout.read_exact(&mut newline).map_err(GitError::Io)?;
        Ok((kind == "blob").then_some(data))
    }
}

impl Drop for CatFile {
    fn drop(&mut self) {
        self.child.kill().ok();
        if let Err(error) = self.child.wait() {
            log::warn!("could not wait for a process: {error}");
        }
    }
}
