//! `glint-previews`: the colors of themes and the samples of icon packs for the website, which the
//! extension store `glinthq/extensions` makes in its CI when it publishes.
//!
//! ```text
//! glint-previews list   --index <index.json> [--key <public key>]
//! glint-previews make   --index <index.json> [--key <public key>] --archives <dir> --out <previews.json>
//! glint-previews folder <extension's folder> --out <file.json>
//! glint-previews own    --out <dir>
//! ```

#![forbid(unsafe_code)]

use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context as _, Result, bail, ensure};
use glint_extensions::store::index::{self, Index};
use glint_extensions::store::{PUBLIC_KEY, PublicKey};
use glint_previews::{icons, pack, said, store};

/// How long one pack may take. A pack of the store takes a few hundredths of a second.
const PACK_TIME: Duration = Duration::from_secs(20);

const USAGE: &str = "\
glint-previews: colors of themes and samples of icon packs, for the website

  list --index <index.json> [--key <public key>]
                          print the archives that `make` needs, one on a line
  make --index <index.json> [--key <public key>] --archives <dir> --out <previews.json>
                          make the file from the archives in <dir>; a pack that cannot
                          be drawn is left out and named, and the program then ends
                          with an error
  folder <extension's folder> --out <file.json>
                          the same for one unpacked extension, of Glint or of VS Code
  own --out <dir>         the icon samples in Glint's own icons: dark.png, light.png

The index has to be signed with the store's key, or with the one --key gives.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("glint-previews: {}", said(&error));
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<()> {
    let Some((command, rest)) = args.split_first() else {
        bail!("no command\n\n{USAGE}");
    };
    match command.as_str() {
        "list" => {
            let options = Options::parse(rest, &["index", "key"], 0)?;
            for pack in store::shown(&options.index()?) {
                println!("{}", pack.archive());
            }
        }
        "make" => {
            let options = Options::parse(rest, &["index", "key", "archives", "out"], 0)?;
            let (out, archives) = (options.need("out")?, options.need("archives")?);
            let painter = store::Painter {
                program: &std::env::current_exe()?,
                time: PACK_TIME,
            };
            let (previews, left_out) =
                store::make(&options.index()?, Path::new(archives), painter)?;
            let written = previews
                .to_json()
                .and_then(|bytes| write(Path::new(out), &bytes));
            // The packs come first and the file after them, on a line of its own: that it is not
            // written is no fault of a pack.
            let mut problems = Vec::new();
            if !left_out.is_empty() {
                problems.push("not in the file:".to_owned());
                let named = |pack: store::LeftOut| format!("  {}: {}", pack.archive, pack.reason);
                problems.extend(left_out.into_iter().map(named));
            }
            if let Err(error) = written {
                problems.push(format!("the file is not written: {}", said(&error)));
            }
            ensure!(problems.is_empty(), problems.join("\n"));
        }
        "folder" => {
            let options = Options::parse(rest, &["out"], 1)?;
            let out = options.need("out")?;
            let folder = options
                .plain
                .first()
                .with_context(|| format!("no folder\n\n{USAGE}"))?;
            let pack = pack::folder(Path::new(folder)).with_context(|| folder.to_string())?;
            write(Path::new(out), &serde_json::to_vec(&pack)?)?;
        }
        "own" => {
            let options = Options::parse(rest, &["out"], 0)?;
            let out = Path::new(options.need("out")?);
            std::fs::create_dir_all(out).with_context(|| out.display().to_string())?;
            write(&out.join("dark.png"), &icons::own(false)?)?;
            write(&out.join("light.png"), &icons::own(true)?)?;
        }
        "help" | "--help" | "-h" => print!("{USAGE}"),
        other => bail!("no command `{other}`\n\n{USAGE}"),
    }
    Ok(())
}

/// Writes the file whole or not at all: the job uploads whatever file it finds.
fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let part = path.with_added_extension("part");
    std::fs::write(&part, bytes)
        .and_then(|()| std::fs::rename(&part, path))
        .with_context(|| path.display().to_string())
}

/// What follows a command: `--name value` pairs and plain arguments.
struct Options<'a> {
    named: Vec<(&'a str, &'a str)>,
    plain: Vec<&'a str>,
}

impl<'a> Options<'a> {
    /// `args` with the options `known` and at most `most` plain arguments.
    fn parse(args: &'a [String], known: &[&str], most: usize) -> Result<Self> {
        let mut options = Options {
            named: Vec::new(),
            plain: Vec::new(),
        };
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match arg.strip_prefix("--") {
                Some(name) if known.contains(&name) => {
                    let value = args
                        .next()
                        .with_context(|| format!("--{name} needs a value\n\n{USAGE}"))?;
                    options.named.push((name, value));
                }
                None if options.plain.len() < most => options.plain.push(arg),
                _ => bail!("`{arg}` is not known here\n\n{USAGE}"),
            }
        }
        Ok(options)
    }

    fn get(&self, name: &str) -> Option<&'a str> {
        let mut named = self.named.iter().rev();
        named.find(|(known, _)| *known == name).map(|(_, v)| *v)
    }

    fn need(&self, name: &str) -> Result<&'a str> {
        self.get(name)
            .with_context(|| format!("--{name} is needed\n\n{USAGE}"))
    }

    /// The store's index, checked against its signature.
    fn index(&self) -> Result<Index> {
        let path = self.need("index")?;
        let key: PublicKey = self.get("key").unwrap_or(PUBLIC_KEY).parse()?;
        let text = std::fs::read_to_string(path).with_context(|| path.to_string())?;
        index::verify(&text, &key).with_context(|| path.to_string())
    }
}
