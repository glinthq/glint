//! Making a release: stamping and packing the app, signing the archive and
//! writing the feed (what the `glint-release` tool does; see
//! `docs/RELEASING.md`).

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use semver::Version;

use crate::feed::{Asset, Manifest, signed_message};
use crate::install::ReleaseInfo;
use crate::sign::{PublicKey, SecretKey};

/// Writes `release.json` into the app folder `dir`, saying it is `version`
/// built for `platform`. Do this before [`pack`] on Linux and Windows: an
/// installed copy knows itself by this file, and refuses an update without it
/// (a macOS bundle has its `Info.plist` instead).
pub fn stamp(dir: &Path, version: &Version, platform: &str) -> Result<()> {
    ensure!(dir.is_dir(), "{} is not an app folder", dir.display());
    ensure!(
        !platform.trim().is_empty(),
        "the platform of {} has no name",
        dir.display()
    );
    ReleaseInfo::new(version, platform.trim()).write(dir)
}

/// Packs the app at `app` (a folder such as `Glint.app`) into the `tar.gz` at
/// `archive`, the app being the archive's one entry. Symlinks stay links, the
/// executable stays executable; dates and owners are fixed values, so the same
/// app always packs to the same bytes.
pub fn pack(app: &Path, archive: &Path) -> Result<()> {
    ensure!(app.is_dir(), "{} is not an app folder", app.display());
    let name = app
        .file_name()
        .ok_or_else(|| anyhow!("{} has no name", app.display()))?;
    if let Some(parent) = archive.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(archive)
        .with_context(|| format!("cannot write {}", archive.display()))?;
    let gz = flate2::write::GzEncoder::new(file, flate2::Compression::best());
    let mut tar = tar::Builder::new(gz);
    tar.mode(tar::HeaderMode::Deterministic);
    tar.follow_symlinks(false);
    append(&mut tar, app, Path::new(name))?;
    tar.into_inner()
        .and_then(|gz| gz.finish())
        .and_then(|file| file.sync_all())
        .with_context(|| format!("cannot finish {}", archive.display()))?;
    Ok(())
}

/// Adds a folder in name order (the file system's own order differs between
/// machines).
fn append<W: std::io::Write>(tar: &mut tar::Builder<W>, from: &Path, name: &Path) -> Result<()> {
    tar.append_dir(name, from)
        .with_context(|| format!("cannot pack {}", from.display()))?;
    let mut entries: Vec<_> = std::fs::read_dir(from)?
        .collect::<std::io::Result<_>>()
        .with_context(|| format!("cannot read {}", from.display()))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let name = name.join(entry.file_name());
        if entry.file_name() == ".DS_Store" {
            continue;
        }
        if entry.file_type()?.is_dir() {
            append(tar, &path, &name)?;
        } else {
            // Files and symlinks (kept as links).
            tar.append_path_with_name(&path, &name)
                .with_context(|| format!("cannot pack {}", path.display()))?;
        }
    }
    Ok(())
}

/// The feed entry for `archive`: its size and digest, signed for `version` on
/// `platform`. `url` is where the app will download it (absolute, or relative to
/// the feed).
pub fn asset(
    key: &SecretKey,
    version: &Version,
    platform: &str,
    archive: &Path,
    url: &str,
    notes_url: Option<&str>,
) -> Result<Asset> {
    let (size, sha256) = crate::fetch::digest_of(archive)?;
    ensure!(size > 0, "{} is empty", archive.display());
    let message = signed_message(version, platform, size, &sha256, notes_url);
    Ok(Asset {
        url: url.to_owned(),
        size,
        sha256,
        signature: key.sign(&message),
    })
}

/// Writes `asset` into the feed at `manifest`. A feed already at `version`
/// keeps its other platforms (each platform publishes on its own machine); an
/// older feed is replaced. The notes link is part of every signature, so it
/// cannot differ between the platforms of one version.
pub fn write_manifest(
    manifest: &Path,
    version: &Version,
    notes_url: Option<&str>,
    platform: &str,
    asset: Asset,
) -> Result<Manifest> {
    if let Some(url) = notes_url {
        ensure!(
            url.starts_with("https://"),
            "the notes URL must be https: {url}"
        );
    }
    let existing = match std::fs::read_to_string(manifest) {
        Ok(text) => Some(Manifest::parse(&text).with_context(|| manifest.display().to_string())?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).with_context(|| manifest.display().to_string()),
    };
    let mut feed = match existing {
        Some(feed) if feed.version()? == *version => {
            if feed.notes_url.as_deref() != notes_url && !feed.platforms.is_empty() {
                bail!(
                    "version {version} is already published with notes {:?}; publish every \
                     platform with the same notes URL",
                    feed.notes_url
                );
            }
            feed
        }
        Some(feed) if feed.version()? > *version => bail!(
            "{} already names version {}, newer than {version}",
            manifest.display(),
            feed.version
        ),
        _ => Manifest {
            version: version.to_string(),
            notes_url: None,
            platforms: Default::default(),
        },
    };
    feed.notes_url = notes_url.map(str::to_owned);
    feed.platforms.insert(platform.to_owned(), asset);
    save(manifest, &feed)?;
    Ok(feed)
}

