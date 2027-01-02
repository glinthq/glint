//! `glint-store`: the store's tool, which the registry `glinthq/extensions` runs in its CI, as
//! `glint-release` is Glint's own release tool.
//!
//! ```text
//! glint-store keygen <key-file>             create the store key (once)
//! glint-store public-key <key-file>         print its public half (store::PUBLIC_KEY)
//! glint-store check <folder> --owner <github owner> [--glint] [--registry <dir>]
//!                   [--index <index.json>] [--id <id>] [--offline] [--component <file.wasm>]
//!                   [--comment <file.md>]
//! glint-store build <folder> --owner <github owner> [--glint] [--registry <dir>]
//!                   [--index <index.json>] [--id <id>] [--skip-published] [--component <file.wasm>]
//!                   --repository <url> --commit <sha> [--path <path>] --out <dir>
//! glint-store compile <folder> --out <file.wasm>
//! glint-store index --state <index-state.json> [--previous <index.json>]
//!                   [--built <built.json>] [--withdrawn <withdrawn.json>]
//!                   [--url <store url>] [--key <key-file>] --out <index.json>
//! glint-store bump <folder> [--npm <registry url>] [--github <url>]
//! ```
//!
//! `index` takes the key from `--key` or, in CI, from the environment
//! variable `STORE_KEY` (the secret's text). It never prints the key.

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use glint_extensions::store::compile;
use glint_extensions::store::index::{self, Index, Source, Time};
use glint_extensions::store::publish::{self, Built, Component, Downloads, Submission};
use glint_extensions::store::{SecretKey, URL};
use glint_extensions::tools::Sources;

const USAGE: &str = "\
glint-store: check, build and publish Glint extensions

  keygen <key-file>       create the store key (once; keep it safe and private)
  public-key <key-file>   print the public half (glint_extensions::store::PUBLIC_KEY)
  check <folder> --owner <github owner> [--glint] [--registry <dir>]
        [--index <index.json>] [--id <id>] [--offline] [--component <file.wasm>]
        [--comment <file.md>]
                          run a pull request's checks on an extension's folder (with
                          --id, it must publish that id) and write the bot's comment
                          (permission sentences, what changed)
  build <folder> --owner <github owner> [--glint] [--registry <dir>]
        [--index <index.json>] [--id <id>] [--skip-published] [--component <file.wasm>]
        --repository <url> --commit <sha> [--path <path>] --out <dir>
                          check it, build its archive into <dir> and record it in
                          <dir>/built.json; with --skip-published, a version the
                          index lists already is left as it is
  compile <folder> --out <file.wasm>
                          build the code of the extension in <folder> from its source,
                          which runs its author's build scripts; nothing is written for
                          an extension without code. check and build take the file with
                          --component, and build the code themselves without it
  index --state <index-state.json> [--previous <index.json>] [--built <built.json>]
        [--withdrawn <withdrawn.json>] [--url <store url>] [--key <key-file>] --out <index.json>
                          write and sign the index with the next sequence (the key from
                          --key or the STORE_KEY environment variable), and write the
                          sequence back to index-state.json
  bump <folder> [--npm <registry url>] [--github <url>]
                          write a newer release of a program the team extension in
                          <folder> downloads into its manifest, with each system's
                          checksum, and raise the extension's version; in CI, the
                          branch and title of its pull request
