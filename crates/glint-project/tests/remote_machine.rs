//! git on another machine. "The other machine" is a temporary folder that a stand-in `ssh` runs
//! each command line in with `/bin/sh`; the project's `origin` is a bare repository both sides
//! reach by its path, or, where the way git reaches it matters, through a stand-in `ssh` on that
//! machine's `PATH`.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use glint_platform::Platform;
use glint_platform::process::Spawn as _;
use glint_platform::remote::{Carrier, Machine, Shell, stand_in_log, stand_in_ssh};
use glint_project::git::remote_machine::{self, Git, OriginRefused, Project, ProjectError};

/// The project's `origin`, where the way git reaches it matters.
const SSH_URL: &str = "git@github.com:glinthq/glint.git";
/// The same repository by another URL.
const HTTPS_URL: &str = "https://github.com/glinthq/glint.git";

fn git(dir: &Path, args: &[&str]) -> String {
    let output = glint_platform::command("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_COUNT", "0")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output_alone()
        .expect("git");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {said}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The subject of the last commit of `rev` in `dir`.
fn last_commit(dir: &Path, rev: &str) -> String {
    git(dir, &["log", "-1", "--format=%s", rev]).trim().into()
}

fn write_program(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::write(path, script).expect("program");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

/// The project here with one commit, its `origin`, and a machine that has nothing of it yet.
struct World {
    root: PathBuf,
    machine: PathBuf,
    origin: String,
    here: PathBuf,
    git: Git,
}

impl World {
    fn new(name: &str) -> World {
        let root = glint_platform::temp::run_dir("glint-project-remote-machine").join(name);
        std::fs::remove_dir_all(&root).ok();
        let machine = root.join("pc");
        let here = root.join("here");
        std::fs::create_dir_all(&here).expect("here");
        let origin = root.join("glint.git").display().to_string();
        git(&root, &["init", "--bare", "-b", "main", "glint.git"]);
        git(&here, &["init", "-b", "main"]);
        std::fs::write(here.join("README.md"), "one\n").expect("file");
        git(&here, &["add", "."]);
        git(&here, &["commit", "-m", "one"]);
        git(&here, &["remote", "add", "origin", &origin]);
        git(&here, &["push", "origin", "main"]);
        let ssh = stand_in_ssh(&root.join("bin"), &machine).expect("stand-in ssh");
        let mut there = Git::new(Machine {
            ssh,
            target: "pc".into(),
            platform: Platform::Linux,
            shell: Shell::Posix,
            carrier: Carrier::Ssh,
        });
        there.program = root.join("bin/git-there").display().to_string();
        let world = World {
            root,
            machine,
            origin,
            here,
            git: there,
        };
        world.git_there("");
        world.git_config("");
        world
    }

    /// The project taken to `folder` there by `url`.
    fn take(&self, folder: &str, url: &str) -> Result<Project, ProjectError> {
        remote_machine::clone_or_fetch(&self.git, folder, url)
    }

    /// Gives the machine a git whose home is the machine's folder, with `env` (`NAME='value' …`)
    /// in its environment. The settings of the computer the tests run on are not read: one that
    /// turns `git@github.com:` into https would send a test to the network.
    fn git_there(&self, env: &str) {
        let home = self.machine.display();
        let script = format!(
            "#!/bin/sh\nunset GIT_CONFIG_COUNT GIT_CONFIG_PARAMETERS\n\
             GIT_CONFIG_NOSYSTEM=1 HOME='{home}' GIT_CONFIG_GLOBAL='{home}/.gitconfig' {env} exec git \"$@\"\n",
        );
        write_program(Path::new(&self.git.program), &script);
    }

    /// Makes `more` the machine's own git settings, beside who commits there.
    fn git_config(&self, more: &str) {
        let who = "[user]\n\tname = pc\n\temail = pc@pc\n[commit]\n\tgpgsign = false\n";
        let file = self.machine.join(".gitconfig");
        std::fs::write(file, format!("{who}{more}")).expect("config");
    }

    /// Puts a stand-in `ssh` on the machine's `PATH`, and one of the person's own, `own-ssh`. They
    /// reach this world's `origin` whatever host and repository they are asked for, note their
    /// arguments (not git's own question, `-G`), and refuse the key while `.deny` is there. They
    /// have not seen the host until they are told to take a new key, as `ssh` with nobody to ask;
    /// while `.strict` is there, they say what `StrictHostKeyChecking yes` makes `ssh` say. `env`
    /// is what else git there has in its environment.
    fn ssh_there(&self, env: &str) {
        let bin = self.root.join("bin-there");
        std::fs::create_dir_all(&bin).expect("bin there");
        let (root, origin) = (self.root.display(), &self.origin);
        for name in ["ssh", "own-ssh"] {
            let script = format!(
                r#"#!/bin/sh
for last in "$@"; do [ "$last" = -G ] && exit 0; done
echo "{name} $*" >> '{root}/ssh-calls'
case "$*" in *StrictHostKeyChecking=accept-new*) touch '{root}/.seen' ;; esac
if [ ! -e '{root}/.seen' ]; then
  [ -e '{root}/.strict' ] &&
    echo 'No ED25519 host key is known for github.com and you have requested strict checking.' >&2
  echo 'Host key verification failed.' >&2; exit 255
fi
if [ -e '{root}/.deny' ]; then
  echo 'git@github.com: Permission denied (publickey).' >&2; exit 255
fi
case "$last" in
  git-upload-pack*) exec git upload-pack '{origin}' ;;
  git-receive-pack*) exec git receive-pack '{origin}' ;;
esac
exit 1
"#
            );
            write_program(&bin.join(name), &script);
        }
        self.git_there(&format!("PATH='{}':\"$PATH\" {env}", bin.display()));
    }

    /// Turns `.seen`, `.strict` or `.deny` of [`World::ssh_there`] on or off.
    fn ssh_is(&self, what: &str, on: bool) {
        let file = self.root.join(what);
        match on {
            true => std::fs::write(file, "").expect(what),
            false => std::fs::remove_file(file).expect(what),
        }
    }

    /// What the stand-in `ssh` on the machine was started with since this was last asked.
    fn ssh_calls(&self) -> Vec<String> {
        let file = self.root.join("ssh-calls");
        let calls = std::fs::read_to_string(&file).unwrap_or_default();
        std::fs::write(file, "").expect("calls");
        calls.lines().map(str::to_string).collect()
    }

    /// Makes `folder` on the machine a repository with this `origin`, if any.
    fn repository(&self, folder: &str, origin: Option<&str>) -> PathBuf {
        let path = self.machine.join(folder);
        std::fs::create_dir_all(&path).expect("folder there");
        git(&path, &["init", "-b", "main"]);
        if let Some(origin) = origin {
            git(&path, &["remote", "add", "origin", origin]);
        }
        path
    }

    /// Whether a clone was started on the machine.
    fn cloned(&self) -> bool {
        let log = stand_in_log(&self.machine);
        log.iter().any(|line| line.contains(" clone "))
    }
}

