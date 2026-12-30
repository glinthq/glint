//! The client against the stand-in server.

use std::sync::{Mutex, Once, PoisonError};

use glint_youtrack::fake::{FakeIssue, Reply, Server, TOKEN};
use glint_youtrack::{Address, Asked, Client, Error, MAX_FILE, PAGE, Token};

fn client(server: &Server) -> Client {
    client_with(&server.url(), TOKEN)
}

fn client_with(url: &str, token: &str) -> Client {
    Client::new(
        Address::parse(url).expect("an address"),
        Token::new(token).expect("a token"),
    )
}

fn asked(entity: &str, id: &str) -> Asked {
    Asked {
        entity: entity.into(),
        id: id.into(),
    }
}

#[test]
fn only_reads() {
    let server = Server::start_at("/youtrack");
    server.put(
        FakeIssue::new("2-1", "ADM-1", "The caret blinks")
            .comment("Seen it too", false)
            .file("log.txt", b"line", false),
    );
    let client = client(&server);
    assert_eq!(client.me().expect("me").shown_name(), "Anna Example");
    assert_eq!(client.issues("for: me", "", 0).expect("list").len(), 1);
    assert_eq!(
        client.issues("for: me", "caret", 0).expect("search").len(),
        1
    );
    let issue = client.issue("ADM-1").expect("issue");
    let mut bytes = Vec::new();
    client
        .download(&issue.attachments[0], &mut bytes)
        .expect("file");
    assert_eq!(bytes, b"line");
    client.linked(&[asked("2-1", "ADM-1")]).expect("linked");
    let requests = server.requests();
    assert!(requests.len() >= 7, "{requests:?}");
    assert!(requests.iter().all(|request| request.method == "GET"));

    // Nothing else can be sent: the client has no call that makes another request.
    let source = include_str!("../src/client.rs");
    for call in [
        ".post(", ".put(", ".patch(", ".delete(", ".run(", "Method::",
    ] {
        assert!(!source.contains(call), "{call} in the client");
    }
}

#[test]
fn the_token_stays_with_its_server() {
    let other = Server::start();
    let server = Server::start();
    server.put(FakeIssue::new("2-1", "ADM-1", "x").file("a.txt", b"a", false));
    let client = client(&server);

    server.route(
        "/api/users/me",
        Reply::redirect(&format!("{}/api/users/me", other.url())),
    );
    assert!(matches!(client.me(), Err(Error::Moved { to, .. }) if to == other.url()));
    assert!(other.requests().is_empty(), "the redirect was not followed");

    // On its own origin it is, with the token.
    server.unroute("/api/users/me");
    server.route("/api/users/me", Reply::redirect("/moved"));
    server.route(
        "/moved",
        Reply::json(200, r#"{"login":"anna","fullName":"T"}"#),
    );
    assert_eq!(client.me().expect("me").login, "anna");

    // A signed link needs no token, on the server or where it leads.
    let file = client.issue("ADM-1").expect("issue").attachments.remove(0);
    server.clear_requests();
    let mut out = Vec::new();
    client.download(&file, &mut out).expect("file");
    server.route(
        "/api/files/",
        Reply::redirect(&format!("{}/api/files/elsewhere", other.url())),
    );
    client.download(&file, &mut out).ok();
    let seen: Vec<_> = server
        .requests()
        .into_iter()
        .chain(other.requests())
        .collect();
    assert_eq!(seen.len(), 3, "{seen:?}");
    for request in seen {
        assert_eq!(request.header("authorization"), None, "{}", request.path);
        assert!(!format!("{request:?}").contains(TOKEN));
    }
}

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        LOGGED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(format!("{} {}", record.target(), record.args()));
    }

    fn flush(&self) {}
}

#[test]
fn the_token_is_never_printed() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        log::set_logger(&Capture).expect("the only logger");
        log::set_max_level(log::LevelFilter::Trace);
    });
    let server = Server::start();
    let client = client(&server);
    let mut said = vec![
        format!("{client:?}"),
        format!("{:?}", Token::new(TOKEN).expect("a token")),
    ];
    let echo = format!(r#"{{"error":"bad","error_description":"No such token {TOKEN}"}}"#);
    for reply in [
        Reply::json(400, &echo),
        Reply::json(418, &echo),
        Reply::json(401, &echo),
        Reply::json(500, &echo),
        Reply::hang_up(),
        Reply::redirect("http://127.0.0.1:1/api"),
    ] {
        server.route("/api/", reply);
        let error = client.issues("for: me", "", 0).expect_err("refused");
        said.push(format!("{error} {error:?}"));
        server.unroute("/api/");
    }
    client.me().expect("me");
    let logged = LOGGED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert!(!logged.is_empty(), "the libraries' lines are read too");
    for line in said.iter().chain(&logged) {
        assert!(!line.contains(TOKEN), "{line}");
    }
}

