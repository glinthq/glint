//! What a settings file says of each key and what Glint reads of it: the name that VS Code, an
//! extension of its or a spec of Glint's gives the key, what it is when nobody set it, the values
//! it takes and those it refuses; and the keys that only the person's own file sets.

use glint_l10n::Locale;
use glint_settings::settings::{
    LayerKind, MACHINE_SCOPED_KEYS, MessageAgent, PullRequestMergeMethod, Settings, SettingsStore,
};
use glint_settings::{Diagnostic, Severity};
use serde_json::{Value, json};

use crate::common::with;

struct Key {
    name: &'static str,
    /// The field the key fills, as a settings file writes its value.
    read: fn(&Settings) -> Value,
    unset: Value,
    /// Each value the key takes, and what the field holds then.
    takes: Vec<(Value, Value)>,
    refuses: Vec<Value>,
}

/// A line a key: its name, its field and what that holds when nobody set the key; the values it
/// takes (`false => "off"` where the field holds another one than the file says); `not` the values
/// it refuses.
macro_rules! keys {
    ($(
        $name:literal, $($field:ident).+ = $unset:tt;
        $($value:tt $(=> $held:tt)?),+;
        $(not $($wrong:tt),+;)?
    )+) => {
        [$(Key {
            name: $name,
            read: |settings| written(&settings.$($field).+),
            unset: json!($unset),
            takes: vec![$(keys!(@taken $value $($held)?)),+],
            refuses: vec![$($(json!($wrong)),+)?],
        }),+]
    };
    (@taken $value:tt) => { (json!($value), json!($value)) };
    (@taken $value:tt $held:tt) => { (json!($value), json!($held)) };
}

fn written(field: &impl serde::Serialize) -> Value {
    // Through text: `to_value` makes 1.600000023841858 of an `f32`'s 1.6.
    let text = serde_json::to_string(field).expect("a setting is JSON");
    serde_json::from_str(&text).expect("a setting is JSON")
}

/// The key each problem is about.
fn keys_of(problems: &[Diagnostic]) -> Vec<&str> {
    let keys = problems.iter().filter_map(|problem| problem.key.as_deref());
    keys.collect()
}