impl Drop for World {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

/// The names in `folder`, sorted.
fn names(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).expect("folder").flatten();
    let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
    let mut names: Vec<String> = names.collect();
    names.sort();
    names
}

#[test]
fn clone_or_fetch() {
    let world = World::new("clone");
    let (here, there) = (&world.here, world.machine.join("glint-work/glint"));
    let project = world.take("glint-work", &world.origin).expect("clone");
    assert!(project.cloned, "a missing project is cloned");
    assert_eq!(Path::new(&project.path), there, "a full path there");
    assert!(there.join("README.md").exists());

    // A new commit on origin reaches the project there with the next take: it is fetched.
    std::fs::write(here.join("README.md"), "two\n").expect("file");
    git(here, &["commit", "-am", "two"]);
    git(here, &["push", "origin", "main"]);
    let project = world.take("glint-work", &world.origin).expect("fetch");
    assert!(!project.cloned, "an existing project is fetched");
    assert_eq!(last_commit(&there, "origin/main"), "two");

    // A worktree there on the task's branch, a file committed there, the branch pushed.
    let (git_there, branch) = (&world.git, "glint/065-x");
    let worktree = "glint-work/glint/.glint/worktrees/065-x";
    let tree = world.machine.join(worktree);
    let add = || {
        remote_machine::worktree_add(git_there, &project.path, worktree, branch, "origin/main")
            .expect("worktree")
    };
    add();
    assert_eq!(last_commit(&tree, branch), "two");
    let task = format!("{worktree}/tasks/065-x/task.md");
    let machine = &git_there.machine;
    machine.write_file(&task, b"stage: plan\n").expect("write");
    // What the person has staged there is not of this commit.
    std::fs::write(tree.join("theirs.md"), "staged\n").expect("file");
    git(&tree, &["add", "theirs.md"]);
    let paths = ["tasks/065-x/task.md".to_string()];
    for message in ["Work: 065 to plan", "nothing to commit"] {
        remote_machine::commit_paths(git_there, worktree, message, &paths).expect(message);
        assert_eq!(last_commit(&tree, branch), "Work: 065 to plan");
        let status = remote_machine::status(git_there, worktree).expect("status");
        assert_eq!(status, ["A  theirs.md"]);
    }
    remote_machine::push(git_there, worktree, branch).expect("push");
    git(here, &["fetch", "origin"]);
    let pushed = last_commit(here, "origin/glint/065-x");
    assert_eq!(pushed, "Work: 065 to plan");
    // Taken again, the worktree on its branch is kept, and one with changes goes only by force.
    add();
    let remove = |force| remote_machine::worktree_remove(git_there, &project.path, worktree, force);
    remove(false).expect_err("it has changes");
    assert!(tree.join("theirs.md").exists());
    remove(true).expect("remove");
    assert!(!tree.exists());
    // The branch has stayed.
    add();
    assert_eq!(last_commit(&tree, "HEAD"), "Work: 065 to plan");
}

