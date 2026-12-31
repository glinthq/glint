//! git on another machine. "The other machine" is a temporary folder that a stand-in `ssh` runs
//! each command line in with `/bin/sh`; the project's `origin` is a bare repository both sides
//! reach by its path, or, where the way git reaches it matters, through a stand-in `ssh` on that
//! machine's `PATH`.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use glint_platform::Platform;
use glint_platform::process::Spawn as _;
use glint_platform::remote::{Carrier, Machine, Shell, stand_in_log, stand_in_ssh};
use glint_project::git::merge::{self, MergeBase, MergeOutcome, Obstacle, Operation};
use glint_project::git::remote_machine::{self, Git, OriginRefused, Project, ProjectError};
use glint_project::git::remote_work::{self, Work, WorkError};
use glint_project::git::{GitOptions, Repository};

/// The project's `origin`, where the way git reaches it matters.
const SSH_URL: &str = "git@github.com:glinthq/glint.git";
/// The same repository by another URL.
const HTTPS_URL: &str = "https://github.com/glinthq/glint.git";

/// Runs git in `dir` as somebody of its own: nothing of this machine's settings is read, and the
/// machine may have no name and address for a commit or a merge.
fn git_output(dir: &Path, args: &[&str]) -> std::process::Output {
    glint_platform::command("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_COUNT", "0")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output_alone()
        .expect("git")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = git_output(dir, args);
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

/// A chat's worktree there, on `glint/fix`, made from `origin/main`; the project here as Glint
/// reads it, and where the chat started.
struct There<'a> {
    world: &'a World,
    clone: String,
    worktree: String,
    dir: PathBuf,
    project: Repository,
    base: MergeBase,
}

impl There<'_> {
    fn new(world: &World) -> There<'_> {
        let clone = world.take("work", &world.origin).expect("clone").path;
        let worktree = format!("{clone}/.glint/worktrees/fix");
        remote_machine::worktree_add(&world.git, &clone, &worktree, "glint/fix", "origin/main")
            .expect("worktree");
        let commit = git(Path::new(&worktree), &["rev-parse", "HEAD"]);
        There {
            world,
            dir: PathBuf::from(&worktree),
            clone,
            worktree,
            project: here(world),
            base: MergeBase {
                branch: Some("main".into()),
                commit: commit.trim().into(),
            },
        }
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.dir.join(name), text).expect("a file there");
    }

    fn commit(&self, message: &str) {
        git(&self.dir, &["add", "-A"]);
        git(&self.dir, &["commit", "-m", message]);
    }

    fn bring(&self) -> Work {
        remote_work::bring(
            &self.world.git,
            &self.worktree,
            &self.project,
            "c1",
            &self.base,
        )
        .expect("the work")
    }

    /// What the bar would say of the work: each file with its lines, and the commits.
    fn bar(&self, work: &Work) -> (Vec<String>, u32) {
        let preview =
            merge::preview_work(&self.project, work, &self.base, "glint/fix").expect("preview");
        let files = preview.files.iter().map(|file| {
            let (added, removed) = file.lines.unwrap_or_default();
            format!("{} +{added} -{removed}", file.path.display())
        });
        (files.collect(), preview.commits)
    }
}

fn here(world: &World) -> Repository {
    let env = [
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_AUTHOR_NAME", "t"),
        ("GIT_AUTHOR_EMAIL", "t@t"),
        ("GIT_COMMITTER_NAME", "t"),
        ("GIT_COMMITTER_EMAIL", "t@t"),
    ];
    let options = GitOptions {
        env: env
            .map(|(name, value)| (name.into(), value.into()))
            .to_vec(),
        ..GitOptions::default()
    };
    remote_work::repository(&world.here, &options).expect("the project")
}