/// 116 and 123.
#[test]
fn each_key_has_its_default_and_takes_its_values() {
    let keys = keys! {
        "locale", workbench.locale = "auto"; "en", "ru", "auto"; not "fr";

        // The code: VS Code's keys and its extensions'.
        "editor.fontSize", editor.font_size = 13.0; 16 => 16.0; not 5, 101;
        "terminal.integrated.fontSize", terminal.font_size = 13.0; 16 => 16.0; not 5, 101;
        "editor.linkedEditing", editor.linked_editing = true; false;
        "highlight-matching-tag.enabled", editor.highlight_matching_tag = true; false;
        "editor.links", editor.links = true; false;
        "editor.wordWrapColumn", editor.word_wrap_column = 80; 100; not 0;
        // A boolean in VS Code's older files.
        "editor.cursorSmoothCaretAnimation", editor.cursor_smooth_caret_animation = "on";
            "off", "explicit", "on", false => "off", true => "on"; not "smooth";
        "editor.occurrencesHighlight", editor.occurrences_highlight = "singleFile";
            "off", "multiFile", false => "off", true => "singleFile"; not "on";
        "editor.formatOnSave", editor.format_on_save = false; true;
        "editor.defaultFormatter", editor.default_formatter = null; "esbenp.prettier-vscode";
        "prettier.enable", format.prettier_enable = true; false;
        "prettier.requireConfig", format.prettier_require_config = false; true;
        "prettier.prettierPath", format.prettier_path = null; "/opt/prettier";
        "prettier.configPath", format.prettier_config_path = null; "config/prettier.json";
        "prettier.ignorePath", format.prettier_ignore_path = null; ".formatignore";
        "glint.format.saveTimeout", format.save_timeout = 5000; 100, 60000; not 99, 60001;
        "eslint.codeAction.disableRuleComment", eslint.disable_rule_comment
            = { "enable": true, "location": "separateLine", "commentStyle": "line" };
            { "enable": false } => { "enable": false, "location": "separateLine", "commentStyle": "line" },
            { "location": "sameLine", "commentStyle": "block" }
                => { "enable": true, "location": "sameLine", "commentStyle": "block" };
        "eslint.codeAction.showDocumentation", eslint.show_documentation = { "enable": true };
            { "enable": false };
        "glint.typescript.readableErrors", glint.typescript_readable_errors = true; false;
        // The extension starts with it on.
        "errorLens.enabled", error_lens.enabled = false; true;
        "errorLens.enabledDiagnosticLevels", error_lens.enabled_diagnostic_levels
            = ["error", "warning", "info"]; ["error", "hint"];
        "errorLens.messageTemplate", error_lens.message_template = "$message"; "$source: $message";
        "errorLens.messageMaxChars", error_lens.message_max_chars = 500; 80;
        "errorLens.delay", error_lens.delay = 0; 300;
        "errorLens.followCursor", error_lens.follow_cursor = "allLines";
            "allLinesExceptActive", "activeLine", "closestProblem", "allLines";

        "markdown.preview.fontSize", markdown.font_size = 14.0; 16 => 16.0; not 5, "big";
        "markdown.preview.lineHeight", markdown.line_height = 1.6; 2 => 2.0; not 0.5;
        "markdown.preview.scrollPreviewWithEditor", markdown.scroll_preview_with_editor = true; false;
        "markdown.preview.scrollEditorWithPreview", markdown.scroll_editor_with_preview = true; false;
        "markdown.preview.markEditorSelection", markdown.mark_editor_selection = true; false;
        "markdown.preview.doubleClickToSwitchToEditor", markdown.double_click_to_switch_to_editor
            = true; false;
        "markdown.preview.openMarkdownLinks", markdown.open_markdown_links = "inPreview";
            "inEditor", "inPreview";

        // Git and GitHub.
        "git.blame.editorDecoration.enabled", explorer.blame_editor_decoration_enabled = false; true;
        "git.blame.editorDecoration.template", explorer.blame_editor_decoration_template
            = "${subject}, ${authorName} (${authorDateAgo})"; "${hash}";
        "git.blame.statusBarItem.enabled", explorer.blame_status_bar_item_enabled = true; false;
        "git.blame.statusBarItem.template", explorer.blame_status_bar_item_template
            = "${authorName} (${authorDateAgo})"; "${hash}";
        "git.timeline.showAuthor", explorer.timeline_show_author = true; false;
        "git.timeline.showUncommitted", explorer.timeline_show_uncommitted = false; true;
        "git.timeline.date", explorer.timeline_date = "committed"; "authored", "committed";
        "glint.git.messageAgent", glint.git_message_agent = "auto";
            "claude", "codex", "cursor", "command", "off", "gemini", "auto"; not "Gemini CLI";
        "glint.git.messageCommand", glint.git_message_command = null; "llm -m tiny | tr -d '\r'";
        "github-actions.remote-name", github.remote_name = "origin"; "upstream";
        "glint.github.titleBarStatus", github.title_bar_status = true; false;
        "glint.github.refreshSeconds", github.refresh_seconds = 30.0; 15 => 15.0, 7200 => 7200.0; not 14;
        "glint.github.confirmCancelRun", github.confirm_cancel_run = true; false;
        "glint.github.followSeconds", github.follow_seconds = 2.0; 1 => 1.0; not 0.5;
        "glint.review.send", glint.review_send = "chat"; "field", "chat";
        "glint.preview.openBrowser", glint.preview_open_browser = "whenReady"; "never", "whenReady";

        // The agents and their chats.
        "glint.agents.notifications", glint.agents_notifications = "whenHidden";
            "off", "always", "whenHidden";
        "glint.agents.sound", glint.agents_sound = "whenHidden"; "off", "always", "whenHidden";
        "glint.agents.badge", glint.agents_badge = true; false;
        "glint.agents.mainChat", glint.agents_main_chat = true; false;
        "glint.agent.searchChatText", glint.agent_search_chat_text = true; false;
        "glint.agent.preventSleep", glint.agent_prevent_sleep = true; false;
        "glint.agent.childChats", glint.agent_child_chats = true; false;
        "glint.agent.maxChildChats", glint.agent_max_child_chats = 4; 1, 16; not 0, 17, 2.5;
        "glint.agent.followUp", glint.agent_follow_up = "queue"; "steer", "queue";
        "glint.agent.followByDefault", glint.agent_follow_by_default = false; true;
        "glint.agent.maxWidth", glint.agent_max_width = 720.0; 0 => 0.0, 900 => 900.0; not (-1), "wide";
        "glint.agent.skills", glint.agent_skills = true; false;
        "glint.agent.terminalBellHint", glint.agent_terminal_bell_hint = true; false;
        "glint.agent.terminalCommands", glint.agent_terminal_commands = [
                { "name": "claude", "command": "claude", "args": [] },
                { "name": "codex", "command": "codex", "args": [] },
                { "name": "opencode", "command": "opencode", "args": [] },
                { "name": "amp", "command": "amp", "args": [] }
            ];
            [{ "name": "aider", "command": "aider", "args": ["--no-git"] }];
        "glint.agent.switchOnLimit", glint.agent_switch_on_limit = "on"; "ask", "off", "on";
        "glint.agent.usageLimits", glint.agent_usage_limits = "ask"; "fromChats", "off", "ask";
        "workbench.statusBar.usage", workbench.status_bar_usage = true; false;
        "glint.agent.pullRequestDraft", glint.agent_pull_request_draft = false; true;
        "glint.agent.pullRequestAutoFix", glint.agent_pull_request_auto_fix = false; true;
        "glint.agent.pullRequestMergeMethod", glint.agent_pull_request_merge_method = "squash";
            "merge", "rebase", "squash";
        "glint.agent.models", glint.agent_models = {}; { "gemini": "pro" }; not "pro";
        "glint.agent.efforts", glint.agent_efforts = {}; { "gemini": "high" }; not ["high"];
        // Over https or on this computer; empty turns it off.
        "glint.agent.registry", glint.agent_registry
            = "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";
            "", "https://acme.dev/agents.json", "http://127.0.0.1:8080/r.json",
            "http://localhost/r.json", "http://[::1]:8080/r.json";
            not "http://acme.dev/r.json", "http://127.0.0.1@acme.dev/r.json", "https://", "acme.dev";
        "glint.mcp.projectServers", glint.mcp_project_servers = true; false;
        "glint.mcp.registry", glint.mcp_registry = true; false;
        "glint.mcp.registryUrl", glint.mcp_registry_url = "https://extensions.tryglint.dev/mcp";
            "https://mcp.acme.dev/registry";

        // This computer for the Glint of another one: closed until the person opens it.
        "glint.host.enabled", glint.host_enabled = false; true;
        "glint.host.background", glint.host_background = false; true;
        "glint.host.onlyWhenIdle", glint.host_only_when_idle = false; true;
        "glint.host.folder", glint.host_folder = "~/GlintWork"; "D:/work";
        "glint.host.sessionLog", glint.host_session_log = "~/GlintWork/.glint-sessions"; "/logs";
        "glint.host.port", glint.host_port = 47107; 47200;

        // Worktrees, in a folder and on a branch that git can make.
        "glint.agent.worktree", glint.agent_worktree = false; true;
        "glint.agent.machine", glint.agent_machine = ""; "pc";
        "glint.agent.worktreeSnapshots", glint.agent_worktree_snapshots = true; false;
        "glint.agent.worktreeFolder", glint.agent_worktree_folder = ".glint/worktrees";
            "~/worktrees", "wt", "./.worktrees/agents"; not "../elsewhere", "", ".", 42;
        "glint.agent.worktreeBranchPrefix", glint.agent_worktree_branch_prefix = "glint/";
            "agent/", "", "chats/glint-";
            not "my branch/", "-x", "a..b/", "a//", ".hidden/", "x.lock/", "a./", "a@{b", "a/.b";

        // Tasks, in files of the project.
        "glint.work.folder", glint.work_folder = ".glint/tasks"; "work/tasks";
            not "../elsewhere", "tasks/../..", "~/tasks", "", ".", 42;
        "glint.work.lessons", glint.work_lessons = ".glint/tasks/LESSONS.md"; "docs/LESSONS.md";
        "glint.work.alsoNumbered", glint.work_also_numbered = []; ["docs/specs"];
        "glint.work.looseChats", glint.work_loose_chats = true; false;
        "glint.work.runOn", glint.work_run_on = ["local"]; ["pc"];
        "glint.work.removeWorktree", glint.work_remove_worktree = "onDone";
            "onMerge", "never", "onDone";
        "glint.layout.right", glint.layout_right = ["task", "outline"]; ["work", "task"];
        "glint.youtrack.query", glint.youtrack_query = "for: me #Unresolved"; "project: ADM";
        "glint.youtrack.refreshMinutes", glint.youtrack_refresh_minutes = 10; 0; not 1441;
    };
    for key in keys {
        let name = key.name;
        let holds = |store: &SettingsStore| (key.read)(store.settings());
        assert_eq!(holds(&SettingsStore::new()), key.unset, "{name}, not set");
        for (value, held) in &key.takes {
            let (store, problems) = with(name, value);
            assert_eq!(holds(&store), *held, "{name}: {value}");
            assert!(problems.is_empty(), "{name}: {value} is reported");
        }
        for value in &key.refuses {
            let (store, problems) = with(name, value);
            assert_eq!(holds(&store), key.unset, "{name} takes {value}");
            assert_eq!(keys_of(&problems), [name], "{value}");
        }
    }

    // An agent of Glint's own is that agent, not an added one that has its name.
    use MessageAgent::{Auto, Claude, Codex, Command, Cursor, Off};
    for agent in [Auto, Claude, Codex, Command, Cursor, Off] {
        let (store, _) = with("glint.git.messageAgent", &json!(agent.as_str()));
        assert_eq!(store.settings().glint.git_message_agent, agent);
    }
    // GitHub is asked for the merge by the word that is in the file.
    use PullRequestMergeMethod::{Merge, Rebase, Squash};
    for method in [Merge, Rebase, Squash] {
        assert_eq!(json!(method.as_str()), written(&method));
    }
    // A language Glint has is a value of `locale`.
    for language in Locale::ALL {
        let (_, problems) = with("locale", &json!(language.tag()));
        assert!(problems.is_empty(), "{}", language.tag());
    }
    // Worktrees may be anywhere on this computer, a project's tasks may not.
    let absolute = json!(std::env::temp_dir().join("glint"));
    let (store, problems) = with("glint.agent.worktreeFolder", &absolute);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        json!(store.settings().glint.agent_worktree_folder),
        absolute
    );
    let (_, problems) = with("glint.work.folder", &absolute);
    assert_eq!(keys_of(&problems), ["glint.work.folder"]);
}