";

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("{0}")]
    Command(String),
    #[error("{0}")]
    Key(#[from] glint_extensions::store::key::Error),
    #[error("{0}")]
    Publish(#[from] publish::Error),
}

impl From<String> for Error {
    fn from(text: String) -> Self {
        Self::Command(text)
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // GitHub Actions reads a step's outputs from this file.
    let step = std::env::var_os("GITHUB_OUTPUT").filter(|path| !path.is_empty());
    match run(&args, step.as_deref().map(Path::new)) {
        Ok(said) => {
            if !said.is_empty() {
                println!("{said}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("glint-store: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The options after a command: `--name value` pairs, flags, and the plain
/// arguments.
struct Options {
    plain: Vec<String>,
    named: Vec<(String, String)>,
    flags: Vec<String>,
}

impl Options {
    fn parse(args: &[String], flags: &[&str]) -> Result<Self, Error> {
        let mut options = Options {
            plain: Vec::new(),
            named: Vec::new(),
            flags: Vec::new(),
        };
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            if let Some(name) = arg.strip_prefix("--") {
                if flags.contains(&name) {
                    options.flags.push(name.to_string());
                } else {
                    let value = rest
                        .next()
                        .ok_or_else(|| format!("--{name} needs a value\n\n{USAGE}"))?;
                    options.named.push((name.to_string(), value.clone()));
                }
            } else {
                options.plain.push(arg.clone());
            }
        }
        Ok(options)
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.named
            .iter()
            .rev()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }

    fn need(&self, name: &str) -> Result<&str, Error> {
        self.get(name)
            .ok_or_else(|| Error::Command(format!("--{name} is needed\n\n{USAGE}")))
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|flag| flag == name)
    }

    fn one_path(&self, what: &str) -> Result<PathBuf, Error> {
        match self.plain.as_slice() {
            [one] => Ok(PathBuf::from(one)),
            _ => Err(Error::Command(format!(
                "usage: glint-store {what}\n\n{USAGE}"
            ))),
        }
    }
}

/// Runs one command; what it says on success. `step` is the file a step of GitHub Actions leaves
/// its outputs in, when it runs in one.
fn run(args: &[String], step: Option<&Path>) -> Result<String, Error> {
    let Some((command, rest)) = args.split_first() else {
        return Err(Error::Command(USAGE.to_string()));
    };
    match command.as_str() {
        "keygen" => {
            let path = Options::parse(rest, &[])?.one_path("keygen <key-file>")?;
            let key = SecretKey::generate()?;
            key.save(&path)?;
            Ok(format!(
                "Store key written to {}\nPublic key (glint_extensions::store::PUBLIC_KEY): {}",
                path.display(),
                key.public_key()
            ))
        }
        "public-key" => {
            let path = Options::parse(rest, &[])?.one_path("public-key <key-file>")?;
            Ok(SecretKey::load(&path)?.public_key().to_string())
        }
        "check" => check_command(rest, step),
        "build" => build_command(rest),
        "compile" => compile_command(rest),
        "index" => index_command(rest),
        "bump" => bump_command(rest, step),
        "help" | "--help" | "-h" => Ok(USAGE.to_string()),
        other => Err(Error::Command(format!(
            "unknown command `{other}`\n\n{USAGE}"
        ))),
    }
}

/// Adds whole `name=value` lines to the step's outputs. They go in one write: in pieces, the lines
/// of another program of the same step could land between them, and GitHub then refuses the file.
fn give_outputs(step: Option<&Path>, lines: &str) -> Result<(), Error> {
    use std::io::Write as _;
    let Some(path) = step else {
        return Ok(());
    };
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .and_then(|mut file| file.write_all(lines.as_bytes()))
        .map_err(|error| Error::Command(format!("{}: {error}", path.display())))
}

/// The published index at `path`, read without its signature (the check
/// compares ids and versions only).
fn published(path: Option<&str>) -> Result<Option<Index>, Error> {
    let Some(path) = path else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    index::read_unchecked(&text)
        .map(Some)
        .map_err(|refused| Error::Command(format!("{path}: {refused}")))
}

fn checked(
    options: &Options,
    what: &str,
    previous: Option<&Index>,
) -> Result<publish::Checked, Error> {
    let folder = options.one_path(what)?;
    let registry = options.get("registry").map(PathBuf::from);
    let component = options.get("component").map(PathBuf::from);
    let submission = Submission {
        folder: &folder,
        owner: options.need("owner")?,
        by_glint: options.flag("glint"),
        registry: registry.as_deref(),
        published: previous,
        downloads: if options.flag("offline") {
            Downloads::Skip
        } else {
            Downloads::Fetch(Default::default())
        },
        component: match &component {
            Some(file) => Component::Built(file),
            None => Component::Build(Path::new("cargo")),
        },
    };
    let checked = publish::check(&submission).map_err(|problems| {
        let mut text = format!("{} does not pass the store's checks:", folder.display());
        for problem in problems {
            text.push_str(&format!("\n- {problem}"));
        }
        text
    })?;
    // An entry's file names the extension it publishes: entries/<id>.json.
    if let Some(id) = options.get("id")
        && id != checked.manifest.id
    {
        return Err(Error::Command(format!(
            "{} publishes \"{}\", but its entry is named \"{id}\"",
            folder.display(),
            checked.manifest.id
        )));
    }
    Ok(checked)
}

fn check_command(args: &[String], step: Option<&Path>) -> Result<String, Error> {
    let options = Options::parse(args, &["glint", "offline"])?;
    let previous = published(options.get("index"))?;
    let checked = checked(
        &options,
        "check <folder> --owner <owner>",
        previous.as_ref(),
    )?;
    let review = publish::review(&checked, previous.as_ref());
    if let Some(path) = options.get("comment") {
        std::fs::write(path, &review.text).map_err(|error| format!("{path}: {error}"))?;
    }
    give_outputs(step, &format!("needs_review={}\n", review.needs_review))?;
    Ok(format!(
        "{} {} passes the store's checks{}",
        checked.manifest.id,
        checked.manifest.version,
        if review.needs_review {
            "; a permission needs review"
        } else {
            ""
        }
    ))
}

fn build_command(args: &[String]) -> Result<String, Error> {
    let options = Options::parse(args, &["glint", "offline", "skip-published"])?;
    let previous = published(options.get("index"))?;
    if options.flag("skip-published") {
        let folder = options.one_path("build <folder> …")?;
        let (id, version) = publish::id_and_version(&folder)?;
        if publish::is_published(previous.as_ref(), &id, &version) {
            return Ok(format!("{id} {version} is published already"));
        }
    }
    let checked = checked(
        &options,
        "build <folder> --owner <owner> --repository <url> --commit <sha> --out <dir>",
        previous.as_ref(),
    )?;
    let out = PathBuf::from(options.need("out")?);
    std::fs::create_dir_all(&out).map_err(|error| format!("{}: {error}", out.display()))?;
    let by_glint = options.flag("glint");
    let github = if by_glint {
        publish::GLINT_GITHUB
    } else {
        options.need("owner")?
    };
    let source = Source {
        repository: options.need("repository")?.to_string(),
        commit: options.need("commit")?.to_string(),
        path: options.get("path").unwrap_or("").to_string(),
    };
    let built = Built::new(&checked, by_glint, github, source, Time::now());
    let archive = out.join(&built.file);
    std::fs::write(&archive, &checked.archive)
        .map_err(|error| format!("{}: {error}", archive.display()))?;
    let record = out.join("built.json");
    let mut list = read_built(&record)?;
    list.retain(|known| known.file != built.file);
    list.push(built.clone());
    let text = serde_json::to_string_pretty(&list.iter().map(Built::to_json).collect::<Vec<_>>())
        .map_err(|error| error.to_string())?;
    std::fs::write(&record, text).map_err(|error| format!("{}: {error}", record.display()))?;
    Ok(format!(
        "{} ({} bytes, SHA-256 {})",
        archive.display(),
        built.size,
        built.sha256
    ))
}

fn compile_command(args: &[String]) -> Result<String, Error> {
    let options = Options::parse(args, &[])?;
    let folder = options.one_path("compile <folder> --out <file.wasm>")?;
    let out = PathBuf::from(options.need("out")?);
    let (id, _) = publish::id_and_version(&folder)?;
    if !publish::has_code(&folder)? {
        return Ok(format!("{id} has no code"));
    }
    let component =
        compile::component(Path::new("cargo"), &folder).map_err(publish::Error::from)?;
    std::fs::write(&out, &component).map_err(|error| format!("{}: {error}", out.display()))?;
    Ok(format!("{} ({} bytes)", out.display(), component.len()))
}

fn read_built(path: &Path) -> Result<Vec<Built>, Error> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(Error::Command(format!("{}: {error}", path.display()))),
    };
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    value
        .as_array()
        .ok_or_else(|| format!("{}: not a list", path.display()))?
        .iter()
        .map(|record| Built::from_json(record).map_err(Error::from))
        .collect()
}

fn bump_command(args: &[String], step: Option<&Path>) -> Result<String, Error> {
    let options = Options::parse(args, &[])?;
    let folder = options.one_path("bump <folder>")?;
    let mut sources = Sources::default();
    if let Some(npm) = options.get("npm") {
        sources.npm = npm.to_string();
    }
    if let Some(github) = options.get("github") {
        sources.github = github.to_string();
    }
    let Some(bumped) = publish::bump(&folder, &sources)? else {
        let (id, _) = publish::id_and_version(&folder)?;
        return Ok(format!("{id} is up to date"));
    };
    give_outputs(step, &outputs(&bumped))?;
    let moved: Vec<String> = bumped
        .downloads
        .iter()
        .map(|(name, from, to)| format!("{name} {from} → {to}"))
        .collect();
    Ok(format!(
        "{} {} → {}: {}",
        bumped.id,
        bumped.version.0,
        bumped.version.1,
        moved.join(", ")
    ))
}

/// What `bump.yml` proposes a bump with: a branch named by the programs'
/// releases, so one is proposed once, and the pull request's title.
fn outputs(bumped: &publish::Bumped) -> String {
    let versions: Vec<&str> = bumped
        .downloads
        .iter()
        .map(|(_, _, to)| to.as_str())
        .collect();
    let programs: Vec<String> = bumped
        .downloads
        .iter()
        .map(|(name, _, to)| format!("{name} {to}"))
        .collect();
    format!(
        "branch=bump/{}-{}\ntitle=feat({}): {} with {}\n",
        bumped.id,
        versions.join("-"),
        bumped.id,
        bumped.version.1,
        programs.join(", ")
    )
}

fn index_command(args: &[String]) -> Result<String, Error> {
    let options = Options::parse(args, &[])?;
    let key = match options.get("key") {
        Some(path) => SecretKey::load(Path::new(path))?,
        None => match std::env::var("STORE_KEY") {
            Ok(text) if !text.trim().is_empty() => {
                SecretKey::from_text(&text).map_err(|why| format!("STORE_KEY: {why}"))?
            }
            _ => {
                return Err(Error::Command(
                    "the store key is needed: --key <file> or STORE_KEY".to_string(),
                ));
            }
        },
    };
    let previous = match options.get("previous") {
        Some(path) => {
            let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
            // The published index must be the store's own: it carries every
            // extension into the next one.
            Some(
                index::verify(&text, &key.public_key())
                    .map_err(|refused| format!("{path}: {refused}"))?,
            )
        }
        None => None,
    };
    let built = match options.get("built") {
        Some(path) => read_built(Path::new(path))?,
        None => Vec::new(),
    };
    let withdrawn = match options.get("withdrawn") {
        Some(path) => publish::read_withdrawn(
            &std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?,
        )
        .map_err(|why| format!("{path}: {why}"))?,
        None => Vec::new(),
    };
    let state = PathBuf::from(options.need("state")?);
    let out = PathBuf::from(options.need("out")?);
    let file = publish::index(
        &state,
        previous.as_ref(),
        &built,
        &withdrawn,
        options.get("url").unwrap_or(URL),
        &key,
        Time::now(),
    )?;
    std::fs::write(&out, &file).map_err(|error| format!("{}: {error}", out.display()))?;
    let sequence = publish::state_sequence(&state)?;
    Ok(format!("{} signed, sequence {sequence}", out.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let path = glint_platform::temp::run_dir(&format!("glint-store-{name}"));
        std::fs::remove_dir_all(&path).ok();
        std::fs::create_dir_all(&path).expect("folder");
        path
    }

    fn text(path: &Path) -> &str {
        path.to_str().expect("a path in UTF-8")
    }

    /// `bump` writes a newer release into the extension's manifest and says what moved, and the
    /// branch and title `bump.yml` proposes it with.
    #[test]
    fn bump_says_what_moved() {
        use glint_extensions::glint::stand_in::GlintStandIn;
        let registry = GlintStandIn::start().expect("a stand-in");
        let sources = registry.sources();
        let old = registry.publish_release_bytes("a/tool", "1.0.0", "tool", b"one".to_vec());
        let work = dir("bump");
        let folder = work.join("tool");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(
            folder.join("glint-extension.json"),
            format!(
                r#"{{ "id": "tool", "name": "Tool", "version": "1.0.0", "publisher": "glint",
  "description": "A tool.", "license": "MIT", "repository": "https://github.com/glinthq/extensions",
  "glint": ">=0.7.0",
  "downloads": {{ "tool": {{ "github": "a/tool", "tag": "1.0.0", "assets": {{
    "linux-x86_64": {{ "file": "tool", "sha256": "{old}", "program": "tool" }} }} }} }} }}
"#
            ),
        )
        .expect("manifest");
        let step = work.join("outputs");
        let bump = || {
            let args = [
                "bump",
                text(&folder),
                "--npm",
                &sources.npm,
                "--github",
                &sources.github,
            ];
            run(&args.map(str::to_string), Some(&step))
        };
        assert_eq!(bump().expect("bump"), "tool is up to date");
        registry.publish_release_bytes("a/tool", "1.1.0", "tool", b"two".to_vec());
        assert_eq!(
            bump().expect("bump"),
            "tool 1.0.0 → 1.0.1: tool 1.0.0 → 1.1.0"
        );
        let written = std::fs::read_to_string(folder.join("glint-extension.json")).expect("read");
        assert!(written.contains(r#""version": "1.0.1""#), "{written}");
        // The run that found nothing newer gave the step nothing.
        assert_eq!(
            std::fs::read_to_string(&step).expect("the step's outputs"),
            "branch=bump/tool-1.1.0\ntitle=feat(tool): 1.0.1 with tool 1.1.0\n"
        );
        assert_eq!(
            outputs(&publish::Bumped {
                id: "tool".into(),
                downloads: vec![
                    ("tool".into(), "1.0.0".into(), "1.1.0".into()),
                    ("lib".into(), "2.0.0".into(), "2.1.0".into()),
                ],
                version: ("1.0.0".into(), "1.0.1".into()),
            }),
            "branch=bump/tool-1.1.0-2.1.0\ntitle=feat(tool): 1.0.1 with tool 1.1.0, lib 2.1.0\n"
        );
        std::fs::remove_dir_all(&work).ok();
    }

    /// End to end: the commands of the registry's check.yml and publish.yml, with the options they
    /// give, from a new key to a signed index.
    #[test]
    fn keygen_check_build_index() {
        const EXTENSION: &str = "$REGISTRY/glint/typescript --owner glinthq --glint \
             --registry $REGISTRY --id typescript --offline";
        let work = dir("tool");
        let registry =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../infra/extensions-registry");
        let tool = |line: &str| {
            let args: Vec<String> = line
                .split_whitespace()
                .map(|arg| {
                    arg.replace("$REGISTRY", text(&registry))
                        .replace("$WORK", text(&work))
                })
                .collect();
            run(&args, Some(&work.join("outputs")))
                .unwrap_or_else(|error| panic!("{line}: {error}"))
        };
        let read = |name: &str| std::fs::read_to_string(work.join(name)).expect("written");

        let said = tool("keygen $WORK/keys/store.key");
        let public = tool("public-key $WORK/keys/store.key");
        assert!(said.contains(&public), "{said}");

        assert_eq!(
            tool(&format!("check {EXTENSION} --comment $WORK/comment.md")),
            "typescript 1.0.0 passes the store's checks; a permission needs review"
        );
        assert_eq!(read("outputs"), "needs_review=true\n");
        // The comment is for every system, whichever one the check runs on.
        let comment = read("comment.md");
        for said in [
            "needs review",
            "Downloads typescript-darwin-arm64 7.0.2",
            "Downloads typescript-win32-x64 7.0.2",
        ] {
            assert!(comment.contains(said), "{said}: {comment}");
        }

        let build = format!(
            "build {EXTENSION} --skip-published --path glint/typescript --commit abc123 \
             --repository https://github.com/glinthq/extensions --out $WORK/dist"
        );
        tool(&build);
        let archive = std::fs::read(work.join("dist/typescript-1.0.0.tar.gz")).expect("built");
        std::fs::write(work.join("index-state.json"), "{ \"sequence\": 9 }\n").expect("state");
        let index = "index --state $WORK/index-state.json --withdrawn $REGISTRY/withdrawn.json \
                     --key $WORK/keys/store.key --url https://store.example \
                     --out $WORK/index.json";
        let said = tool(&format!("{index} --built $WORK/dist/built.json"));
        assert!(said.ends_with("index.json signed, sequence 10"), "{said}");
        let key = public.parse().expect("the printed key");
        let first = index::verify(&read("index.json"), &key).expect("signed with the store key");
        let listed = first.entry("typescript").and_then(|entry| entry.newest());
        let listed = listed.expect("listed");
        assert_eq!(
            listed.archive.url,
            "https://store.example/a/typescript-1.0.0.tar.gz"
        );
        assert_eq!(listed.archive.size, archive.len() as u64);
        assert_eq!(
            (&*listed.source.commit, &*listed.source.path),
            ("abc123", "glint/typescript")
        );

        // The next run builds only what the index lacks, and signs the same list again.
        assert_eq!(
            tool(&format!("{build} --index $WORK/index.json")),
            "typescript 1.0.0 is published already"
        );
        tool(&format!("{index} --previous $WORK/index.json"));
        let again = index::verify(&read("index.json"), &key).expect("signed again");
        assert_eq!(again.sequence, 11);
        assert_eq!(again.extensions, first.extensions);
        std::fs::remove_dir_all(&work).ok();
    }
}
