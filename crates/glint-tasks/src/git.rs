//! Reading task folders on branches without checking them out: one `git for-each-ref` for the
//! branches and one `git cat-file --batch` for every tree and file, however many branches there
//! are.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use glint_platform::process::{Spawn as _, command};
use glint_project::git::{GitError, Repository};

use crate::Result;

/// A local or remote-tracking branch and the commit it points at.
#[derive(Clone, Debug)]
pub(crate) struct Tip {
    /// `main`, `origin/main`.
    pub name: String,
    /// A remote-tracking branch.
    pub remote: bool,
    /// The commit's id.
    pub commit: String,
}

/// Every local and remote-tracking branch, as git has them (no fetch). Symbolic refs
/// (`origin/HEAD`) are left out: their branch is listed by its own name.
pub(crate) fn tips(repo: &Repository) -> Result<Vec<Tip>> {
    let out = repo.run([
        "for-each-ref",
        "--format=%(objectname) %(objecttype) %(symref) %(refname)",
        "refs/heads",
        "refs/remotes",
    ])?;
    let mut tips = Vec::new();
    for line in String::from_utf8_lossy(&out).lines() {
        // A symref's field is empty for ordinary refs, so split from the left with care.
        let mut parts = line.splitn(4, ' ');
        let (Some(commit), Some(kind), Some(symref), Some(refname)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if kind != "commit" || !symref.is_empty() {
            continue;
        }
        let (name, remote) = if let Some(name) = refname.strip_prefix("refs/heads/") {
            (name, false)
        } else if let Some(name) = refname.strip_prefix("refs/remotes/") {
            (name, true)
        } else {
            continue;
        };
        tips.push(Tip {
            name: name.to_owned(),
            remote,
            commit: commit.to_owned(),
        });
    }
    Ok(tips)
}

/// One entry of a tree.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub oid: String,
}

/// A running `git cat-file --batch`, started on first use. Trees it has read are kept, so a
/// tree many branches share is read once.
pub(crate) struct Batch<'a> {
    repo: &'a Repository,
    process: Option<Process>,
    trees: HashMap<String, Option<Vec<Entry>>>,
    texts: HashMap<String, Option<String>>,
}