#[test]
fn failures_are_told_apart() {
    let server = Server::start();
    let client = client(&server);
    let fails = |reply: Reply| {
        server.route("/api/issues", reply);
        let error = client.issues("for: me", "", 0).expect_err("a failure");
        server.unroute("/api/issues");
        error
    };
    let address = server.url();
    assert_eq!(
        client_with(&address, "perm:wrong").me(),
        Err(Error::TokenRefused)
    );
    assert_eq!(fails(Reply::json(403, "{}")), Error::NotAllowed);
    let none = Error::NoYouTrack {
        address: address.clone(),
    };
    assert_eq!(fails(Reply::html(404, "<html>")), none);
    assert_eq!(fails(Reply::html(200, "<html>Welcome")), none);
    assert_eq!(none.to_string(), format!("No YouTrack at {address}."));
    assert_eq!(
        fails(Reply::json(
            400,
            r#"{"error":"invalid_query","error_description":"Can't parse search query"}"#
        )),
        Error::Query("Can't parse search query".into())
    );
    assert!(matches!(
        fails(Reply::hang_up()),
        Error::Unreachable { address: at, reason } if at == address && !reason.is_empty()
    ));
    // The system's words, without its error number.
    let nobody = client_with("http://127.0.0.1:9", TOKEN).me();
    assert!(
        matches!(&nobody, Err(Error::Unreachable { reason, .. })
            if !reason.contains("os error") && !reason.starts_with("io:")),
        "{nobody:?}"
    );
    for status in [429, 500, 503] {
        assert_eq!(fails(Reply::json(status, "{}")), Error::Busy { status });
    }
    assert_eq!(
        Error::Busy { status: 503 }.to_string(),
        "YouTrack is busy or down (503)."
    );
    assert_eq!(
        client.issue("ADM-404"),
        Err(Error::NoIssue {
            id: "ADM-404".into()
        })
    );
}

#[test]
fn lists_come_page_by_page() {
    let server = Server::start();
    for n in 0..60_i64 {
        server.put(FakeIssue::new(&format!("2-{n}"), &format!("ADM-{n}"), "x").updated(n));
    }
    let mut talked_about = FakeIssue::new("2-60", "ADM-60", "x").updated(60);
    for n in 0..120 {
        talked_about = talked_about.comment(&format!("Comment {n}"), false);
    }
    server.put(talked_about);
    let client = client(&server);

    let ids = |skip: usize| -> Vec<String> {
        let rows = client.issues("for: me", "", skip).expect("the issues");
        rows.into_iter().map(|row| row.id).collect()
    };
    let (first, second) = (ids(0), ids(PAGE));
    assert_eq!(
        (first.len(), &*first[0], &*first[49]),
        (50, "ADM-60", "ADM-11")
    );
    assert_eq!(
        (second.len(), &*second[0], &*second[10]),
        (11, "ADM-10", "ADM-0")
    );

    let comments = client.issue("ADM-60").expect("the issue").comments;
    assert_eq!((comments.len(), &*comments[119].text), (120, "Comment 119"));
}

#[test]
fn linked_issues_in_one_request_moved_and_deleted_ones_found_out() {
    let server = Server::start();
    for n in 0..5 {
        server.put(FakeIssue::new(&format!("2-{n}"), &format!("ADM-{n}"), "x"));
    }
    let client = client(&server);
    let all: Vec<Asked> = (0..5)
        .map(|n| asked(&format!("2-{n}"), &format!("ADM-{n}")))
        .collect();
    client.linked(&all).expect("linked");
    assert_eq!(server.requests().len(), 1);

    server.put(FakeIssue::new("2-1", "ADM-1", "x").moved_to("WEB-9"));
    server.delete("2-2");
    let linked = client.linked(&all).expect("linked");
    assert_eq!(
        linked[1].now.as_ref().map(|row| row.id.as_str()),
        Some("WEB-9")
    );
    assert_eq!(linked[2].now, None);
    assert!(linked[4].now.is_some());
}

#[test]
fn a_file_larger_than_it_said_is_stopped() {
    let server = Server::start();
    let big = vec![0u8; usize::try_from(MAX_FILE).expect("fits") + 1];
    server.put(
        FakeIssue::new("2-1", "ADM-1", "x")
            .file_of_size("small.bin", &big, 10, false)
            .file_of_size("big.bin", b"", MAX_FILE + 1, false),
    );
    let client = client(&server);
    let files = client.issue("ADM-1").expect("issue").attachments;
    server.clear_requests();
    for file in &files {
        assert_eq!(
            client.download(file, &mut std::io::sink()),
            Err(Error::TooLarge)
        );
    }
    assert_eq!(server.requests().len(), 1, "the big one is not asked for");
}
