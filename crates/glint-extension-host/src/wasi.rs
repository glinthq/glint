//! Glint's own WASI 0.2: the interfaces a Rust `wasm32-wasip2` program's standard library imports,
//! with nothing reaching the system.
//!
//! - `stdout` and `stderr` go to the extension's log, line by line; `stdin` is closed;
//! - the environment and the arguments are empty, and there is no working folder;
//! - the file system has no folders, so no file can be opened;
//! - the clocks and random are real.
//!
//! `wasmtime-wasi` would give all of WASI, but it needs tokio, which Glint does not use.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ring::rand::{SecureRandom, SystemRandom};
use wasmtime::component::{Linker, Resource};

use crate::Level;
use crate::limits::Stopping;
use crate::state::State;

mod bindings {
    wasmtime::component::bindgen!({
        path: "wit/wasi",
        world: "glint:wasi-given/given",
        with: {
            "wasi:io/error.error": super::IoError,
            "wasi:io/poll.pollable": super::Pollable,
            "wasi:io/streams.input-stream": super::InputStream,
            "wasi:io/streams.output-stream": super::OutputStream,
            "wasi:cli/terminal-input.terminal-input": super::TerminalInput,
            "wasi:cli/terminal-output.terminal-output": super::TerminalOutput,
            "wasi:filesystem/types.descriptor": super::Descriptor,
            "wasi:filesystem/types.directory-entry-stream": super::DirectoryEntryStream,
        },
        imports: { default: trappable },
    });
}

use bindings::wasi::cli::{
    environment, exit, stderr, stdin, stdout, terminal_input, terminal_output, terminal_stderr,
    terminal_stdin, terminal_stdout,
};
use bindings::wasi::clocks::{monotonic_clock, wall_clock};
use bindings::wasi::filesystem::{preopens, types as fs};
use bindings::wasi::io::{error, poll, streams};
use bindings::wasi::random::{insecure, insecure_seed, random};

type Result<T> = wasmtime::Result<T>;

/// Adds the WASI Glint gives to `linker`.
pub(crate) fn add_to_linker(linker: &mut Linker<State>) -> Result<()> {
    bindings::Given::add_to_linker::<State, wasmtime::component::HasSelf<State>>(linker, |state| {
        state
    })
}

/// The most a write may hand over at once, as `check-write` says.
const WRITE_PERMIT: u64 = 4096;

/// The most random bytes one call returns. A guest asking for more is broken; a larger
/// answer would only grow Glint's own memory for it.
const MOST_RANDOM: u64 = 16 * 1024 * 1024;

/// An error a stream reports. Glint's streams never fail this way, but the resource
/// exists in the interface.
pub struct IoError(String);

/// Something a guest can wait for.
pub enum Pollable {
    /// Ready now: every stream here is, at once.
    Ready,
    /// Ready at this moment; `None` is never.
    At(Option<Instant>),
}

/// The guest's standard input: closed.
pub struct InputStream;

/// The guest's standard output or error.
pub enum OutputStream {
    Stdout,
    Stderr,
}

/// A terminal, which a guest never gets.
pub enum TerminalInput {}

/// A terminal, which a guest never gets.
pub enum TerminalOutput {}

/// A file or folder, which a guest never gets: there are no folders.
pub enum Descriptor {}

/// A folder's listing, which a guest never gets.
pub enum DirectoryEntryStream {}

fn trap(message: &str) -> wasmtime::Error {
    wasmtime::Error::msg(message.to_string())
}

impl State {
    /// Waits until `until`, but no longer than the call's time: past it, the call is
    /// stopped as any call that runs past its time.
    fn wait_until(&self, until: Option<Instant>) -> Result<()> {
        let left = self.time_left();
        let now = Instant::now();
        let wait = until.map_or(Duration::MAX, |until| until.saturating_duration_since(now));
        if wait > left {
            std::thread::sleep(left);
            return Err(wasmtime::Error::new(Stopping::Time));
        }
        std::thread::sleep(wait);
        Ok(())
    }

    fn monotonic_now(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }
}

fn random_bytes(len: u64) -> Result<Vec<u8>> {
    if len > MOST_RANDOM {
        return Err(trap("asked for more random bytes at once than Glint gives"));
    }
    let mut bytes = vec![0; usize::try_from(len).unwrap_or(0)];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| trap("the system gave no random bytes"))?;
    Ok(bytes)
}