struct Process {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Drop for Process {
    fn drop(&mut self) {
        // Closing stdin ends cat-file; wait so it leaves no zombie.
        // The process is killed next, so a flush that fails loses nothing.
        self.stdin.flush().ok();
        self.child.kill().ok();
        if let Err(error) = self.child.wait() {
            log::warn!("could not wait for a process: {error}");
        }
    }
}

impl<'a> Batch<'a> {
    pub(crate) fn new(repo: &'a Repository) -> Batch<'a> {
        Batch {
            repo,
            process: None,
            trees: HashMap::new(),
            texts: HashMap::new(),
        }
    }

    fn process(&mut self) -> Result<&mut Process> {
        if self.process.is_none() {
            let options = self.repo.options();
            let mut cmd = command(&options.git_binary);
            cmd.current_dir(self.repo.work_dir())
                .args([
                    "-c",
                    "core.fsmonitor=false",
                    "--no-optional-locks",
                    "--no-pager",
                    "cat-file",
                    "--batch",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            // As every git of the repository: the login shell's PATH in a trusted folder
            // (`cat-file` itself runs no hook or filter), this process's in an untrusted one.
            if let Some(path) = options.program_path() {
                cmd.env("PATH", path);
            }
            for (key, value) in &options.env {
                cmd.env(key, value);
            }
            let mut child = cmd.spawn_alone().map_err(|err| {
                if err.kind() == std::io::ErrorKind::NotFound {
                    GitError::NotInstalled(err)
                } else {
                    GitError::Io(err)
                }
            })?;
            let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
                child.kill().ok();
                if let Err(error) = child.wait() {
                    log::warn!("could not wait for a process: {error}");
                }
                return Err(GitError::Parse("git cat-file has no pipes".into()).into());
            };
            self.process = Some(Process {
                child,
                stdin,
                stdout: BufReader::new(stdout),
            });
        }
        match self.process.as_mut() {
            Some(process) => Ok(process),
            None => Err(GitError::Parse("git cat-file did not start".into()).into()),
        }
    }

    /// The object `spec` names (`<commit>:<path>`, an id): its type, id and bytes. `None` when
    /// it does not exist.
    fn read(&mut self, spec: &str) -> Result<Option<(String, String, Vec<u8>)>> {
        if spec.contains(['\n', '\r']) {
            return Ok(None);
        }
        let result = self.read_once(spec);
        if result.is_err() {
            // A dead cat-file is started again next time.
            self.process = None;
        }
        result
    }

    fn read_once(&mut self, spec: &str) -> Result<Option<(String, String, Vec<u8>)>> {
        let process = self.process()?;
        process.stdin.write_all(spec.as_bytes())?;
        process.stdin.write_all(b"\n")?;
        process.stdin.flush()?;
        let mut header = Vec::with_capacity(64);
        process.stdout.read_until(b'\n', &mut header)?;
        if header.last() != Some(&b'\n') {
            return Err(GitError::Parse("git cat-file stopped".into()).into());
        }
        header.pop();
        if header.ends_with(b" missing") || header.ends_with(b" ambiguous") {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&header).into_owned();
        let mut parts = text.split(' ');
        let (Some(oid), Some(kind), Some(size)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(GitError::Parse(format!("git cat-file said `{text}`")).into());
        };
        let size: usize = size
            .parse()
            .map_err(|_| GitError::Parse(format!("git cat-file said `{text}`")))?;
        let mut data = vec![0; size];
        process.stdout.read_exact(&mut data)?;
        let mut newline = [0u8; 1];
        process.stdout.read_exact(&mut newline)?;
        Ok(Some((kind.to_owned(), oid.to_owned(), data)))
    }

    /// The entries of the tree `spec` names; `None` when it is missing or not a tree.
    pub(crate) fn tree(&mut self, spec: &str) -> Result<Option<Vec<Entry>>> {
        if let Some(cached) = self.trees.get(spec) {
            return Ok(cached.clone());
        }
        let entries = match self.read(spec)? {
            Some((kind, oid, data)) if kind == "tree" => Some(parse_tree(&data, oid.len() / 2)),
            _ => None,
        };
        self.trees.insert(spec.to_owned(), entries.clone());
        Ok(entries)
    }

    /// The text of the file `spec` names (lossy UTF-8); `None` when it is missing or no file.
    pub(crate) fn text(&mut self, spec: &str) -> Result<Option<String>> {
        if let Some(cached) = self.texts.get(spec) {
            return Ok(cached.clone());
        }
        let text = match self.read(spec)? {
            Some((kind, _, data)) if kind == "blob" => {
                Some(String::from_utf8_lossy(&data).into_owned())
            }
            _ => None,
        };
        self.texts.insert(spec.to_owned(), text.clone());
        Ok(text)
    }

    /// Every file below the tree `spec` names, with paths relative to it.
    pub(crate) fn files(&mut self, spec: &str) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let mut stack = vec![(spec.to_owned(), String::new())];
        while let Some((spec, prefix)) = stack.pop() {
            for entry in self.tree(&spec)?.unwrap_or_default() {
                let path = if prefix.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{prefix}/{}", entry.name)
                };
                if entry.is_dir {
                    stack.push((entry.oid, path));
                } else {
                    out.push(path);
                }
            }
        }
        out.sort();
        Ok(out)
    }
}

/// A tree object's entries: `<mode> <name>\0<raw id>` each.
fn parse_tree(data: &[u8], id_len: usize) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        let Some(space) = rest.iter().position(|&b| b == b' ') else {
            break;
        };
        let Some(nul) = rest.iter().position(|&b| b == 0) else {
            break;
        };
        if nul < space || rest.len() < nul + 1 + id_len {
            break;
        }
        let mode = &rest[..space];
        let name = String::from_utf8_lossy(&rest[space + 1..nul]).into_owned();
        let oid: String = rest[nul + 1..nul + 1 + id_len]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        entries.push(Entry {
            name,
            is_dir: mode == b"40000",
            oid,
        });
        rest = &rest[nul + 1 + id_len..];
    }
    entries
}

/// `path` relative to the repository's work tree, as git writes it (`""` for the root).
pub(crate) fn prefix_of(repo: &Repository, path: &Path) -> String {
    match repo.relative_path(path) {
        Ok(rel) => crate::git_path(&rel),
        Err(_) => String::new(),
    }
}

/// `a/b` from `prefix` and `rest`, either of which may be empty.
pub(crate) fn join(prefix: &str, rest: &str) -> String {
    match (prefix.is_empty(), rest.is_empty()) {
        (true, _) => rest.to_owned(),
        (_, true) => prefix.to_owned(),
        _ => format!("{prefix}/{rest}"),
    }
}
