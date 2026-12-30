//! `glint-release`: the publishing side of updates (see `docs/RELEASING.md`).
//!
//! ```text
//! glint-release keygen <key-file>          create the release key (once)
//! glint-release public-key <key-file>      print its public half
//! glint-release platform                   print this machine's platform name
//! glint-release stamp <dir> --version <version> [--platform <name>]
//!                                          write release.json into an app folder
//! glint-release pack <app> <archive>       pack the app into a tar.gz
//! glint-release publish --key <key-file> --version <version> --archive <file>
//!                       --manifest <latest.json> [--platform <name>]
//!                       [--url <archive url>] [--notes-url <https url>]
//! glint-release merge --public-key <key> --out <latest.json> <feed.json>…
//! glint-release verify --public-key <key> --manifest <latest.json> [--dir <folder>]
//! glint-release check --public-key <key> --feed <url> [--current <version>]
//!                     [--platform <name>]
//! ```
//!
//! A macOS release is `pack` and `publish` on one machine. With Linux and
//! Windows each platform is built on its own machine: `stamp` the app folder
//! (a bundle needs no stamp), `pack`, `publish` into a feed of that machine,
//! and one job `merge`s those feeds into the `latest.json` that goes out.

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use glint_update::feed::{Manifest, signed_message};
use glint_update::{PublicKey, SecretKey, Version, publish};

const USAGE: &str = "\
glint-release: sign and publish Glint updates

  keygen <key-file>        create the release key (once; keep it safe and private)
  public-key <key-file>    print the public half (GLINT_UPDATE_PUBLIC_KEY)
  platform                 print this machine's platform name
  stamp <dir> --version <version> [--platform <name>]
                           write release.json into an app folder (Linux, Windows)
                           before it is packed
  pack <app> <archive>     pack the app (Glint.app, or a stamped app folder) into a tar.gz
  publish --key <key-file> --version <version> --archive <file> --manifest <latest.json>
          [--platform <name>] [--url <archive url>] [--notes-url <https url>]
                           sign the archive and write it into the feed
  merge --public-key <key> --out <latest.json> <feed.json>...
                           join the feeds each platform's machine wrote for one version
  verify --public-key <key> --manifest <latest.json> [--dir <folder>]
                           check a feed (and the archives in <folder>) before uploading
  check --public-key <key> --feed <url> [--current <version>] [--platform <name>]
                           ask a published feed what an installed Glint would get
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("glint-release: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<()> {
    let Some((command, rest)) = args.split_first() else {
        print!("{USAGE}");
        return Ok(());
    };
    match command.as_str() {
        "keygen" => {
            let path = one_path(rest, "keygen <key-file>")?;
            let key = SecretKey::generate()?;
            key.save(&path)?;
            println!("Release key written to {}", path.display());
            println!("Keep it private and backed up: without it no installed Glint can update.");
            println!("Public key (GLINT_UPDATE_PUBLIC_KEY): {}", key.public_key());
            Ok(())
        }
        "public-key" => {
            let path = one_path(rest, "public-key <key-file>")?;
            println!("{}", SecretKey::load(&path)?.public_key());
            Ok(())
        }
        "platform" => {
            println!("{}", glint_update::platform());
            Ok(())
        }
        "pack" => {
            let [app, archive] = rest else {
                bail!("usage: pack <app> <archive>");
            };
            publish::pack(Path::new(app), Path::new(archive))?;
            let (size, sha256) = glint_update::fetch::digest_of(Path::new(archive))?;
            println!("{archive}: {size} bytes, sha256 {sha256}");
            Ok(())
        }
        "stamp" => stamp_command(rest),
        "publish" => publish_command(rest),
        "merge" => merge_command(rest),
        "verify" => verify_command(rest),
        "check" => check_command(rest),
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            Ok(())
        }
        other => bail!("unknown command {other:?}\n\n{USAGE}"),
    }
}

fn one_path(args: &[String], usage: &str) -> Result<PathBuf> {
    match args {
        [path] => Ok(PathBuf::from(path)),
        _ => bail!("usage: {usage}"),
    }
}