/// The folder that is chosen may be a checkout of the project itself, by another URL of the same
/// repository, or by one that the machine's git turns into another.
#[test]
fn the_chosen_folder_is_the_project() {
    let world = World::new("chosen");
    world.ssh_there("");
    let origin = world.origin.as_str();
    world.git_config(&format!("[url \"{origin}\"]\n\tinsteadOf = {HTTPS_URL}\n"));
    for (folder, its_origin, url) in [
        ("by-path", origin, origin),
        ("by-ssh", SSH_URL, "https://github.com/glinthq/glint"),
        ("rewritten", HTTPS_URL, HTTPS_URL),
        ("rewritten-to", HTTPS_URL, origin),
    ] {
        let chosen = world.repository(folder, Some(its_origin));
        let project = world.take(folder, url).expect(folder);
        assert_eq!(Path::new(&project.path), chosen);
        assert!(!project.cloned, "{folder}");
        assert_eq!(names(&chosen), [".git"], "nothing is cloned into it");
        let fetched = last_commit(&chosen, "origin/main");
        assert_eq!(fetched, "one", "{folder} is fetched");
    }
}

#[test]
fn another_repository_is_refused() {
    let world = World::new("another");
    for (folder, place, origin, found) in [
        (
            "notes",
            "notes",
            Some("https://anna:secret@github.com/anna/notes.git"),
            "a checkout of github.com/anna/notes, not",
        ),
        (
            "started",
            "started",
            None,
            "a git repository with no origin, not a checkout of",
        ),
        // `F/name` that is another repository: a fork, or one that only has the same name.
        (
            "work",
            "work/glint",
            Some("git@github.com:anna/glint.git"),
            "a checkout of github.com/anna/glint, not",
        ),
    ] {
        let there = world.repository(place, origin);
        let refused = world.take(folder, SSH_URL).expect_err(folder).to_string();
        let expected = format!(
            "{} is {found} github.com/glinthq/glint. On the computer that sends the task, change \
             this machine's \"folder\" in glint.machines (settings.json) to another folder, or to \
             a checkout of github.com/glinthq/glint.",
            there.display()
        );
        assert_eq!(refused, expected);
        assert_eq!(names(&there), [".git"]);
    }
    assert!(!world.cloned());
}

#[test]
fn a_repository_around_the_projects_is_no_obstacle() {
    let world = World::new("around");
    let url = world.origin.as_str();
    // The chosen folder is a repository of something else, with the project's checkout in it.
    world.repository("all", Some("git@github.com:anna/all.git"));
    let inner = world.repository("all/glint", Some(url));
    let project = world.take("all", url).expect("fetch");
    assert_eq!((Path::new(&project.path), project.cloned), (&*inner, false));
    // A folder inside a checkout is a plain folder.
    let empty = world.machine.join("all/projects/glint");
    std::fs::create_dir_all(&empty).expect("folder");
    let project = world.take("all/projects", url).expect("clone");
    assert_eq!((Path::new(&project.path), project.cloned), (&*empty, true));

    // Dotfiles kept in a repository in the home folder, which a PC paired by code sends as a full
    // path.
    world.repository(".", Some("git@github.com:anna/dotfiles.git"));
    let home = world.machine.display().to_string();
    for folder in ["", "~", "~/", &home, &format!("{home}/")] {
        let project = world.take(folder, url).expect(folder);
        assert!(project.cloned, "{folder:?}");
        let there = world.machine.join("glint");
        assert!(there.join("README.md").exists(), "{folder:?}");
        std::fs::remove_dir_all(there).expect("remove");
    }
}

