//! Skills for every agent: a message that calls `/name` goes with the text of the skill `name` when
//! the agent does not know that command itself.
//!
//! A skill is a folder with a `SKILL.md`: a YAML header (name, description, arguments) and
//! what the agent is to do. Claude Code reads the project's `.claude/skills`, Codex
//! `.agents/skills`, and an agent may read none, so Glint reads them all and sends the text:
//! one rule for every agent. Nothing in a skill is run here: what its `` !`command` `` lines
//! ask for, the agent runs under its own permissions.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use yaml_serde::Value;

/// Where a folder keeps its skills; the first of a name wins.
const FOLDERS: [&str; 4] = [
    ".claude/skills",
    ".agents/skills",
    ".codex/skills",
    ".cursor/skills",
];

/// The largest `SKILL.md` read: more would fill an agent's window.
const LARGEST: u64 = 256 * 1024;

/// A skill, read whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    /// What follows the slash: the header's `name`, else the folder's.
    pub name: String,
    /// The folder's own name, which calls the skill too.
    folder_name: String,
    /// What it does, on one line.
    pub description: String,
    /// What it takes, as the header writes it ("<spec number or path>").
    pub argument_hint: String,
    /// The names of its arguments (`$issue`), in their order.
    arguments: Vec<String>,
    /// Its folder as the agent is told of it: from the chat's folder, or whole at home.
    folder: String,
    /// It is in a `.claude/skills`, which Claude Code reads by itself.
    pub claudes: bool,
    /// The person may call it (`user-invocable`). One they may not is read all the same: it
    /// hides a farther one of its name.
    callable: bool,
    /// Its text, without the header.
    body: String,
}

/// The skills a chat in `folder` can call, the nearest first, each name once. `home`: the
/// person's home folder. `trusted`: the person trusts `folder`; else only the home folder's
/// are read. Reads files: not on the UI thread.
pub fn read(folder: &Path, home: Option<&Path>, trusted: bool) -> Vec<Skill> {
    let mut skills: Vec<Skill> = Vec::new();
    let mut add = |root: &Path, told: &dyn Fn(&str, &str) -> String| {
        for kind in FOLDERS {
            for skill in in_folder(root, kind, told) {
                if !skills.iter().any(|known| known.name == skill.name) {
                    skills.push(skill);
                }
            }
        }
    };
    if trusted {
        // Up to the repository's root; outside a repository, the chat's folder alone.
        let depth = folder
            .ancestors()
            .position(|above| above.join(".git").exists())
            .unwrap_or(0);
        for (up, root) in folder.ancestors().take(depth + 1).enumerate() {
            add(root, &|kind, name| {
                format!("{}{kind}/{name}", "../".repeat(up))
            });
        }
    }
    if let Some(home) = home {
        add(home, &|kind, name| {
            // From its parts: Windows would keep the `/` of `kind` among its own separators.
            let at: PathBuf = home.join(kind).join(name).components().collect();
            at.display().to_string()
        });
    }
    skills.retain(|skill| skill.callable);
    skills
}

/// The person's home folder, once the app said it.
static HOME: OnceLock<PathBuf> = OnceLock::new();

/// Has [`read_for`] read the skills of the home folder `home` too. Only the first call counts.
/// Without one (tests, screenshots) none are: what the person keeps there would show.
pub fn use_home(home: PathBuf) {
    HOME.set(home).ok();
}

/// [`read`] for a chat in `folder`, with the app's home folder and its trust rule.
pub fn read_for(folder: &Path) -> Vec<Skill> {
    let trusted = crate::program_path::trusted(folder);
    read(folder, HOME.get().map(PathBuf::as_path), trusted)
}