fn random_u64() -> Result<u64> {
    let bytes = random_bytes(8)?;
    let mut array = [0; 8];
    array.copy_from_slice(&bytes);
    Ok(u64::from_le_bytes(array))
}

// ---- wasi:io ----

impl error::Host for State {}

impl error::HostError for State {
    fn to_debug_string(&mut self, error: Resource<IoError>) -> Result<String> {
        Ok(self.table.get(&error)?.0.clone())
    }

    fn drop(&mut self, error: Resource<IoError>) -> Result<()> {
        self.table.delete(error)?;
        Ok(())
    }
}

impl poll::Host for State {
    fn poll(&mut self, pollables: Vec<Resource<Pollable>>) -> Result<Vec<u32>> {
        if pollables.is_empty() {
            return Err(trap("poll was given nothing to wait for"));
        }
        loop {
            let now = Instant::now();
            let mut ready = Vec::new();
            let mut earliest: Option<Instant> = None;
            for (index, pollable) in pollables.iter().enumerate() {
                match self.table.get(pollable)? {
                    Pollable::Ready => ready.push(index),
                    Pollable::At(Some(at)) if *at <= now => ready.push(index),
                    Pollable::At(Some(at)) => {
                        earliest = Some(earliest.map_or(*at, |e| e.min(*at)));
                    }
                    Pollable::At(None) => {}
                }
            }
            if !ready.is_empty() {
                return Ok(ready
                    .into_iter()
                    .map(|index| u32::try_from(index).unwrap_or(u32::MAX))
                    .collect());
            }
            self.wait_until(earliest)?;
        }
    }
}

impl poll::HostPollable for State {
    fn ready(&mut self, pollable: Resource<Pollable>) -> Result<bool> {
        Ok(match self.table.get(&pollable)? {
            Pollable::Ready => true,
            Pollable::At(at) => at.is_some_and(|at| at <= Instant::now()),
        })
    }

    fn block(&mut self, pollable: Resource<Pollable>) -> Result<()> {
        match self.table.get(&pollable)? {
            Pollable::Ready => Ok(()),
            Pollable::At(at) => {
                let at = *at;
                self.wait_until(at)
            }
        }
    }

    fn drop(&mut self, pollable: Resource<Pollable>) -> Result<()> {
        self.table.delete(pollable)?;
        Ok(())
    }
}

impl streams::Host for State {}

impl streams::HostInputStream for State {
    fn read(
        &mut self,
        _stream: Resource<InputStream>,
        _len: u64,
    ) -> Result<std::result::Result<Vec<u8>, streams::StreamError>> {
        Ok(Err(streams::StreamError::Closed))
    }

    fn blocking_read(
        &mut self,
        _stream: Resource<InputStream>,
        _len: u64,
    ) -> Result<std::result::Result<Vec<u8>, streams::StreamError>> {
        Ok(Err(streams::StreamError::Closed))
    }

    fn skip(
        &mut self,
        _stream: Resource<InputStream>,
        _len: u64,
    ) -> Result<std::result::Result<u64, streams::StreamError>> {
        Ok(Err(streams::StreamError::Closed))
    }

    fn blocking_skip(
        &mut self,
        _stream: Resource<InputStream>,
        _len: u64,
    ) -> Result<std::result::Result<u64, streams::StreamError>> {
        Ok(Err(streams::StreamError::Closed))
    }

    fn subscribe(&mut self, _stream: Resource<InputStream>) -> Result<Resource<Pollable>> {
        Ok(self.table.push(Pollable::Ready)?)
    }

    fn drop(&mut self, stream: Resource<InputStream>) -> Result<()> {
        self.table.delete(stream)?;
        Ok(())
    }
}

impl State {
    fn write_out(&mut self, stream: &Resource<OutputStream>, bytes: &[u8]) -> Result<()> {
        let context = self.context.clone();
        match self.table.get(stream)? {
            OutputStream::Stdout => self.stdout.write(&context, Level::Info, bytes),
            OutputStream::Stderr => self.stderr.write(&context, Level::Warning, bytes),
        }
        Ok(())
    }
}