/// The clone, and later a fetch and a push that meet a new host. Where the person has
/// `StrictHostKeyChecking yes`, or the key has changed, that stays.
#[test]
fn a_new_host_key_is_taken_unless_checks_are_strict() {
    let world = World::new("host-key");
    world.ssh_there("");
    let project = world.take("work", SSH_URL).expect("clone");
    assert!(project.cloned);
    let there = Path::new(&project.path);
    world.ssh_is(".seen", false);
    world.take("work", SSH_URL).expect("fetch");
    git(there, &["branch", "glint/065-x"]);
    world.ssh_is(".seen", false);
    remote_machine::push(&world.git, &project.path, "glint/065-x").expect("push");
    // A push that goes to another URL than the fetch meets that URL's host.
    let https = "https://github.invalid/glint.git";
    git(there, &["remote", "set-url", "origin", https]);
    git(there, &["remote", "set-url", "--push", "origin", SSH_URL]);
    git(there, &["branch", "glint/066-y"]);
    world.ssh_is(".seen", false);
    remote_machine::push(&world.git, &project.path, "glint/066-y").expect("push elsewhere");
    git(there, &["remote", "set-url", "origin", SSH_URL]);
    // A host that was seen is not asked twice.
    world.ssh_calls();
    world.take("work", SSH_URL).expect("fetch");
    assert_eq!(world.ssh_calls().len(), 1);
    // It is for Glint's own commands: the checkout keeps no such setting.
    let config = std::fs::read_to_string(there.join(".git/config")).expect("config");
    assert!(!config.contains("sshCommand"), "{config}");

    world.ssh_is(".seen", false);
    world.ssh_is(".strict", true);
    let said = world.take("work", SSH_URL).expect_err("not a known host");
    assert!(said.to_string().contains("strict checking"), "{said}");
    let calls = world.ssh_calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(!world.root.join(".seen").exists());
}

/// In git's settings, for one folder only (as two accounts are often set up), and in the
/// environment.
#[test]
fn an_own_ssh_command_is_kept() {
    let world = World::new("own-ssh");
    let own = "[core]\n\tsshCommand = own-ssh -4\n";
    std::fs::write(world.machine.join("work.gitconfig"), own).expect("config");
    let for_work = "[includeIf \"gitdir:~/work/\"]\n\tpath = work.gitconfig\n";
    // What a command is started with goes before what the machine has.
    let in_env = "GIT_SSH_COMMAND=\"${GIT_SSH_COMMAND:-own-ssh -4}\"";
    for (config, env) in [
        (own, ""),
        (for_work, ""),
        ("", in_env),
        ("", "GIT_SSH='own-ssh'"),
    ] {
        world.git_config(config);
        world.ssh_there(env);
        // The host is known: everything goes through the person's own command.
        world.ssh_is(".seen", true);
        world.ssh_calls();
        let project = world.take("work", SSH_URL).expect("clone");
        assert!(project.cloned, "{config}{env}");
        world.take("work", SSH_URL).expect("fetch");
        git(Path::new(&project.path), &["branch", "glint/065-x"]);
        remote_machine::push(&world.git, &project.path, "glint/065-x").expect("push");
        let calls = world.ssh_calls();
        assert_eq!(calls.len(), 3, "{calls:?}");
        for call in &calls {
            assert!(call.starts_with("own-ssh "), "{config}{env}: {call}");
            assert!(!call.contains("StrictHostKeyChecking"), "{call}");
        }

        // A host never seen is met first, and then it is the person's own command again.
        world.ssh_is(".seen", false);
        world.take("work", SSH_URL).expect("a new host");
        let calls = world.ssh_calls();
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert!(calls[0].starts_with("own-ssh "), "{calls:?}");
        assert!(calls[1].contains("accept-new"), "{calls:?}");
        assert!(calls[2].starts_with("own-ssh "), "{calls:?}");
        std::fs::remove_dir_all(&project.path).expect("remove");
    }
}