/// The skills in `root`'s folder `kind`, by name.
fn in_folder(root: &Path, kind: &str, told: &dyn Fn(&str, &str) -> String) -> Vec<Skill> {
    let Ok(entries) = std::fs::read_dir(root.join(kind)) else {
        // Most folders have none.
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    folders.sort();
    folders
        .into_iter()
        .filter_map(|path| {
            let folder_name = path.file_name()?.to_str()?.to_owned();
            let text = read_file(&path.join("SKILL.md"))?;
            let told = told(kind, &folder_name);
            parse(&text, folder_name, told, kind == FOLDERS[0])
        })
        .collect()
}

/// A `SKILL.md`'s text; `None`: there is none, or it is left out, which the log says.
fn read_file(file: &Path) -> Option<String> {
    let about = std::fs::metadata(file).ok()?;
    // A pipe would never end.
    if !about.is_file() || about.len() > LARGEST {
        log::warn!(
            "skills: {} is left out: not a file, or over {LARGEST} bytes",
            file.display()
        );
        return None;
    }
    match std::fs::read_to_string(file) {
        Ok(text) => Some(text),
        Err(error) => {
            log::warn!("skills: {} is left out: {error}", file.display());
            None
        }
    }
}

/// The skill `text` is; `None`: it has no name a slash can call.
fn parse(text: &str, folder_name: String, folder: String, claudes: bool) -> Option<Skill> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let (header, body) = split(&text);
    let header = Header::read(header);
    let name = Some(header.text("name"))
        .filter(|name| is_name(name))
        .unwrap_or_else(|| folder_name.clone());
    if !is_name(&name) {
        return None;
    }
    let description = header.text("description");
    Some(Skill {
        name,
        folder_name,
        description: description.split_whitespace().collect::<Vec<_>>().join(" "),
        argument_hint: header.text("argument-hint"),
        arguments: header.list("arguments"),
        folder,
        claudes,
        callable: header.text("user-invocable") != "false",
        body: body.trim().to_owned(),
    })
}

/// A `SKILL.md`'s header (empty: none) and the rest.
fn split(text: &str) -> (&str, &str) {
    let Some(rest) = text.strip_prefix("---\n") else {
        return ("", text);
    };
    if let Some(body) = rest.strip_prefix("---\n") {
        return ("", body);
    }
    match rest.split_once("\n---\n") {
        Some(parts) => parts,
        None => match rest.strip_suffix("\n---") {
            Some(header) => (header, ""),
            None => ("", text),
        },
    }
}

/// A header's fields.
struct Header(Vec<(String, Value)>);

impl Header {
    /// Reads `text` as YAML, or line by line where it is not valid: a description with ": "
    /// in it is common, and agents take it.
    fn read(text: &str) -> Self {
        if let Ok(Value::Mapping(fields)) = yaml_serde::from_str::<Value>(text) {
            return Self(
                fields
                    .into_iter()
                    .filter_map(|(key, value)| Some((key.as_str()?.to_owned(), value)))
                    .collect(),
            );
        }
        let fields = text
            .lines()
            .filter(|line| !line.starts_with([' ', '\t', '#']))
            .filter_map(|line| line.split_once(':'))
            .map(|(key, value)| {
                let value = value.trim().trim_matches(['"', '\'']);
                (key.trim().to_owned(), Value::String(value.to_owned()))
            })
            .collect();
        Self(fields)
    }

    fn field(&self, name: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }

    /// The field as one text; empty: none.
    fn text(&self, name: &str) -> String {
        match self.field(name) {
            Some(Value::String(text)) => text.trim().to_owned(),
            Some(Value::Bool(value)) => value.to_string(),
            Some(Value::Number(value)) => value.to_string(),
            // `[issue]` unquoted is a list to YAML, and a hint to the person.
            Some(Value::Sequence(_)) => format!("[{}]", self.list(name).join(", ")),
            _ => String::new(),
        }
    }

    /// The field as a list, written as one or as words with spaces between.
    fn list(&self, name: &str) -> Vec<String> {
        match self.field(name) {
            Some(Value::Sequence(items)) => items
                .iter()
                .filter_map(|item| match item {
                    Value::String(text) => Some(text.clone()),
                    Value::Number(value) => Some(value.to_string()),
                    _ => None,
                })
                .collect(),
            Some(Value::String(text)) => text.split_whitespace().map(str::to_owned).collect(),
            _ => Vec::new(),
        }
    }
}

/// Whether `name` can follow a slash: letters, digits, `-`, `_`, `.` and `:`. A path is none.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
}

/// The command `text` calls and what follows it; `None`: it calls none.
pub fn called(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix('/')?;
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let (name, arguments) = rest.split_at(end);
    is_name(name).then_some((name, arguments.trim()))
}

/// The skill of `skills` that `name` calls: by its name, else by its folder's.
pub fn find<'a>(skills: &'a [Skill], name: &str) -> Option<&'a Skill> {
    skills
        .iter()
        .find(|skill| skill.name == name)
        .or_else(|| skills.iter().find(|skill| skill.folder_name == name))
}

// ----- the message sent -----

/// How a message with a skill starts; the person's words follow on the line. Not with the
/// words: an agent takes a message that starts with a slash for a command, and refuses one it
/// does not know.
const OPEN: &str = "The person called a skill: ";
/// What stands between the words and the skill.
const THEN: &str = "\n\n<skill name=\"";
const CLOSE: &str = "\n</skill>";