/// What is there is read here whole, committed or not, with neither side's files, index or
/// branches touched, and a second time only what is new is sent.
#[test]
fn work_there_is_read_here() {
    let world = World::new("bring");
    let there = There::new(&world);
    let nothing = there.bring();
    assert!(!nothing.uncommitted() && nothing.obstacles.is_empty());
    assert_eq!(there.bar(&nothing), (vec![], 0));

    there.write("README.md", "one\ntwo\n");
    there.write("new file.rs", "a\nb\n");
    there.write(".gitignore", "secret\n");
    there.write("secret", "token\n");
    let work = there.bring();
    assert!(work.uncommitted());
    assert_eq!(work.branch.as_deref(), Some("glint/fix"));
    let files = [".gitignore +1 -0", "README.md +1 -0", "new file.rs +2 -0"];
    assert_eq!(there.bar(&work), (files.map(String::from).to_vec(), 0));
    // The same files are the same commit, and nothing of it shows on either side.
    assert_eq!(there.bring(), work);
    let status = git(&there.dir, &["status", "--porcelain"]);
    assert_eq!(status.lines().count(), 3, "{status}");
    assert!(git(&there.dir, &["diff", "--cached", "--name-only"]).is_empty());
    assert!(git(&world.here, &["status", "--porcelain"]).is_empty());
    assert_eq!(
        git(&world.here, &["branch", "-a", "--format=%(refname:short)"]).trim(),
        "main\norigin/main"
    );

    there.commit("the fix");
    there.write("README.md", "one\ntwo\nthree\n");
    let work = there.bring();
    assert_eq!(last_commit(&world.here, &work.head), "the fix");
    assert_eq!(there.bar(&work).1, 1);
    assert!(there.bar(&work).0.contains(&"README.md +2 -0".to_string()));
    let loss = work.loss(&there.project, &there.base).expect("loss");
    assert_eq!(loss.uncommitted, [PathBuf::from("README.md")]);
    assert_eq!((loss.unmerged_commits, loss.base.as_str()), (1, "main"));
}

/// The machine went to sleep while it was read, and git's lock stayed, or that read goes on there
/// still: the next one is as any other, and leaves nothing.
#[test]
fn a_read_that_was_cut_off_stops_no_other() {
    let world = World::new("cut-off");
    let there = There::new(&world);
    there.write("lib.rs", "one\n");
    there.bring();
    let dir = git(&there.dir, &["rev-parse", "--absolute-git-dir"]);
    let indexes = || {
        let entries = std::fs::read_dir(dir.trim()).expect("the worktree's git folder");
        entries
            .map(|entry| entry.expect("an entry").file_name())
            .filter(|name| name.to_string_lossy().starts_with("glint-index"))
            .collect::<Vec<_>>()
    };
    assert!(indexes().is_empty(), "{:?}", indexes());
    let lock = Path::new(dir.trim()).join("glint-index.lock");
    std::fs::write(&lock, "").expect("the lock");
    there.write("lib.rs", "one\ntwo\n");
    assert_eq!(there.bar(&there.bring()).0, ["lib.rs +2 -0"]);
    assert_eq!(indexes(), ["glint-index.lock"]);
}

/// `origin` moved on after this machine fetched last: the chat starts from there, and only its own
/// work is counted, also once it has merged main again.
#[test]
fn work_is_counted_from_where_it_left_the_branch() {
    let world = World::new("bring-ahead");
    let other = world.root.join("other");
    git(&world.root, &["clone", &world.origin, "other"]);
    let push = |name: &str| {
        std::fs::write(other.join(name), "theirs\n").expect("a file");
        git(&other, &["add", "-A"]);
        git(&other, &["commit", "-m", name]);
        git(&other, &["push", "origin", "HEAD:main"]);
    };
    push("before");
    let there = There::new(&world);
    there.write("mine", "mine\n");
    there.commit("mine");
    assert_eq!(there.bar(&there.bring()), (vec!["mine +1 -0".into()], 1));
    push("after");
    git(&there.dir, &["fetch", "origin"]);
    git(&there.dir, &["merge", "--no-edit", "origin/main"]);
    // The commit that merged main is the chat's too.
    assert_eq!(there.bar(&there.bring()), (vec!["mine +1 -0".into()], 2));
}

