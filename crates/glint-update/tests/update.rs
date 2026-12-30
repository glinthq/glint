//! The feed and a release's archive over http, from a server on this machine.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use glint_update::{Progress, SecretKey, Source, Version, publish};

/// Serves the files of a folder over http on 127.0.0.1.
struct Server {
    url: String,
    requests: Arc<AtomicUsize>,
}

impl Server {
    fn start(root: PathBuf) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = requests.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                counter.fetch_add(1, Ordering::SeqCst);
                serve(stream, &root).ok();
            }
        });
        Self { url, requests }
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    /// Where a Glint that knows `key` asks for updates.
    fn source(&self, key: &SecretKey) -> Source {
        Source {
            feed_url: format!("{}/latest.json", self.url),
            public_key: key.public_key(),
            user_agent: "Glint-test/0.0.0".into(),
        }
    }
}

fn serve(mut stream: TcpStream, root: &Path) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut line = String::new();
    while reader.read_line(&mut line)? > 2 {
        line.clear();
    }
    let path = request.split_whitespace().nth(1).unwrap_or("/");
    let (status, body) = match std::fs::read(root.join(path.trim_start_matches('/'))) {
        Ok(body) => ("200 OK", body),
        Err(_) => ("404 Not Found", Vec::new()),
    };
    let length = body.len();
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
    )?;
    stream.write_all(&body)
}

fn scratch(name: &str) -> PathBuf {
    let dir = glint_platform::temp::run_dir(&format!("glint-update-e2e-{name}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(dir.join("site")).expect("scratch");
    dir
}

/// Publishes 0.2.0 into `site`: its archive for this machine holds `bytes`.
fn publish_version(site: &Path, key: &SecretKey, bytes: &[u8]) -> PathBuf {
    let version = Version::new(0, 2, 0);
    let platform = glint_update::platform();
    let name = glint_update::archive_name(&version, &platform);
    let archive = site.join(&name);
    std::fs::write(&archive, bytes).expect("the archive");
    let asset = publish::asset(key, &version, &platform, &archive, &name, None).expect("signed");
    let latest = site.join("latest.json");
    publish::write_manifest(&latest, &version, None, &platform, asset).expect("the feed");
    archive
}

/// The archive comes in several reads here, as a real one does.
#[test]
fn a_download_is_kept_only_when_it_is_the_signed_archive() {
    let dir = scratch("download");
    let site = dir.join("site");
    let key = SecretKey::generate().expect("key");
    let bytes: Vec<u8> = (0..=u8::MAX).cycle().take(200_000).collect();
    let archive = publish_version(&site, &key, &bytes);
    let server = Server::start(site);
    let source = server.source(&key);
    let release = glint_update::check(&source, &Version::new(0, 1, 0)).expect("the feed");
    let release = release.expect("0.2.0 is newer");
    let latest = glint_update::check(&source, &release.version).expect("the feed");
    assert_eq!(latest, None, "0.2.0 is the newest");

    let cache = dir.join("cache");
    let download = |progress: &Progress| {
        glint_update::download(&source, &release, &cache, progress)
            .map_err(|refused| format!("{refused:#}"))
    };
    let kept = || std::fs::read_dir(&cache).expect("the cache").count();
    let mut other = bytes.clone();
    other[150_000] ^= 1;
    let longer = [&bytes[..], b"more"].concat();
    for (served, why) in [
        (
            Some(&other[..]),
            "is not the archive the release names (SHA-256 differs)",
        ),
        (Some(&longer), "is larger than the release (200000 bytes)"),
        (
            Some(&bytes[..150_000]),
            "ended early (150000 of 200000 bytes)",
        ),
        (None, "the update was not found on the server (404)"),
    ] {
        match served {
            Some(served) => std::fs::write(&archive, served).expect("on the server"),
            None => std::fs::remove_file(&archive).expect("gone from the server"),
        }
        let refused = download(&Progress::default()).expect_err(why);
        assert!(refused.contains(why), "{refused}");
        assert_eq!(kept(), 0, "{why}");
    }
    std::fs::write(&archive, &bytes).expect("on the server");
    let cancelled = Progress::default();
    cancelled.cancel();
    assert_eq!(
        download(&cancelled).expect_err("cancelled"),
        "the download was cancelled"
    );
    assert_eq!(kept(), 0);

    let progress = Progress::default();
    let path = download(&progress).expect("downloaded");
    assert!(std::fs::read(&path).expect("the download") == bytes);
    assert_eq!((progress.received(), kept()), (200_000, 1));
    // What an earlier run left is not fetched again, but only when it is the archive.
    let before = server.requests();
    let progress = Progress::default();
    assert_eq!(download(&progress).expect("still there"), path);
    assert_eq!((progress.received(), server.requests()), (200_000, before));
    std::fs::write(&path, &other).expect("another file under its name");
    download(&Progress::default()).expect("downloaded again");
    assert!(std::fs::read(&path).expect("the download") == bytes);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_feed_that_is_missing_or_not_ours_is_an_error() {
    let dir = scratch("feed");
    let site = dir.join("site");
    let key = SecretKey::generate().expect("key");
    let server = Server::start(site.clone());
    let refused = |feed_url: &str, why: &str| {
        let source = Source {
            feed_url: feed_url.into(),
            ..server.source(&key)
        };
        let refused = glint_update::check(&source, &Version::new(0, 1, 0)).expect_err(why);
        assert!(format!("{refused:#}").contains(why), "{refused:#}");
    };
    let feed = format!("{}/latest.json", server.url);

    refused(&feed, "the update feed was not found on the server (404)");
    let foreign = SecretKey::generate().expect("another key");
    publish_version(&site, &foreign, b"evil");
    refused(&feed, "the signature does not match the release key");
    std::fs::write(site.join("latest.json"), "<html>Welcome</html>").expect("a page");
    refused(&feed, "the update feed is not a valid manifest");
    // Nobody listens there, and the last one is not asked at all.
    refused(
        "http://127.0.0.1:9/latest.json",
        "could not connect to the update server",
    );
    refused(
        "http://updates.example.com/latest.json",
        "updates are fetched over https only",
    );
    std::fs::remove_dir_all(&dir).ok();
}
