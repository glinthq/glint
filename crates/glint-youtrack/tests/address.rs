//! Addresses as people paste them, and links to issues.

use glint_youtrack::{Address, is_issue_id};

/// The address, and whether it is asked without encryption, which the dialog warns about.
#[test]
fn reads_what_people_paste() {
    type Row = (Option<(&'static str, bool)>, &'static [&'static str]);
    let rows: [Row; 5] = [
        (
            Some(("https://h", false)),
            &[
                "https://h",
                "https://h/",
                " https://H \n",
                "h",
                "https://h:443/",
                "https://h/issue/ADM-12",
                "https://h/issue/ADM-12/the-caret-blinks",
                "https://h/issues?q=for:%20me",
                "https://h/agiles/108-3/current?issue=ADM-12",
                "https://h/projects/ADM#people",
                "https://me:secret@h/dashboard",
            ],
        ),
        (
            Some(("https://h/youtrack", false)),
            &[
                "https://h/youtrack",
                "https://h/youtrack/",
                "https://h/youtrack/issue/ADM-12",
                "https://h/youtrack/agiles/108-3/current",
                "https://h/youtrack/api",
            ],
        ),
        (
            Some(("http://yt.local:8080", true)),
            &["http://yt.local:8080/"],
        ),
        (
            Some(("http://[::1]:8080/x", true)),
            &["http://[::1]:8080/x"],
        ),
        (
            None,
            &[
                "",
                "  ",
                "ftp://h",
                "https://",
                "two words",
                "https://h:port",
                "https://h/../x",
            ],
        ),
    ];
    for (expected, texts) in rows {
        for text in texts {
            let address = Address::parse(text);
            let read = address.map(|address| (address.to_string(), address.is_plain_http()));
            let read = read.as_ref().map(|(base, plain)| (base.as_str(), *plain));
            assert_eq!(read, expected, "{text}");
        }
    }
}

#[test]
fn links_to_issues_of_this_server() {
    let address = Address::parse("https://h/youtrack").expect("an address");
    let id = |link: &str| address.issue_of_link(link);
    assert_eq!(
        id("https://h/youtrack/issue/ADM-12").as_deref(),
        Some("ADM-12")
    );
    assert_eq!(
        id("https://h/youtrack/issue/ADM-12/title#focus=Comments-4-1").as_deref(),
        Some("ADM-12")
    );
    assert_eq!(
        id("https://h/youtrack/agiles/108-3/current?tab=x&issue=ADM-12").as_deref(),
        Some("ADM-12")
    );
    assert_eq!(id("https://h/issue/ADM-12"), None, "another base");
    assert_eq!(id("https://other/youtrack/issue/ADM-12"), None);
    assert_eq!(id("https://h/youtrack/agiles/108-3"), None);

    let text = "See https://h/youtrack/issue/ADM-12, (https://h/youtrack/issue/WEB_2-7) and \
                [it](https://h/youtrack/issue/ADM-12). Not http or https://github.com/a/b/issues/3.";
    let ids: Vec<String> = address
        .issues_in(text)
        .into_iter()
        .map(|(_, id)| id)
        .collect();
    assert_eq!(ids, ["ADM-12", "WEB_2-7"]);
}

#[test]
fn ids() {
    for id in ["ADM-12", "adm-1", "WEB_2-7", "ТЕСТ-3"] {
        assert!(is_issue_id(id), "{id}");
    }
    for text in [
        "ADM",
        "ADM-",
        "-12",
        "2-1734",
        "a b-1",
        "ADM-1x",
        "fix-the-12",
    ] {
        assert!(!is_issue_id(text), "{text}");
    }
}