/// `--name value` pairs.
fn options(args: &[String], known: &[&str]) -> Result<BTreeMap<String, String>> {
    let (plain, found) = arguments(args, known)?;
    match plain.first() {
        Some(arg) => bail!("unknown option {arg:?}"),
        None => Ok(found),
    }
}

/// `--name value` pairs and, in any order among them, plain arguments (the
/// folder of `stamp`, the feeds of `merge`).
fn arguments<'a>(
    args: &'a [String],
    known: &[&str],
) -> Result<(Vec<&'a str>, BTreeMap<String, String>)> {
    let mut plain = Vec::new();
    let mut found = BTreeMap::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let Some(name) = arg.strip_prefix("--") else {
            plain.push(arg.as_str());
            continue;
        };
        if !known.contains(&name) {
            bail!("unknown option {arg:?}");
        }
        let value = args
            .next()
            .ok_or_else(|| anyhow!("--{name} needs a value"))?;
        found.insert(name.to_owned(), value.clone());
    }
    Ok((plain, found))
}

fn required<'a>(options: &'a BTreeMap<String, String>, name: &str) -> Result<&'a str> {
    options
        .get(name)
        .map(String::as_str)
        .ok_or_else(|| anyhow!("--{name} is required"))
}

/// Marks an app folder as a release of a version, before it is packed.
fn stamp_command(args: &[String]) -> Result<()> {
    let (plain, options) = arguments(args, &["version", "platform"])?;
    let [dir] = plain.as_slice() else {
        bail!("usage: stamp <dir> --version <version> [--platform <name>]");
    };
    let version = Version::parse(required(&options, "version")?).context("--version")?;
    let platform = options
        .get("platform")
        .cloned()
        .unwrap_or_else(glint_update::platform);
    publish::stamp(Path::new(dir), &version, &platform)?;
    println!("{dir}: version {version} for {platform}");
    Ok(())
}

fn publish_command(args: &[String]) -> Result<()> {
    let options = options(
        args,
        &[
            "key",
            "version",
            "archive",
            "manifest",
            "platform",
            "url",
            "notes-url",
        ],
    )?;
    let key = SecretKey::load(Path::new(required(&options, "key")?))?;
    let version = Version::parse(required(&options, "version")?).context("--version")?;
    let archive = PathBuf::from(required(&options, "archive")?);
    let manifest = PathBuf::from(required(&options, "manifest")?);
    let platform = options
        .get("platform")
        .cloned()
        .unwrap_or_else(glint_update::platform);
    // By default the archive sits beside the feed under its own name.
    let url = match options.get("url") {
        Some(url) => url.clone(),
        None => archive
            .file_name()
            .ok_or_else(|| anyhow!("{} has no file name", archive.display()))?
            .to_string_lossy()
            .into_owned(),
    };
    let notes_url = options.get("notes-url").map(String::as_str);
    let asset = publish::asset(&key, &version, &platform, &archive, &url, notes_url)?;
    let feed = publish::write_manifest(&manifest, &version, notes_url, &platform, asset)?;
    println!("{}: {}", manifest.display(), summary(&feed));
    Ok(())
}

/// Joins the feeds that each platform's machine wrote into the one that goes
/// out, refusing what the release key did not sign.
fn merge_command(args: &[String]) -> Result<()> {
    let (inputs, options) = arguments(args, &["public-key", "out"])?;
    ensure!(
        !inputs.is_empty(),
        "usage: merge --public-key <key> --out <latest.json> <feed.json>..."
    );
    let key: PublicKey = required(&options, "public-key")?.parse()?;
    let out = PathBuf::from(required(&options, "out")?);
    // All read before anything is written: `--out` may be one of them.
    let feeds = inputs
        .iter()
        .map(|path| read_feed(Path::new(path)))
        .collect::<Result<Vec<_>>>()?;
    let feed = publish::merge(&feeds, &key)?;
    publish::save(&out, &feed)?;
    println!("{}: {}", out.display(), summary(&feed));
    Ok(())
}

fn read_feed(manifest: &Path) -> Result<Manifest> {
    let text = std::fs::read_to_string(manifest).with_context(|| manifest.display().to_string())?;
    Manifest::parse(&text).with_context(|| manifest.display().to_string())
}