/// Writes `feed` to the file `manifest`, replacing what is there.
pub fn save(manifest: &Path, feed: &Manifest) -> Result<()> {
    let text = serde_json::to_string_pretty(feed)? + "\n";
    if let Some(parent) = manifest.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    // Written beside and renamed: a server never serves half a feed.
    let partial = manifest.with_extension("json.part");
    std::fs::write(&partial, text)
        .with_context(|| format!("cannot write {}", partial.display()))?;
    std::fs::rename(&partial, manifest)
        .with_context(|| format!("cannot write {}", manifest.display()))?;
    Ok(())
}

/// Joins the feeds of one version into one feed with every platform. Each
/// platform is built and signed on its own machine and writes a feed of its
/// own there ([`write_manifest`] joins only what one machine has on disk); the
/// job that publishes the release brings them together with this.
///
/// It is the last look before a feed goes out, so it refuses what an installed
/// copy would refuse or stumble over: an entry the release key did not sign,
/// feeds of different versions or with different notes links (the link is part
/// of every signature), and two different archives for one platform.
pub fn merge(feeds: &[Manifest], key: &PublicKey) -> Result<Manifest> {
    let first = feeds.first().ok_or_else(|| anyhow!("no feeds to merge"))?;
    let version = first.version()?;
    let notes_url = notes_of(first);
    if let Some(url) = notes_url {
        ensure!(
            url.starts_with("https://"),
            "the notes URL must be https: {url}"
        );
    }
    let mut platforms: BTreeMap<String, Asset> = BTreeMap::new();
    for feed in feeds {
        let named = feed.version()?;
        ensure!(
            named == version,
            "the feeds name different versions: {version} and {named}"
        );
        ensure!(
            notes_of(feed) == notes_url,
            "the feeds of version {version} name different notes: {:?} and {:?}; publish \
             every platform with the same notes URL",
            notes_url,
            notes_of(feed)
        );
        // Most likely the wrong file: a platform's own feed always names it.
        ensure!(
            !feed.platforms.is_empty(),
            "a feed of version {version} has no platforms"
        );
        for (platform, asset) in &feed.platforms {
            let message = signed_message(&version, platform, asset.size, &asset.sha256, notes_url);
            key.verify(&message, &asset.signature)
                .with_context(|| format!("version {version} for {platform}"))?;
            match platforms.get(platform) {
                // The same entry twice (a job that ran again) is one entry.
                Some(known) if known == asset => {}
                Some(_) => bail!("two feeds name different archives for {platform}"),
                None => {
                    platforms.insert(platform.clone(), asset.clone());
                }
            }
        }
    }
    Ok(Manifest {
        version: version.to_string(),
        notes_url: notes_url.map(str::to_owned),
        platforms,
    })
}