impl streams::HostOutputStream for State {
    fn check_write(
        &mut self,
        _stream: Resource<OutputStream>,
    ) -> Result<std::result::Result<u64, streams::StreamError>> {
        Ok(Ok(WRITE_PERMIT))
    }

    fn write(
        &mut self,
        stream: Resource<OutputStream>,
        contents: Vec<u8>,
    ) -> Result<std::result::Result<(), streams::StreamError>> {
        self.write_out(&stream, &contents)?;
        Ok(Ok(()))
    }

    fn blocking_write_and_flush(
        &mut self,
        stream: Resource<OutputStream>,
        contents: Vec<u8>,
    ) -> Result<std::result::Result<(), streams::StreamError>> {
        self.write_out(&stream, &contents)?;
        Ok(Ok(()))
    }

    fn flush(
        &mut self,
        _stream: Resource<OutputStream>,
    ) -> Result<std::result::Result<(), streams::StreamError>> {
        Ok(Ok(()))
    }

    fn blocking_flush(
        &mut self,
        _stream: Resource<OutputStream>,
    ) -> Result<std::result::Result<(), streams::StreamError>> {
        Ok(Ok(()))
    }

    fn subscribe(&mut self, _stream: Resource<OutputStream>) -> Result<Resource<Pollable>> {
        Ok(self.table.push(Pollable::Ready)?)
    }

    fn write_zeroes(
        &mut self,
        stream: Resource<OutputStream>,
        len: u64,
    ) -> Result<std::result::Result<(), streams::StreamError>> {
        if len > WRITE_PERMIT {
            return Err(trap("wrote more than check-write permitted"));
        }
        let zeroes = vec![0; usize::try_from(len).unwrap_or(0)];
        self.write_out(&stream, &zeroes)?;
        Ok(Ok(()))
    }

    fn blocking_write_zeroes_and_flush(
        &mut self,
        stream: Resource<OutputStream>,
        len: u64,
    ) -> Result<std::result::Result<(), streams::StreamError>> {
        streams::HostOutputStream::write_zeroes(self, stream, len)
    }

    fn splice(
        &mut self,
        _stream: Resource<OutputStream>,
        _source: Resource<InputStream>,
        _len: u64,
    ) -> Result<std::result::Result<u64, streams::StreamError>> {
        Ok(Err(streams::StreamError::Closed))
    }

    fn blocking_splice(
        &mut self,
        _stream: Resource<OutputStream>,
        _source: Resource<InputStream>,
        _len: u64,
    ) -> Result<std::result::Result<u64, streams::StreamError>> {
        Ok(Err(streams::StreamError::Closed))
    }

    fn drop(&mut self, stream: Resource<OutputStream>) -> Result<()> {
        self.table.delete(stream)?;
        Ok(())
    }
}

// ---- wasi:cli ----

impl environment::Host for State {
    fn get_environment(&mut self) -> Result<Vec<(String, String)>> {
        Ok(Vec::new())
    }

