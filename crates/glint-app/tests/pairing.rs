//! Connect by Code on the Mac's side: pairing with a host adds a `kind: "link"` machine, and a host
//! of another Glint version takes no task. The host runs in the test's process on loopback; the
//! link helper is Glint's own program (`--link-exec`).
#![cfg(unix)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use glint_base::link;
use glint_link::find::{Found, Via};
use glint_link::{Host, HostConfig};
use glint_pickers::machines::{self, Refusal};
use glint_platform::process::Spawn as _;
use glint_settings::settings::MachineKind;

/// The helper every link machine of these tests runs: this crate's Glint.
pub(super) fn helper() {
    static SET: OnceLock<()> = OnceLock::new();
    SET.get_or_init(|| {
        // SAFETY: set once, before any test reads it.
        unsafe { std::env::set_var("GLINT_LINK_HELPER", env!("CARGO_BIN_EXE_Glint")) };
    });
}

pub(super) fn dir(name: &str) -> PathBuf {
    let dir = glint_platform::temp::run_dir(&format!("glint-app-pairing-{name}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("the test's folder");
    dir
}

/// A host named `name` of Glint `version` on loopback, its projects in `folder`.
fn host(name: &str, version: &str, folder: &Path) -> Host {
    host_on(name, version, folder, None)
}

/// The same, whose programs are those of `path`. Nobody uses its computer.
pub(super) fn host_on(name: &str, version: &str, folder: &Path, path: Option<&Path>) -> Host {
    let mut config = HostConfig::new(
        dir(&format!("host-{name}")),
        name,
        folder.display().to_string(),
    );
    config.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    config.port = 0;
    config.version = version.into();
    config.announce = false;
    config.path = path.map(Into::into);
    config.sensor = std::sync::Arc::new(|| (glint_platform::load::Load::default(), Some(3_600)));
    Host::start(config).expect("the host starts")
}

/// `host` as Connect by Code lists it.
pub(super) fn found(host: &Host, name: &str) -> Found {
    Found {
        name: name.into(),
        addresses: vec![SocketAddr::new(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            host.port(),
        )],
        key: Some(host.key()),
        via: Via::Local,
    }
}

#[test]
fn connect_by_code_adds_the_machine() {
    helper();
    let data = dir("adds-data");
    let folder = dir("adds-folder");
    let pc = host("Home PC", glint_link::VERSION, &folder);
    let (code, _) = pc.new_code().expect("a code");
    let hosts = [found(&pc, "Home PC")];

    // A wrong code adds nothing.
    let wrong = if code == "000000" { "111111" } else { "000000" };
    assert!(matches!(
        link::connect_by_code(&data, wrong, &hosts, &[]),
        Err(glint_link::Error::WrongCode(_))
    ));

    let connected =
        link::connect_by_code(&data, &code, &hosts, &["home-pc".into()]).expect("pairs");
    let settings = &connected.settings;
    assert_eq!(settings.kind, MachineKind::Link);
    assert_eq!(settings.id, "home-pc-2", "an id the settings do not have");
    assert_eq!(settings.name, "Home PC");
    assert_eq!(settings.key, pc.key().to_hex());
    assert_eq!(
        settings.folder,
        folder.display().to_string(),
        "the host's folder"
    );
    assert_eq!(settings.max_agents, 4);
    assert_eq!(settings.addresses, [hosts[0].addresses[0].to_string()]);
    assert_eq!(connected.platform, glint_platform::Platform::native());

    // The entry as glint.machines takes it.
    let written = link::with_entry(None, link::entry(settings));
    assert_eq!(written[0]["kind"], "link");
    assert_eq!(written[0]["key"], pc.key().to_hex());

    // The PC lists the Mac.
    let clients = pc.clients();
    assert_eq!(clients.len(), 1);
    assert_eq!(clients[0].name, link::computer_name());

    // And the machine answers through Glint's helper, as the code for a machine over `ssh` asks it.
    let machine = machines::reach(settings, Path::new(""), &data).expect("reached");
    machines::ping(&machine).expect("it answers");
    let checked = machines::check(settings, Path::new(""), &data);
    assert_eq!(checked.reached, Ok(()));
    assert_eq!(checked.other_version, None);
}

#[test]
fn no_task_on_another_version() {
    helper();
    let data = dir("versions-data");
    let folder = dir("versions-folder");
    let pc = host("Old PC", "9.9.9", &folder);
    let (code, _) = pc.new_code().expect("a code");
    let connected = link::connect_by_code(&data, &code, &[found(&pc, "Old PC")], &[])
        .expect("pairing does not need the same version");
    let settings = connected.settings;

    let checked = machines::check(&settings, Path::new(""), &data);
    assert_eq!(checked.other_version.as_deref(), Some("9.9.9"));

    // A project with an origin, as a task there needs.
    let project = dir("versions-project");
    let origin = dir("versions-origin");
    let git = |root: &Path, args: &[&str]| {
        let output = glint_platform::command("git")
            .current_dir(root)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Glint Test")
            .env("GIT_AUTHOR_EMAIL", "glint@example.invalid")
            .env("GIT_COMMITTER_NAME", "Glint Test")
            .env("GIT_COMMITTER_EMAIL", "glint@example.invalid")
            .output_alone()
            .expect("git runs");
        assert!(output.status.success(), "git {args:?}");
    };
    git(&origin, &["init", "--bare", "-q", "-b", "main"]);
    git(&project, &["init", "-q", "-b", "main"]);
    std::fs::write(project.join("README.md"), "hello\n").expect("readme");
    git(&project, &["add", "."]);
    git(&project, &["commit", "-q", "-m", "first"]);
    git(
        &project,
        &["remote", "add", "origin", &origin.display().to_string()],
    );
    git(&project, &["push", "-q", "origin", "main"]);

    let take = machines::Take {
        project,
        data,
        number: 1,
        stage: glint_tasks::Stage::InProgress,
        config: glint_tasks::Config::new("tasks", &[]),
        settings,
        ssh: PathBuf::new(),
        branch_prefix: "glint/".into(),
        setup: None,
        locale: glint_l10n::Locale::En,
    };
    assert_eq!(
        machines::take_there(&take).map(|_| ()),
        Err(Refusal::VersionsDiffer("9.9.9".into())),
        "no task is placed on a Glint of another version"
    );
    assert!(
        std::fs::read_dir(&folder)
            .expect("the folder")
            .next()
            .is_none(),
        "nothing was cloned there"
    );
}
