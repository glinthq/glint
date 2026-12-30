//! Which remotes are on github.com, and which repository they name.

use glint_github::{Repo, choose_remote, repo_from_url};

fn repo(owner: &str, name: &str) -> Option<Repo> {
    Some(Repo {
        owner: owner.into(),
        name: name.into(),
    })
}

#[test]
fn reads_github_remotes() {
    // The three forms git writes for github.com, with and without `.git`.
    assert_eq!(
        repo_from_url("https://github.com/glinthq/glint.git"),
        repo("glinthq", "glint")
    );
    assert_eq!(
        repo_from_url("https://github.com/glinthq/glint"),
        repo("glinthq", "glint")
    );
    assert_eq!(
        repo_from_url("https://github.com/glinthq/glint/"),
        repo("glinthq", "glint")
    );
    assert_eq!(
        repo_from_url("git@github.com:glinthq/glint.git"),
        repo("glinthq", "glint")
    );
    assert_eq!(
        repo_from_url("git@github.com:glinthq/glint"),
        repo("glinthq", "glint")
    );
    assert_eq!(
        repo_from_url("ssh://git@github.com/glinthq/glint.git"),
        repo("glinthq", "glint")
    );
    assert_eq!(
        repo_from_url("ssh://git@github.com/glinthq/glint"),
        repo("glinthq", "glint")
    );
    // Hosts are not case-sensitive; owners and names keep their case.
    assert_eq!(
        repo_from_url("https://GitHub.com/GlintHQ/Glint.git"),
        repo("GlintHQ", "Glint")
    );
    // Dots and dashes are allowed in a repository's name.
    assert_eq!(
        repo_from_url("https://github.com/glinthq/glint.dev.git"),
        repo("glinthq", "glint.dev")
    );

    // User info is dropped: neither the user nor the secret is kept anywhere.
    let with_secret = repo_from_url("https://user:s3cr3t@github.com/glinthq/glint.git");
    assert_eq!(with_secret, repo("glinthq", "glint"));
    let shown = format!(
        "{:?} {}",
        with_secret,
        with_secret
            .clone()
            .map(|r| r.to_string())
            .unwrap_or_default()
    );
    assert!(
        !shown.contains("s3cr3t") && !shown.contains("user"),
        "{shown}"
    );
    assert_eq!(
        repo_from_url("https://x-access-token:ghp_abc@github.com/glinthq/glint"),
        repo("glinthq", "glint")
    );

    // Any other host is not GitHub, nor is a URL that names no repository.
    for other in [
        "https://gitlab.com/glinthq/glint.git",
        "git@gitlab.com:glinthq/glint.git",
        "https://github.example.com/glinthq/glint.git",
        "https://glinthq.ghe.com/glinthq/glint.git",
        "https://notgithub.com/glinthq/glint.git",
        "https://github.com.evil.example/glinthq/glint.git",
        "https://github.com/glinthq",
        "https://github.com/glinthq/glint/tree/main",
        "https://github.com/",
        "git@github.com:",
        "/Users/me/glint",
        "../glint",
        "file:///Users/me/glint",
        "",
    ] {
        assert_eq!(repo_from_url(other), None, "{other}");
    }

    assert_eq!(
        repo("glinthq", "glint").map(|r| r.to_string()),
        Some("glinthq/glint".to_string())
    );
}

#[test]
fn chooses_the_named_remote_else_the_first_on_github() {
    let remotes = vec![
        ("upstream".to_string(), "git@gitlab.com:a/b.git".to_string()),
        (
            "fork".to_string(),
            "https://github.com/me/glint.git".to_string(),
        ),
        (
            "origin".to_string(),
            "https://github.com/glinthq/glint.git".to_string(),
        ),
    ];
    // The named remote wins when it is on GitHub.
    assert_eq!(
        choose_remote(&remotes, "origin"),
        Some((
            "origin".to_string(),
            Repo {
                owner: "glinthq".into(),
                name: "glint".into()
            }
        ))
    );
    // A name that is missing, or not on GitHub, falls back to the first remote on GitHub.
    assert_eq!(
        choose_remote(&remotes, "nope"),
        Some((
            "fork".to_string(),
            Repo {
                owner: "me".into(),
                name: "glint".into()
            }
        ))
    );
    assert_eq!(
        choose_remote(&remotes, "upstream"),
        Some((
            "fork".to_string(),
            Repo {
                owner: "me".into(),
                name: "glint".into()
            }
        ))
    );
    assert_eq!(choose_remote(&remotes[..1], "origin"), None);
    assert_eq!(choose_remote(&[], "origin"), None);
}