    fn get_arguments(&mut self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn initial_cwd(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
}

impl exit::Host for State {
    fn exit(&mut self, _status: std::result::Result<(), ()>) -> Result<()> {
        Err(trap("the extension exited"))
    }

    fn exit_with_code(&mut self, _status_code: u8) -> Result<()> {
        Err(trap("the extension exited"))
    }
}

impl stdin::Host for State {
    fn get_stdin(&mut self) -> Result<Resource<InputStream>> {
        Ok(self.table.push(InputStream)?)
    }
}

impl stdout::Host for State {
    fn get_stdout(&mut self) -> Result<Resource<OutputStream>> {
        Ok(self.table.push(OutputStream::Stdout)?)
    }
}

impl stderr::Host for State {
    fn get_stderr(&mut self) -> Result<Resource<OutputStream>> {
        Ok(self.table.push(OutputStream::Stderr)?)
    }
}

impl terminal_input::Host for State {}

impl terminal_input::HostTerminalInput for State {
    fn drop(&mut self, _terminal: Resource<TerminalInput>) -> Result<()> {
        Ok(())
    }
}

impl terminal_output::Host for State {}

impl terminal_output::HostTerminalOutput for State {
    fn drop(&mut self, _terminal: Resource<TerminalOutput>) -> Result<()> {
        Ok(())
    }
}

impl terminal_stdin::Host for State {
    fn get_terminal_stdin(&mut self) -> Result<Option<Resource<TerminalInput>>> {
        Ok(None)
    }
}

impl terminal_stdout::Host for State {
    fn get_terminal_stdout(&mut self) -> Result<Option<Resource<TerminalOutput>>> {
        Ok(None)
    }
}

impl terminal_stderr::Host for State {
    fn get_terminal_stderr(&mut self) -> Result<Option<Resource<TerminalOutput>>> {
        Ok(None)
    }
}

// ---- wasi:clocks ----

impl monotonic_clock::Host for State {
    fn now(&mut self) -> Result<u64> {
        Ok(self.monotonic_now())
    }

    fn resolution(&mut self) -> Result<u64> {
        Ok(1)
    }

    fn subscribe_instant(&mut self, when: u64) -> Result<Resource<Pollable>> {
        let at = self.started.checked_add(Duration::from_nanos(when));
        Ok(self.table.push(Pollable::At(at))?)
    }

    fn subscribe_duration(&mut self, when: u64) -> Result<Resource<Pollable>> {
        let at = Instant::now().checked_add(Duration::from_nanos(when));
        Ok(self.table.push(Pollable::At(at))?)
    }
}

impl wall_clock::Host for State {
    fn now(&mut self) -> Result<wall_clock::Datetime> {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Ok(wall_clock::Datetime {
            seconds: since.as_secs(),
            nanoseconds: since.subsec_nanos(),
        })
    }

    fn resolution(&mut self) -> Result<wall_clock::Datetime> {
        Ok(wall_clock::Datetime {
            seconds: 0,
            nanoseconds: 1,
        })
    }
}

// ---- wasi:random ----

impl random::Host for State {
    fn get_random_bytes(&mut self, len: u64) -> Result<Vec<u8>> {
        random_bytes(len)
    }

    fn get_random_u64(&mut self) -> Result<u64> {
        random_u64()
    }
}

impl insecure::Host for State {
    fn get_insecure_random_bytes(&mut self, len: u64) -> Result<Vec<u8>> {
        random_bytes(len)
    }

    fn get_insecure_random_u64(&mut self) -> Result<u64> {
        random_u64()
    }
}

impl insecure_seed::Host for State {
    fn insecure_seed(&mut self) -> Result<(u64, u64)> {
        Ok((random_u64()?, random_u64()?))
    }
}

// ---- wasi:filesystem: no folders, so nothing to open ----

impl preopens::Host for State {
    fn get_directories(&mut self) -> Result<Vec<(Resource<Descriptor>, String)>> {
        Ok(Vec::new())
    }
}

type FsResult<T> = Result<std::result::Result<T, fs::ErrorCode>>;

/// What every call on a descriptor answers: a guest never holds one.
fn no_descriptor<T>() -> FsResult<T> {
    Ok(Err(fs::ErrorCode::BadDescriptor))
}

impl fs::Host for State {
    fn filesystem_error_code(
        &mut self,
        _error: Resource<IoError>,
    ) -> Result<Option<fs::ErrorCode>> {
        Ok(None)
    }
}

impl fs::HostDescriptor for State {
    fn read_via_stream(
        &mut self,
        _: Resource<Descriptor>,
        _: fs::Filesize,
    ) -> FsResult<Resource<InputStream>> {
        no_descriptor()
    }

    fn write_via_stream(
        &mut self,
        _: Resource<Descriptor>,
        _: fs::Filesize,
    ) -> FsResult<Resource<OutputStream>> {
        no_descriptor()
    }

    fn append_via_stream(&mut self, _: Resource<Descriptor>) -> FsResult<Resource<OutputStream>> {
        no_descriptor()
    }

    fn advise(
        &mut self,
        _: Resource<Descriptor>,
        _: fs::Filesize,
        _: fs::Filesize,
        _: fs::Advice,
    ) -> FsResult<()> {
        no_descriptor()
    }

    fn sync_data(&mut self, _: Resource<Descriptor>) -> FsResult<()> {
        no_descriptor()
    }

    fn get_flags(&mut self, _: Resource<Descriptor>) -> FsResult<fs::DescriptorFlags> {
        no_descriptor()
    }

    fn get_type(&mut self, _: Resource<Descriptor>) -> FsResult<fs::DescriptorType> {
        no_descriptor()
    }

    fn set_size(&mut self, _: Resource<Descriptor>, _: fs::Filesize) -> FsResult<()> {
        no_descriptor()
    }

    fn set_times(
        &mut self,
        _: Resource<Descriptor>,
        _: fs::NewTimestamp,
        _: fs::NewTimestamp,
    ) -> FsResult<()> {
        no_descriptor()
    }

    fn read(
        &mut self,
        _: Resource<Descriptor>,
        _: fs::Filesize,
        _: fs::Filesize,
    ) -> FsResult<(Vec<u8>, bool)> {
        no_descriptor()
    }

    fn write(
        &mut self,
        _: Resource<Descriptor>,
        _: Vec<u8>,
        _: fs::Filesize,
    ) -> FsResult<fs::Filesize> {
        no_descriptor()
    }

    fn read_directory(
        &mut self,
        _: Resource<Descriptor>,
    ) -> FsResult<Resource<DirectoryEntryStream>> {
        no_descriptor()
    }

    fn sync(&mut self, _: Resource<Descriptor>) -> FsResult<()> {
        no_descriptor()
    }

    fn create_directory_at(&mut self, _: Resource<Descriptor>, _: String) -> FsResult<()> {
        no_descriptor()
    }

    fn stat(&mut self, _: Resource<Descriptor>) -> FsResult<fs::DescriptorStat> {
        no_descriptor()
    }

    fn stat_at(
        &mut self,
        _: Resource<Descriptor>,
        _: fs::PathFlags,
        _: String,
    ) -> FsResult<fs::DescriptorStat> {
        no_descriptor()
    }

    fn set_times_at(
        &mut self,
        _: Resource<Descriptor>,
        _: fs::PathFlags,
        _: String,
        _: fs::NewTimestamp,
        _: fs::NewTimestamp,
    ) -> FsResult<()> {
        no_descriptor()
    }

    fn link_at(
        &mut self,
        _: Resource<Descriptor>,
        _: fs::PathFlags,
        _: String,
        _: Resource<Descriptor>,
        _: String,
    ) -> FsResult<()> {
        no_descriptor()
    }

    fn open_at(
        &mut self,
        _: Resource<Descriptor>,
        _: fs::PathFlags,
        _: String,
        _: fs::OpenFlags,
        _: fs::DescriptorFlags,
    ) -> FsResult<Resource<Descriptor>> {
        no_descriptor()
    }

    fn readlink_at(&mut self, _: Resource<Descriptor>, _: String) -> FsResult<String> {
        no_descriptor()
    }

    fn remove_directory_at(&mut self, _: Resource<Descriptor>, _: String) -> FsResult<()> {
        no_descriptor()
    }

    fn rename_at(
        &mut self,
        _: Resource<Descriptor>,
        _: String,
        _: Resource<Descriptor>,
        _: String,
    ) -> FsResult<()> {
        no_descriptor()
    }

    fn symlink_at(&mut self, _: Resource<Descriptor>, _: String, _: String) -> FsResult<()> {
        no_descriptor()
    }

    fn unlink_file_at(&mut self, _: Resource<Descriptor>, _: String) -> FsResult<()> {
        no_descriptor()
    }

    fn is_same_object(&mut self, _: Resource<Descriptor>, _: Resource<Descriptor>) -> Result<bool> {
        Ok(false)
    }

    fn metadata_hash(&mut self, _: Resource<Descriptor>) -> FsResult<fs::MetadataHashValue> {
        no_descriptor()
    }

    fn metadata_hash_at(
        &mut self,
        _: Resource<Descriptor>,
        _: fs::PathFlags,
        _: String,
    ) -> FsResult<fs::MetadataHashValue> {
        no_descriptor()
    }

    fn drop(&mut self, _: Resource<Descriptor>) -> Result<()> {
        Ok(())
    }
}

impl fs::HostDirectoryEntryStream for State {
    fn read_directory_entry(
        &mut self,
        _: Resource<DirectoryEntryStream>,
    ) -> FsResult<Option<fs::DirectoryEntry>> {
        no_descriptor()
    }

    fn drop(&mut self, _: Resource<DirectoryEntryStream>) -> Result<()> {
        Ok(())
    }
}