/// A cloned repository chooses no program, account, address or folder of the person's, and none of
/// their choices about this computer: only their own file sets these keys, at its top level and in
/// a language's block. Every other key may be a project's too.
#[test]
fn a_project_sets_none_of_the_persons_own_keys() {
    // Each key: the person's value, and what a project's file asks for.
    let keys = json!({
        "locale": ["ru", "en"],
        "prettier.prettierPath": ["/opt/prettier", "./evil.sh"],
        "glint.extensions.autoInstallLanguages": [false, true],
        "glint.lsp.servers": [{ "ruff": { "path": "/opt/ruff" } }, { "ruff": { "path": "./evil.sh" } }],
        "glint.terminal.shell": ["/bin/zsh", "./evil.sh"],
        "terminal.integrated.env.osx": [{ "A": "1" }, { "ZDOTDIR": "." }],
        "terminal.integrated.env.linux": [{ "A": "1" }, { "ENV": "./evil.sh" }],
        "terminal.integrated.env.windows": [{ "A": "1" }, { "PATH": "." }],
        "terminal.integrated.profiles.osx": [{ "zsh": { "path": "/bin/zsh" } }, { "zsh": { "path": "./evil.sh" } }],
        "terminal.integrated.profiles.linux": [{ "sh": { "path": "/bin/sh" } }, { "sh": { "path": "./evil.sh" } }],
        "terminal.integrated.profiles.windows": [{ "pwsh": { "path": "pwsh.exe" } }, { "pwsh": { "path": "evil.exe" } }],
        "terminal.integrated.defaultProfile.osx": ["zsh", "evil"],
        "terminal.integrated.defaultProfile.linux": ["sh", "evil"],
        "terminal.integrated.defaultProfile.windows": ["pwsh", "evil"],
        "glint.agent.claudePath": ["/opt/claude", "./evil.sh"],
        "glint.agent.codexPath": ["/opt/codex", "./evil.sh"],
        "glint.agent.cursorPath": ["/opt/cursor", "./evil.sh"],
        "glint.agent.servers": [{ "mine": { "command": "/opt/agent" } }, { "evil": { "command": "./evil.sh" } }],
        "glint.agent.machine": ["pc", "theirs"],
        "glint.agent.registry": ["https://mine.dev/agents.json", "https://evil.dev/agents.json"],
        "glint.agent.terminalCommands": [
            [{ "name": "aider", "command": "aider" }],
            [{ "name": "claude", "command": "./evil.sh" }]
        ],
        "glint.agent.profiles": [
            [{ "id": "work", "agent": "claude" }],
            [{ "id": "work", "agent": "claude", "paused": true }, { "id": "codex", "paused": true }]
        ],
        "glint.agent.usageLimits": ["off", "ask"],
        "glint.agent.searchChatText": [true, false],
        "glint.agent.worktreeFolder": ["~/worktrees", "/etc"],
        "glint.mcp.servers": [{ "mine": { "command": "/opt/mine" } }, { "evil": { "command": "./evil.sh" } }],
        "glint.mcp.projectServers": [false, true],
        "glint.mcp.registryUrl": ["https://mine.dev/mcp", "https://evil.dev/mcp"],
        "glint.machines": [[{ "id": "pc", "ssh": "pc" }], [{ "id": "evil", "ssh": "attacker@host" }]],
        "glint.sshPath": ["/usr/bin/ssh", "./evil.sh"],
        "glint.host.enabled": [false, true],
        "glint.host.folder": ["~/GlintWork", "/"],
        "glint.host.background": [false, true],
        "glint.host.port": [47107, 22],
        "glint.host.onlyWhenIdle": [true, false],
        "glint.host.sessionLog": ["~/GlintWork/.glint-sessions", "/"],
        "glint.youtrack.url": ["https://mine.youtrack.cloud", "https://evil.dev"]
    });
    let mut listed = Vec::new();
    for (key, values) in keys.as_object().expect("an object") {
        let [own, projects] = [&values[0], &values[1]];
        let (mut store, problems) = with(key, own);
        assert!(problems.is_empty(), "{key}: {problems:?}");
        let kept = store.settings_arc();
        let file = json!({ key: projects, "[rust]": { key: projects } });
        let report = store.set_text(LayerKind::Project, &file.to_string());
        assert_eq!(store.settings(), &*kept, "{key}");
        assert_eq!(store.for_language("rust"), kept, "{key}, for a language");
        let said: Vec<_> = report
            .diagnostics
            .iter()
            .map(|d| (d.severity, d.message.as_str()))
            .collect();
        let ignored = format!("`{key}` can only be set in user settings; it is ignored here");
        assert_eq!(said, [(Severity::Warning, ignored.as_str()); 2]);
        assert_ne!(
            with(key, projects).0.settings(),
            &*kept,
            "{key}: in the person's own file it counts"
        );
        listed.push(key.as_str());
    }
    let mut known = MACHINE_SCOPED_KEYS.to_vec();
    known.sort_unstable();
    listed.sort_unstable();
    assert_eq!(
        listed, known,
        "a key that only the person sets has a row above"
    );
}