impl Skill {
    /// What goes to the agent for `text`, the person's words that call this skill with
    /// `arguments`.
    /// `here`: the agent runs on this machine, where a skill of the home folder has its files.
    pub fn message(&self, text: &str, arguments: &str, here: bool) -> String {
        // The project's are told from the chat's folder, and are in its clone elsewhere too.
        let at = (here || !Path::new(&self.folder).is_absolute()).then_some(self.folder.as_str());
        let (folder, files) = match at {
            Some(at) => (
                format!(" folder=\"{at}\""),
                " Its own files are in the folder above.",
            ),
            None => (String::new(), ""),
        };
        format!(
            "{OPEN}{text}{THEN}{name}\"{folder}>\n\
             Do what this skill says, as if the person had written it.{files} Run a command written as !`command` yourself and read its output in its \
             place. Where it asks for a tool, a skill or a subagent you do not have, do that step \
             yourself if you can, and say which steps you could not do.\n\n{body}{CLOSE}",
            name = self.name,
            body = self.filled(arguments, at),
        )
    }

    /// The text with `arguments` in its placeholders, as Claude Code fills them in
    /// (code.claude.com/docs/en/skills, "string substitutions"). `folder`: the skill's;
    /// `None`: it is not on the agent's machine, and its placeholder stays as written.
    fn filled(&self, arguments: &str, folder: Option<&str>) -> String {
        let given = words_of(arguments);
        let mut out = String::with_capacity(self.body.len() + arguments.len());
        let mut took = false;
        let mut rest = self.body.as_str();
        while let Some(at) = rest.find('$') {
            let (before, from) = rest.split_at(at);
            let Some((length, value)) = self.placeholder(from, arguments, &given) else {
                out.push_str(before);
                out.push('$');
                rest = &from[1..];
                continue;
            };
            let after = &from[length..];
            if let Some(before) = before.strip_suffix('\\') {
                // `\$1.00`: the dollar itself.
                out.push_str(before);
                out.push_str(&from[..length]);
            } else {
                out.push_str(before);
                match value {
                    Placeholder::Argument(value) => {
                        took = true;
                        out.push_str(value);
                    }
                    Placeholder::Folder => out.push_str(folder.unwrap_or(&from[..length])),
                    Placeholder::Missing => out.push_str(&from[..length]),
                }
            }
            rest = after;
        }
        out.push_str(rest);
        if !took && !arguments.is_empty() {
            out.push_str("\n\nARGUMENTS: ");
            out.push_str(arguments);
        }
        out
    }

    /// The placeholder `text` (from its `$`) starts with: how long it is, and what it stands
    /// for.
    fn placeholder<'a>(
        &self,
        text: &str,
        arguments: &'a str,
        given: &'a [String],
    ) -> Option<(usize, Placeholder<'a>)> {
        const FOLDER: &str = "${CLAUDE_SKILL_DIR}";
        if text.starts_with(FOLDER) {
            return Some((FOLDER.len(), Placeholder::Folder));
        }
        let nth = |digits: &str| {
            digits
                .parse::<usize>()
                .ok()
                .and_then(|index| given.get(index))
                .map_or(Placeholder::Missing, |value| Placeholder::Argument(value))
        };
        let name = &text[1..];
        let digits = name.len() - name.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0 {
            return Some((1 + digits, nth(&name[..digits])));
        }
        let length = name
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(name.len());
        // The longest declared name the text starts with, for `$issue-1`.
        let declared = self
            .arguments
            .iter()
            .enumerate()
            .filter(|(_, argument)| {
                name[..length]
                    .strip_prefix(argument.as_str())
                    .is_some_and(|after| {
                        !after.starts_with(|c: char| c.is_alphanumeric() || c == '_')
                    })
            })
            .max_by_key(|(_, argument)| argument.len());
        if let Some((index, argument)) = declared.filter(|(_, argument)| !argument.is_empty()) {
            // A named one with nothing given is empty.
            let value = given.get(index).map_or("", String::as_str);
            return Some((1 + argument.len(), Placeholder::Argument(value)));
        }
        let after = name.strip_prefix("ARGUMENTS")?;
        if after.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            return None;
        }
        let whole = 1 + "ARGUMENTS".len();
        if let Some((index, _)) = after
            .strip_prefix('[')
            .and_then(|index| index.split_once(']'))
            && !index.is_empty()
            && index.chars().all(|c| c.is_ascii_digit())
        {
            return Some((whole + index.len() + 2, nth(index)));
        }
        Some((whole, Placeholder::Argument(arguments)))
    }
}

/// What a placeholder stands for.
enum Placeholder<'a> {
    Argument(&'a str),
    /// The skill's folder.
    Folder,
    /// An argument that was not given: it stays as written.
    Missing,
}