/// A feed's notes link; an empty one is none, as the app reads it.
fn notes_of(feed: &Manifest) -> Option<&str> {
    feed.notes_url.as_deref().filter(|url| !url.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Installation, Platform, Release, archive_name, install};

    const NOTES: &str = "https://example.com/glint/0.2.0";

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = glint_platform::temp::run_dir(&format!("glint-publish-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    /// What a Glint 0.1.0 of the platform gets from the feed.
    fn offered(feed: &Manifest, platform: &str, key: &SecretKey) -> Release {
        let from = "https://example.com/glint/latest.json";
        let running = Version::new(0, 1, 0);
        let release = feed.release_for(from, platform, &running, &key.public_key());
        release.expect("signed").expect("newer")
    }

    /// A link stays a link, and the program one that runs. The same app gives the same bytes,
    /// whenever it was built and whatever Finder left in it.
    #[test]
    fn a_packed_app_unpacks_to_the_same_app() {
        let dir = scratch("pack");
        let archives = ["first", "second"].map(|build| {
            let app = dir.join(build).join("Glint.app");
            let program = app.join("Contents/MacOS/Glint");
            std::fs::create_dir_all(app.join("Contents/MacOS")).expect("the app's folders");
            std::fs::write(&program, "binary").expect("the program");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let runs = std::fs::Permissions::from_mode(0o755);
                std::fs::set_permissions(&program, runs).expect("a program");
                std::os::unix::fs::symlink("MacOS/Glint", app.join("Contents/glint"))
                    .expect("link");
            }
            if build == "second" {
                std::fs::write(app.join("Contents/.DS_Store"), "icons").expect("Finder's file");
                let program = std::fs::File::options().write(true).open(&program);
                let day = std::time::Duration::from_secs(86_400);
                let earlier = std::time::SystemTime::UNIX_EPOCH + day;
                program
                    .and_then(|file| file.set_modified(earlier))
                    .expect("another day");
            }
            let archive = dir.join(build).join("out/Glint.tar.gz");
            pack(&app, &archive).expect("packed");
            archive
        });
        let [first, second] = archives
            .each_ref()
            .map(|file| std::fs::read(file).expect("bytes"));
        assert!(first == second, "one app, two archives");

        let app = install::unpack(&archives[0], &dir.join("unpacked")).expect("unpacked");
        assert_eq!(app.file_name().expect("a name"), "Glint.app");
        let program = app.join("Contents/MacOS/Glint");
        assert_eq!(
            std::fs::read_to_string(&program).expect("the program"),
            "binary"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&program)
                .expect("the program")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755);
            let link = std::fs::read_link(app.join("Contents/glint")).expect("a link");
            assert_eq!(link, Path::new("MacOS/Glint"));
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Each platform joins the feed of its version. The notes are in every signature there, so no
    /// platform brings its own; an older version never takes the feed's place.
    #[test]
    fn publishing_writes_a_feed_the_app_accepts() {
        let dir = scratch("feed");
        let key = SecretKey::generate().expect("key");
        let archive = dir.join("Glint.tar.gz");
        std::fs::write(&archive, "archive bytes").expect("the archive");
        let latest = dir.join("site/latest.json");
        let publish = |version: &str, platform: &str, notes: Option<&str>| {
            let version = Version::parse(version).expect(version);
            let file = archive_name(&version, platform);
            let asset = asset(&key, &version, platform, &archive, &file, notes)?;
            write_manifest(&latest, &version, notes, platform, asset)
        };
        let written = || std::fs::read_to_string(&latest).expect("the feed");

        publish("0.2.0", "macos-aarch64", Some(NOTES)).expect("published");
        let feed = publish("0.2.0", "macos-x86_64", Some(NOTES)).expect("published");
        assert_eq!(Manifest::parse(&written()).expect("a feed"), feed);
        for platform in ["macos-aarch64", "macos-x86_64"] {
            let release = offered(&feed, platform, &key);
            let url = format!("https://example.com/glint/Glint-0.2.0-{platform}.tar.gz");
            assert_eq!((release.url, release.size), (url, 13));
            assert_eq!(release.notes_url.as_deref(), Some(NOTES));
        }

        let before = written();
        for (version, notes, why) in [
            ("0.2.0", None, "is already published with notes"),
            (
                "0.2.0",
                Some("http://example.com"),
                "the notes URL must be https",
            ),
            (
                "0.1.9",
                None,
                "already names version 0.2.0, newer than 0.1.9",
            ),
        ] {
            let refused = publish(version, "linux-x86_64", notes).expect_err(why);
            assert!(refused.to_string().contains(why), "{refused}");
            assert_eq!(written(), before, "{why}");
        }
        let next = publish("0.3.0", "macos-aarch64", None).expect("published");
        assert_eq!(next.version, "0.3.0");
        assert_eq!(next.platforms.len(), 1, "0.2.0's archives are not in it");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// On Linux and Windows a copy knows its update, and itself, by the stamp in the folder.
    #[test]
    fn a_stamped_folder_packs_into_an_update_the_app_accepts() {
        let dir = scratch("stamp");
        let version = Version::new(0, 2, 0);
        let [built, installed] = ["build", "home"].map(|folder| {
            let app = dir.join(folder).join("glint.app");
            std::fs::create_dir_all(app.join("bin")).expect("the app's folders");
            std::fs::write(app.join("bin/glint"), "binary").expect("the program");
            app
        });
        for (folder, platform, why) in [
            (&dir.join("missing"), "linux-x86_64", "is not an app folder"),
            (
                &built.join("bin/glint"),
                "linux-x86_64",
                "is not an app folder",
            ),
            (&built, " ", "has no name"),
        ] {
            let refused = stamp(folder, &version, platform)
                .expect_err(why)
                .to_string();
            assert!(refused.contains(why), "{refused}");
        }
        // A folder that is built again is stamped again.
        stamp(&built, &Version::new(0, 1, 9), "linux-aarch64").expect("stamped");
        stamp(&built, &version, " linux-x86_64\n").expect("stamped");
        let stamped = std::fs::read_to_string(built.join("release.json")).expect("the stamp");
        let read = r#"{"version":"0.2.0","platform":"linux-x86_64"}"#;
        assert_eq!(stamped.trim_end(), read);

        let archive = dir.join("Glint.tar.gz");
        pack(&built, &archive).expect("packed");
        let staged = install::unpack(&archive, &dir.join("unpacked")).expect("unpacked");
        stamp(&installed, &Version::new(0, 1, 0), "linux-x86_64").expect("stamped");
        let copy = Installation::of_executable(&installed.join("bin/glint"), Platform::Linux);
        let copy = copy.expect("an installed copy");
        install::check_staged_for(&staged, &copy, &version, "linux-x86_64").expect("its update");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Each platform's machine writes a feed of its own. Nobody looks at the one made of them
    /// before it goes out, so what an installed copy would refuse stops it here.
    #[test]
    fn the_feeds_of_each_platform_merge_into_one() {
        let dir = scratch("merge");
        let key = SecretKey::generate().expect("key");
        let archive = dir.join("Glint.tar.gz");
        // The feed one machine writes: every archive in it is another build.
        let builds = std::cell::Cell::new(0);
        let built = |key: &SecretKey, version: &str, notes: Option<&str>, platforms: &[&str]| {
            let parsed = Version::parse(version).expect(version);
            let archives = platforms.iter().map(|platform| {
                builds.set(builds.get() + 1);
                std::fs::write(&archive, format!("build {}", builds.get())).expect("the archive");
                let file = archive_name(&parsed, platform);
                let asset = asset(key, &parsed, platform, &archive, &file, notes);
                ((*platform).to_owned(), asset.expect("signed"))
            });
            Manifest {
                version: version.into(),
                notes_url: notes.map(str::to_owned),
                platforms: archives.collect(),
            }
        };
        let merged = |feeds: &[&Manifest]| {
            let feeds: Vec<_> = feeds.iter().map(|feed| (*feed).clone()).collect();
            merge(&feeds, &key.public_key())
        };
        let mac = built(
            &key,
            "0.2.0",
            Some(NOTES),
            &["macos-aarch64", "macos-x86_64"],
        );
        let linux = built(&key, "0.2.0", Some(NOTES), &["linux-x86_64"]);
        let windows = built(&key, "0.2.0", Some(NOTES), &["windows-x86_64"]);

        let all = merged(&[&mac, &linux, &windows]).expect("merged");
        let platforms = [
            "linux-x86_64",
            "macos-aarch64",
            "macos-x86_64",
            "windows-x86_64",
        ];
        assert_eq!(all.platforms.keys().collect::<Vec<_>>(), platforms);
        for platform in platforms {
            let url = format!("https://example.com/glint/Glint-0.2.0-{platform}.tar.gz");
            assert_eq!(offered(&all, platform, &key).url, url);
        }
        // Neither the order changes it nor a feed given twice, as by a job that ran again.
        let again = merged(&[&windows, &all, &mac, &linux, &mac]);
        assert_eq!(again.expect("merged"), all);
        let bare = built(&key, "0.2.0", None, &["linux-x86_64"]);
        let empty_link = Manifest {
            notes_url: Some(String::new()),
            ..built(&key, "0.2.0", None, &["macos-aarch64"])
        };
        let plain = merged(&[&bare, &empty_link]).expect("an empty link is none");
        assert_eq!(plain.notes_url, None);

        let older = built(&key, "0.1.9", Some(NOTES), &["linux-x86_64"]);
        let http = built(&key, "0.2.0", Some("http://example.com"), &["linux-x86_64"]);
        let other_key = SecretKey::generate().expect("another key");
        let foreign = built(&other_key, "0.2.0", Some(NOTES), &["linux-x86_64"]);
        let rebuilt = built(&key, "0.2.0", Some(NOTES), &["linux-x86_64"]);
        let nothing = built(&key, "0.2.0", Some(NOTES), &[]);
        for (feeds, why) in [
            (&[][..], "no feeds to merge"),
            (
                &[&mac, &older],
                "the feeds name different versions: 0.2.0 and 0.1.9",
            ),
            (
                &[&mac, &bare],
                "the feeds of version 0.2.0 name different notes",
            ),
            (&[&http], "the notes URL must be https"),
            (
                &[&mac, &foreign],
                "for linux-x86_64: the signature does not match the release key",
            ),
            (
                &[&linux, &rebuilt],
                "two feeds name different archives for linux-x86_64",
            ),
            (
                &[&mac, &nothing],
                "a feed of version 0.2.0 has no platforms",
            ),
        ] {
            let refused = format!("{:#}", merged(feeds).expect_err(why));
            assert!(refused.contains(why), "{refused}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