#[test]
fn a_refused_key_says_what_to_do() {
    let world = World::new("refused-key");
    world.ssh_there("");
    world.ssh_is(".deny", true);
    let there = world.repository("there/glint", Some(SSH_URL));
    let work = world.machine.join("work");
    let clone = format!("git clone -- {SSH_URL} {}/glint", work.display());
    for (folder, place, command, project) in [
        ("work", &work, clone.as_str(), "the project".to_string()),
        // For a checkout that is there, it is its own origin that needs another URL.
        (
            "there",
            &there,
            "git fetch --prune origin",
            format!("the checkout in {}", there.display()),
        ),
    ] {
        let error = world.take(folder, SSH_URL).expect_err(folder);
        let said = error.to_string();
        let advice = format!(
            "github.com denied the SSH key of the computer the task runs on. Make one there with \
             ssh-keygen -t ed25519 and add it at https://github.com/settings/ssh/new, or give \
             {project} an https origin.\n"
        );
        assert!(said.starts_with(&advice), "{said}");
        let gits = "git@github.com: Permission denied (publickey).";
        assert!(said.contains(gits), "git's own words are kept: {said}");
        let ProjectError::Git {
            folder: in_folder,
            command: ran,
            source: glint_platform::remote::Error::Failed { code, .. },
        } = error
        else {
            panic!("{error:?}");
        };
        assert_eq!((Path::new(&in_folder), &*ran), (&**place, command));
        assert_eq!(code, Some(128));
    }
}

/// The machine is asked whether its own git reads the project's `origin`: a refused key and a
/// missing sign-in are told apart, nothing is made there, and a password in the URL stays here.
#[test]
fn the_origin_is_asked_for_there() {
    let world = World::new("can-read");
    world.ssh_there("");
    let asked = |url: &str| remote_machine::can_read_origin(&world.git, url);
    assert_eq!(asked(&world.origin), Ok(()));
    assert_eq!(asked(SSH_URL), Ok(()), "a host it had not seen");
    world.ssh_is(".deny", true);
    let host = "github.com".to_owned();
    let refused = asked(SSH_URL).expect_err("no key");
    assert_eq!(
        refused.to_string(),
        "github.com did not accept the SSH key of the machine."
    );
    assert_eq!(refused, OriginRefused::Key { host });
    let gone = world.root.join("gone.git").display().to_string();
    assert!(
        matches!(asked(&gone), Err(OriginRefused::Said(why)) if why.contains("repository")),
        "git's last line"
    );

    // A server that wants a name and a password, as GitHub does for a private repository.
    let server = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = server.local_addr().expect("its address");
    std::thread::spawn(move || {
        use std::io::{Read as _, Write as _};
        for mut stream in server.incoming().flatten() {
            let mut request = [0; 4096];
            if stream.read(&mut request).is_ok() {
                let no = "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"git\"\r\n\
                          Content-Length: 0\r\nConnection: close\r\n\r\n";
                stream.write_all(no.as_bytes()).ok();
            }
        }
    });
    let url = format!("http://me:not-for-there@{address}/glint.git");
    let host = "127.0.0.1".to_owned();
    assert_eq!(asked(&url), Err(OriginRefused::SignIn { host }));
    let ran = stand_in_log(&world.machine);
    assert!(ran.iter().any(|line| line.contains(&address.to_string())));
    assert!(
        !ran.iter().any(|line| line.contains("not-for-there")),
        "{ran:?}"
    );
    assert!(!world.cloned());
}

/// A broken setting, and a checkout or a worktree of another account.
#[test]
fn a_checkout_git_cannot_read_is_an_error() {
    let world = World::new("unreadable");
    let url = world.origin.as_str();
    let broken = world.repository("broken", Some(url));
    std::fs::write(broken.join(".git/config"), "[core\n").expect("config");
    world.take("broken", url).expect_err("a broken checkout");

    let theirs = world.repository("theirs", Some(url));
    let tree = world.machine.join("tree").display().to_string();
    git(&world.here, &["worktree", "add", &tree, "-b", "tree"]);
    world.git_there("GIT_TEST_ASSUME_DIFFERENT_OWNER=1");
    for folder in ["theirs", "tree"] {
        let said = world.take(folder, url).expect_err("not ours to read");
        assert!(said.to_string().contains("safe.directory"), "{said}");
    }
    assert!(!world.cloned());
    assert_eq!(names(&theirs), [".git"]);

    // A folder inside it is a plain folder: git clones there. (Here the origin is the other
    // account's too, so the clone itself does not go through.)
    std::fs::create_dir_all(theirs.join("projects")).expect("folder");
    world.take("theirs/projects", url).ok();
    assert!(world.cloned());
}