/// Conflicts there, a merge that waits there, a worktree somebody removed: each is told as it is.
#[test]
fn what_stands_in_the_way_there() {
    let world = World::new("bring-conflict");
    let there = There::new(&world);
    there.write("README.md", "ours\n");
    there.commit("ours");
    git(&there.dir, &["checkout", "-b", "side", "origin/main"]);
    there.write("README.md", "side\n");
    there.commit("side");
    git(&there.dir, &["checkout", "glint/fix"]);
    let merge = git_output(&there.dir, &["merge", "side"]);
    assert!(!merge.status.success());
    let obstacles = there.bring().obstacles;
    assert_eq!(obstacles, [Obstacle::WorktreeInProgress(Operation::Merge)]);
    let merge_head = git(&there.dir, &["rev-parse", "--git-path", "MERGE_HEAD"]);
    std::fs::remove_file(there.dir.join(merge_head.trim())).expect("MERGE_HEAD");
    let files = vec![PathBuf::from("README.md")];
    assert_eq!(
        there.bring().obstacles,
        [Obstacle::WorktreeConflicts { files }]
    );

    std::fs::remove_dir_all(&there.dir).expect("gone");
    let gone = remote_work::bring(
        &world.git,
        &there.worktree,
        &there.project,
        "c1",
        &there.base,
    );
    assert!(matches!(gone, Err(WorkError::Gone { .. })), "{gone:?}");
}

/// The chat's work is committed and pushed there, merged here by its branch's name, and then the
/// worktree and the branch there go.
#[test]
fn work_there_is_merged_here() {
    let world = World::new("bring-merge");
    let there = There::new(&world);
    there.write("fix.rs", "fixed\n");
    assert!(remote_work::commit_there(&world.git, &there.worktree, "The fix").expect("commit"));
    assert!(!remote_work::commit_there(&world.git, &there.worktree, "Again").expect("nothing"));
    let pushed = remote_work::push_there(&world.git, &there.worktree, "glint/fix").expect("push");
    let work = there.bring();
    assert_eq!(pushed, work.head);
    remote_work::note_pushed(&there.project, "glint/fix", &pushed).expect("noted");
    assert_eq!(last_commit(&world.here, "origin/glint/fix"), "The fix");
    let merged = merge::merge_brought(&there.project, &work, "main", "glint/fix").expect("merge");
    assert!(matches!(merged, MergeOutcome::Merged { .. }), "{merged:?}");
    assert_eq!(last_commit(&world.here, "main"), "Merge branch 'glint/fix'");
    assert!(world.here.join("fix.rs").exists());
    // All of it is in main now: nothing is left to count, or to lose.
    let work = there.bring();
    assert_eq!(there.bar(&work), (vec![], 0));
    assert!(
        work.loss(&there.project, &there.base)
            .expect("loss")
            .is_nothing()
    );

    let branch = "glint/fix";
    let remove = || {
        remote_work::remove_there(
            &world.git,
            &there.clone,
            &there.worktree,
            branch,
            true,
            false,
        )
    };
    remove().expect("removed");
    assert!(!there.dir.exists());
    assert!(!git(Path::new(&there.clone), &["branch"]).contains(branch));
    remote_work::forget(&there.project, "c1").expect("forgotten");
    assert!(git(&world.here, &["for-each-ref", remote_work::REFS]).is_empty());
}

/// Both sides changed one file, and main's change was never pushed: the machine is given it, and
/// once the agent has merged it there, the work merges here.
#[test]
fn a_conflict_is_resolved_there() {
    let world = World::new("bring-resolve");
    let there = There::new(&world);
    let merge_here = |work: &Work| {
        merge::merge_brought(&there.project, work, "main", "glint/fix").expect("a merge")
    };
    let send = |work: &Work| {
        remote_work::send_base(&world.git, &there.worktree, &there.project, "main", work)
            .expect("the base there")
    };
    there.write("README.md", "theirs\n");
    there.commit("theirs");
    let work = there.bring();
    // Nothing is new here: there is nothing to send.
    assert_eq!(send(&work), there.base.commit);

    std::fs::write(world.here.join("README.md"), "ours\n").expect("a file here");
    git(&world.here, &["commit", "-am", "ours"]);
    let files = vec![PathBuf::from("README.md")];
    assert_eq!(merge_here(&work), MergeOutcome::Conflicts { files });
    let base = send(&work);
    assert_eq!(last_commit(&there.dir, &base), "ours");
    git(&there.dir, &["merge", "--no-edit", "-X", "ours", &base]);
    let merged = merge_here(&there.bring());
    assert!(matches!(merged, MergeOutcome::Merged { .. }), "{merged:?}");
    let text = std::fs::read_to_string(world.here.join("README.md")).expect("the file here");
    assert_eq!(text, "theirs\n");
}