/// `version 0.2.0 for linux-x86_64, macos-aarch64`.
fn summary(feed: &Manifest) -> String {
    format!(
        "version {} for {}",
        feed.version,
        feed.platforms
            .keys()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn verify_command(args: &[String]) -> Result<()> {
    let options = options(args, &["public-key", "manifest", "dir"])?;
    let key: PublicKey = required(&options, "public-key")?.parse()?;
    let manifest = PathBuf::from(required(&options, "manifest")?);
    let dir = options.get("dir").map(PathBuf::from);
    let feed = read_feed(&manifest)?;
    let version = feed.version()?;
    if feed.platforms.is_empty() {
        bail!("{} has no platforms", manifest.display());
    }
    let notes_url = feed.notes_url.as_deref().filter(|url| !url.is_empty());
    for (platform, asset) in &feed.platforms {
        let message = signed_message(&version, platform, asset.size, &asset.sha256, notes_url);
        key.verify(&message, &asset.signature)
            .with_context(|| platform.clone())?;
        let mut checked = "signature ok";
        if let Some(dir) = &dir {
            let name = asset.url.rsplit('/').next().unwrap_or(&asset.url);
            // Another platform's archive was built on another machine.
            if dir.join(name).is_file() {
                let (size, sha256) = glint_update::fetch::digest_of(&dir.join(name))?;
                if size != asset.size || sha256 != asset.sha256 {
                    bail!("{platform}: {name} is not the archive the feed names");
                }
                checked = "signature and archive ok";
            } else {
                checked = "signature ok (its archive is not in this folder)";
            }
        }
        println!("{version} {platform}: {checked}");
    }
    Ok(())
}

/// Asks a published feed the way an installed Glint does: the same request, the
/// same checks. After an upload this says whether running copies will see it.
fn check_command(args: &[String]) -> Result<()> {
    let options = options(args, &["public-key", "feed", "current", "platform"])?;
    let source = glint_update::Source {
        feed_url: required(&options, "feed")?.to_owned(),
        public_key: required(&options, "public-key")?.parse()?,
        user_agent: format!("glint-release/{}", env!("CARGO_PKG_VERSION")),
    };
    let current = match options.get("current") {
        Some(version) => Version::parse(version).context("--current")?,
        None => Version::new(0, 0, 0),
    };
    let platform = options
        .get("platform")
        .cloned()
        .unwrap_or_else(glint_update::platform);
    match glint_update::fetch::check_for(&source, &current, &platform)? {
        Some(release) => {
            println!(
                "{platform}: Glint {current} would update to {}",
                release.version
            );
            println!("  archive: {} ({} bytes)", release.url, release.size);
            if let Some(notes) = &release.notes_url {
                println!("  notes:   {notes}");
            }
        }
        None => println!("{platform}: nothing newer than {current} in the feed"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_update::ReleaseInfo;

    fn scratch(name: &str) -> PathBuf {
        let dir = glint_platform::temp::run_dir(&format!("glint-release-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    /// Runs the tool with these arguments.
    fn tool(args: &[&str]) -> Result<()> {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        run(&args)
    }

    fn text(path: &Path) -> &str {
        path.to_str().expect("a utf-8 path")
    }

    /// Options and plain arguments come in any order. The platform is this machine's when nobody
    /// names one.
    #[test]
    fn stamp_marks_an_app_folder() {
        let dir = scratch("stamp");
        let app = text(&dir);
        let here = glint_update::platform();
        let mac = [
            "stamp",
            app,
            "--version",
            "0.2.0",
            "--platform",
            "macos-x86_64",
        ];
        let last = ["stamp", "--version", "0.3.0", app];
        for (args, version, platform) in [
            (&mac[..], Version::new(0, 2, 0), "macos-x86_64"),
            (&last, Version::new(0, 3, 0), &here),
        ] {
            tool(args).expect("stamped");
            let stamped = ReleaseInfo::read(&dir).expect("the stamp");
            assert_eq!(stamped, ReleaseInfo::new(&version, platform));
        }
        for (args, why) in [
            (&["stamp", app][..], "--version is required"),
            (&["stamp", app, "--version"], "--version needs a value"),
            (
                &["stamp", app, "--version", "next"],
                "--version: unexpected character",
            ),
            (
                &["stamp", app, "--versoin", "0.2.0"],
                "unknown option \"--versoin\"",
            ),
            (&["stamp", "--version", "0.2.0"], "usage: stamp <dir>"),
            (
                &["stamp", app, app, "--version", "0.2.0"],
                "usage: stamp <dir>",
            ),
            // This one takes options only.
            (&["verify", "latest.json"], "unknown option \"latest.json\""),
        ] {
            let refused = format!("{:#}", tool(args).expect_err(why));
            assert!(refused.contains(why), "{refused}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn merge_joins_the_feeds_of_each_platform() {
        let dir = scratch("merge");
        let key_file = dir.join("release.key");
        tool(&["keygen", text(&key_file)]).expect("key");
        let key = SecretKey::load(&key_file).expect("key").public_key();
        let key = key.to_string();
        // Each platform publishes into a feed of its own, as on its own machine.
        let publish = |platform: &str, version: &str| {
            let archive = dir.join(format!("Glint-{version}-{platform}.tar.gz"));
            std::fs::write(&archive, format!("{platform} {version}")).expect("the archive");
            let feed = dir.join(format!("{platform}-{version}.json"));
            #[rustfmt::skip]
            tool(&[
                "publish", "--key", text(&key_file), "--version", version, "--platform", platform,
                "--archive", text(&archive), "--manifest", text(&feed),
                "--notes-url", "https://example.com/notes",
            ])
            .expect("published");
            feed
        };
        let [mac, linux, windows] = ["macos-aarch64", "linux-x86_64", "windows-x86_64"]
            .map(|platform| publish(platform, "0.2.0"));
        let merge = |key: &str, out: &Path, feeds: &[&PathBuf]| {
            let mut args = vec!["merge", "--public-key", key, "--out", text(out)];
            args.extend(feeds.iter().map(|feed| text(feed)));
            tool(&args)
        };

        let latest = dir.join("site/latest.json");
        merge(&key, &latest, &[&mac, &linux, &windows]).expect("merged");
        let merged = read_feed(&latest).expect("the feed");
        assert_eq!(
            summary(&merged),
            "version 0.2.0 for linux-x86_64, macos-aarch64, windows-x86_64"
        );
        assert_eq!(
            merged.notes_url.as_deref(),
            Some("https://example.com/notes")
        );
        // The tool's own check accepts it, with the archives beside.
        let (feed, archives) = (text(&latest), text(&dir));
        let verify = [
            "verify",
            "--public-key",
            &key,
            "--manifest",
            feed,
            "--dir",
            archives,
        ];
        tool(&verify).expect("verified");
        std::fs::write(dir.join("Glint-0.2.0-linux-x86_64.tar.gz"), "other").expect("written");
        let refused = tool(&verify).expect_err("another archive").to_string();
        let why = "linux-x86_64: Glint-0.2.0-linux-x86_64.tar.gz is not the archive the feed names";
        assert_eq!(refused, why);

        // Into one of its own inputs: a feed that grows as platforms arrive.
        merge(&key, &mac, &[&mac, &linux]).expect("merged in place");
        assert_eq!(read_feed(&mac).expect("the feed").platforms.len(), 2);

        // A feed that is refused is not written.
        let older = publish("linux-aarch64", "0.1.9");
        let nowhere = dir.join("refused.json");
        let foreign = SecretKey::generate().expect("another key").public_key();
        for (key, feeds, why) in [
            (
                &key,
                &[&linux, &older][..],
                "name different versions: 0.2.0 and 0.1.9",
            ),
            (
                &foreign.to_string(),
                &[&linux],
                "does not match the release key",
            ),
            (&key, &[&linux, &nowhere], "refused.json"),
            (&key, &[], "usage: merge"),
        ] {
            let refused = format!("{:#}", merge(key, &nowhere, feeds).expect_err(why));
            assert!(refused.contains(why), "{refused}");
            assert!(!nowhere.exists(), "{why}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