/// `arguments` split as a shell splits words: quotes keep spaces in one.
fn words_of(arguments: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in arguments.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            // An apostrophe inside a word ("don't") is one.
            None if c == '"' || (c == '\'' && word.is_none()) => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

/// The person's words of `text`, a message read back from an agent's record: what it carried
/// of a skill is left out. Any other text is as it is.
pub fn words(text: &str) -> &str {
    let Some(rest) = text.strip_prefix(OPEN).filter(|rest| rest.starts_with('/')) else {
        return text;
    };
    // A title cut short has no skill after its words.
    rest.split_once(THEN).map_or(rest, |(words, _)| words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_chat::Folder;

    fn write(root: &Path, folder: &str, text: impl AsRef<[u8]>) {
        let folder = root.join(folder);
        std::fs::create_dir_all(&folder).expect("the skill's folder");
        std::fs::write(folder.join("SKILL.md"), text).expect("SKILL.md");
    }

    fn skill(text: &str) -> Skill {
        parse(text, "folder".into(), ".claude/skills/folder".into(), true).expect("a skill")
    }

    /// The names and texts of the skills a chat in `folder` can call.
    fn found(folder: &Path, home: Option<&Path>, trusted: bool) -> Vec<(String, String)> {
        let skills = read(folder, home, trusted).into_iter();
        skills.map(|skill| (skill.name, skill.body)).collect()
    }

    fn named(skills: &[(&str, &str)]) -> Vec<(String, String)> {
        let skills = skills.iter();
        skills
            .map(|(name, body)| (name.to_string(), body.to_string()))
            .collect()
    }

    /// The nearest skill of a name wins, from the chat's folder up to its repository's root and
    /// then at home. It does even when the person cannot call it: the farther one is not the
    /// skill the name means here. A folder the person does not trust gives none of its own.
    #[test]
    fn the_nearest_skill_of_a_name_wins() {
        let root = Folder::new("skills-nearest");
        let (home, repository) = (root.join("home"), root.join("repository"));
        let folder = repository.join("app");
        std::fs::create_dir_all(repository.join(".git")).expect(".git");
        write(&folder, ".agents/skills/build", "near");
        write(&repository, ".claude/skills/build", "far");
        write(&repository, ".claude/skills/spec", "spec");
        write(
            &repository,
            ".claude/skills/deploy",
            "---\nuser-invocable: false\n---\nno",
        );
        write(&repository, ".cursor/skills/draw", "draw");
        write(&home, ".codex/skills/mine", "mine");
        write(&home, ".claude/skills/deploy", "at home");
        write(&home, ".claude/skills/spec", "at home");
        // Above the repository, or above a folder outside one: not the project's.
        write(&root, ".claude/skills/outside", "outside");
        assert_eq!(
            found(&folder, Some(&home), true),
            named(&[
                ("build", "near"),
                ("spec", "spec"),
                ("draw", "draw"),
                ("mine", "mine")
            ])
        );
        assert_eq!(found(&root.join("notes"), None, true), named(&[]));
        assert_eq!(
            found(&folder, Some(&home), false),
            named(&[("deploy", "at home"), ("spec", "at home"), ("mine", "mine")])
        );
        let skills = read(&folder, None, true);
        assert_eq!(skills[0].folder, ".agents/skills/build");
        assert_eq!(skills[1].folder, "../.claude/skills/spec");
        assert!(skills[1].claudes && !skills[0].claudes);
    }

    #[test]
    fn a_broken_skill_is_left_out() {
        let root = Folder::new("skills-broken");
        write(&root, ".claude/skills/binary", [0xff, 0xfe, 0x00]);
        write(&root, ".claude/skills/good", "good");
        let large = usize::try_from(LARGEST).expect("a size") + 1;
        write(&root, ".claude/skills/large", "x".repeat(large));
        std::fs::create_dir_all(root.join(".claude/skills/none")).expect("a folder");
        std::fs::create_dir_all(root.join(".claude/skills/folder/SKILL.md")).expect("a folder");
        assert_eq!(found(&root, None, true), named(&[("good", "good")]));
    }

    /// The header is read as YAML, or line by line where it is not: agents take a description
    /// with a colon in it. A text without one is all the skill's, a rule in it too.
    #[test]
    fn a_header_is_read() {
        let yaml = "---\r\nname: implement\r\ndescription: >\r\n  Builds one\r\n  spec.\r\n\
                    argument-hint: [spec]\r\narguments: [spec, branch]\r\n---\r\n\r\n# Implement\r\n";
        let lines = "---\nname: spec\ndescription: Writes a spec. Use it so: before code\n\
                     argument-hint: <feature>\n---\nText";
        let bare = "Do it.\n\n---\n\nThen stop.";
        let said = "Writes a spec. Use it so: before code";
        #[rustfmt::skip]
        let rows = [
            (yaml, ["implement", "Builds one spec.", "[spec]", "spec branch", "# Implement"]),
            (lines, ["spec", said, "<feature>", "", "Text"]),
            (bare, ["folder", "", "", "", bare]),
        ];
        for (text, read) in rows {
            let skill = skill(text);
            let arguments = skill.arguments.join(" ");
            assert_eq!(
                [
                    &skill.name,
                    &skill.description,
                    &skill.argument_hint,
                    &arguments,
                    &skill.body
                ],
                read
            );
        }
    }

    /// The placeholders are filled in as Claude Code fills them in. A home skill's folder is not
    /// on the other machine: the message does not name it there.
    #[test]
    fn a_skill_is_filled_in() {
        let named = "---\narguments: issue branch\n---\n$issue on $branch, $issues $HOME";
        #[rustfmt::skip]
        let rows = [
            ("Build $ARGUMENTS.", "12 now", "Build 12 now."),
            ("$0, $ARGUMENTS[1]", "a \"b c\"", "a, b c"),
            // One not given stays as written, and the arguments come at the end.
            ("Cost $5", "a", "Cost $5\n\nARGUMENTS: a"),
            ("Cost \\$0.10", "a", "Cost $0.10\n\nARGUMENTS: a"),
            ("Read it.", "12", "Read it.\n\nARGUMENTS: 12"),
            ("Read it.", "", "Read it."),
            ("Build $ARGUMENTS", "", "Build "),
            (named, "7 main", "7 on main, $issues $HOME"),
            (named, "7", "7 on , $issues $HOME"),
            ("Run ${CLAUDE_SKILL_DIR}/x.sh", "", "Run .claude/skills/folder/x.sh"),
            // What is filled in is not read for placeholders again.
            ("$ARGUMENTS", "$0 $ARGUMENTS", "$0 $ARGUMENTS"),
            ("Say $0", "don't stop", "Say don't"),
            ("Цена $ и $ARGUMENTS", "тест", "Цена $ и тест"),
        ];
        for (text, arguments, filled) in rows {
            let skill = skill(text);
            assert_eq!(skill.filled(arguments, Some(&skill.folder)), filled);
        }

        let home = Folder::new("skills-elsewhere");
        write(&home, ".claude/skills/mine", "Run ${CLAUDE_SKILL_DIR}/x.sh");
        let mine = &read(&home.join("project"), Some(&home), true)[0];
        let at: PathBuf = [".claude", "skills", "mine"].iter().collect();
        let at = home.join(at).display().to_string();
        let here = mine.message("/mine", "", true);
        assert!(here.contains(&format!("folder=\"{at}\"")), "{here}");
        assert!(here.contains(&format!("Run {at}/x.sh")), "{here}");
        let there = mine.message("/mine", "", false);
        assert!(!there.contains(&at), "{there}");
        assert!(there.contains("Run ${CLAUDE_SKILL_DIR}/x.sh"), "{there}");
    }

    /// A slash and a name call a skill, by its own name or its folder's; a path does not. The
    /// message sent gives the person's words back, and a title, which keeps its first line, too.
    #[test]
    fn what_calls_a_skill_and_the_words_back() {
        for (text, call) in [
            ("/implement 12", Some(("implement", "12"))),
            ("/implement\n12\nnow", Some(("implement", "12\nnow"))),
            ("/a:b", Some(("a:b", ""))),
            ("", None),
            ("/", None),
            ("/ x", None),
            ("/usr/bin is missing", None),
            (" /spec", None),
            ("see /spec", None),
            ("//", None),
        ] {
            assert_eq!(called(text), call, "{text:?}");
        }
        let skills = [skill(
            "---\nname: build\n---\nBuild $ARGUMENTS.\n\n<skill name=\"x\">",
        )];
        assert!(find(&skills, "other").is_none());
        for text in ["/build", "/folder 12\n\nthen <stop>"] {
            let (name, arguments) = called(text).expect("a call");
            let skill = find(&skills, name).expect(name);
            let sent = skill.message(text, arguments, true);
            // An agent takes a message that starts with a slash for a command of its own.
            assert!(!sent.starts_with('/'));
            assert_eq!(words(&sent), text);
        }
        let sent = skills[0].message("/build 12", "12", true);
        assert_eq!(words(sent.lines().next().unwrap_or_default()), "/build 12");
        for text in ["", "/folder 12", "Fix it", "The person called a skill: no"] {
            assert_eq!(words(text), text);
        }
    }
}
