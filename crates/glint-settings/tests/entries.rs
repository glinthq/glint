//! The lists a person writes in their settings file: agents, their profiles (accounts), machines
//! and MCP servers. An entry that is wrong is left out alone, and the file's problems say why.

use glint_settings::Diagnostic;
use glint_settings::settings::{
    AgentChoice, AgentServerSettings, LayerKind, MachineKind, McpTransport, ProfileAgent,
    SettingsStore,
};
use serde_json::{Value, json};

use crate::common::with;

fn words(problems: &[Diagnostic]) -> Vec<&str> {
    let words = problems.iter().map(|problem| problem.message.as_str());
    words.collect()
}

/// An entry says how its agent starts, or only names one of the registry.
#[test]
fn agent_servers_read_and_bad_ids_are_refused() {
    let entries = json!({
        "qwen-3": {},
        "mine": {
            "name": "My Agent", "command": "node", "args": ["~/a.js", "--acp"], "env": { "LOG": "1" }
        },
        "claude": { "command": "/opt/claude" },
        "Cursor": {},
        "my agent": {},
        "../x": {},
        "-x": {},
        "": {},
    });
    let (store, problems) = with("glint.agent.servers", &entries);
    let mine = AgentServerSettings {
        name: Some("My Agent".into()),
        command: Some("node".into()),
        args: Some(vec!["~/a.js".into(), "--acp".into()]),
        env: [("LOG".into(), "1".into())].into(),
    };
    let read = [("mine".into(), mine), ("qwen-3".into(), Default::default())];
    assert_eq!(store.settings().glint.agent_servers, read.into());
    // Said in the order `serde_json` keeps an object in, which is a feature of the whole build.
    let mut said = words(&problems);
    said.sort_unstable();
    assert_eq!(
        said,
        [
            "`-x` is not an agent id (lower-case letters, digits and `-`); this entry is ignored",
            "`../x` is not an agent id (lower-case letters, digits and `-`); this entry is ignored",
            "`Cursor` is not an agent id (lower-case letters, digits and `-`); this entry is ignored",
            "`` is not an agent id (lower-case letters, digits and `-`); this entry is ignored",
            "`claude` is one of Glint's own agents: set its program with `glint.agent.claudePath`; this entry is ignored",
            "`my agent` is not an agent id (lower-case letters, digits and `-`); this entry is ignored"
        ]
    );
}

/// A new chat starts with one of Glint's agents, an added one or a profile, by its id, and with
/// Claude Code when nobody has the id.
#[test]
fn default_agent_by_id() {
    for (id, starts) in [
        ("codex", AgentChoice::Codex),
        ("cursor", AgentChoice::Cursor),
        ("claude", AgentChoice::Claude),
        ("gemini", AgentChoice::Added("gemini".into())),
        ("work", AgentChoice::Added("work".into())),
        ("opencode", AgentChoice::Claude),
    ] {
        let mut store = SettingsStore::new();
        let file = json!({
            "glint.agent.servers": { "gemini": {} },
            "glint.agent.profiles": [{ "id": "work", "agent": "codex" }],
            "glint.agent.defaultAgent": id,
        });
        let report = store.set_text(LayerKind::User, &file.to_string());
        assert!(report.diagnostics.is_empty(), "{id}: {report:?}");
        assert_eq!(store.settings().glint.default_agent(), starts, "{id}");
    }
    let (store, problems) = with("glint.agent.defaultAgent", &json!("Gemini CLI"));
    assert_eq!(store.settings().glint.default_agent(), AgentChoice::Claude);
    assert_eq!(problems.len(), 1, "{problems:?}");
}

#[test]
fn profiles_and_why_one_is_left_out() {
    let entries = json!([
        { "id": "work", "name": "Claude · work", "agent": "claude", "model": "opus" },
        { "id": "openai", "agent": "codex", "folder": "~/.codex-work" },
        { "id": "claude", "agent": "claude" },
        { "id": "Work Two", "agent": "codex" },
        { "id": "work", "agent": "codex" },
        { "id": "cur", "agent": "cursor" },
        { "id": "here", "agent": "claude", "folder": "claude-here" },
    ]);
    let (store, problems) = with("glint.agent.profiles", &entries);
    let glint = &store.settings().glint;
    let profiles = glint.agent_profiles();
    let [work, openai] = profiles[..] else {
        panic!("{profiles:?}");
    };
    assert_eq!(
        (work.shown_name(), work.agent),
        ("Claude · work", ProfileAgent::Claude)
    );
    assert_eq!(
        (work.model.as_deref(), work.folder.as_deref()),
        (Some("opus"), None)
    );
    // One with no name is shown by its id.
    assert_eq!(
        (openai.shown_name(), openai.agent),
        ("openai", ProfileAgent::Codex)
    );
    assert_eq!(openai.folder.as_deref(), Some("~/.codex-work"));
    assert_eq!(glint.profile("openai"), Some(openai));
    assert_eq!(
        words(&problems),
        [
            "`claude` is one of Glint's own agents and cannot name a profile; this profile is ignored",
            "`Work Two` is not a profile id (lower-case letters, digits and `-`); this profile is ignored",
            "`work` names an earlier profile already; this profile is ignored",
            "unknown variant `cursor`, expected `claude` or `codex`; this profile is ignored",
            "`claude-here` is not a full path (start it with `/` or `~/`); this profile is ignored"
        ]
    );

    // An added agent has the id already.
    let mut store = SettingsStore::new();
    let file = json!({
        "glint.agent.servers": { "gemini": {} },
        "glint.agent.profiles": [{ "id": "gemini", "agent": "claude" }],
    });
    let report = store.set_text(LayerKind::User, &file.to_string());
    assert_eq!(store.settings().glint.profile("gemini"), None);
    assert_eq!(
        words(&report.diagnostics),
        ["`gemini` names an agent of `glint.agent.servers`; this profile is ignored"]
    );
}

/// An entry with an agent's own id names or pauses the account the agent has without any profile.
/// It is no profile itself.
#[test]
fn an_agents_id_names_and_pauses_its_default_profile() {
    let entries = json!([
        { "id": "claude", "name": " Team " },
        { "id": "codex", "paused": true },
        { "id": "work", "agent": "claude", "paused": true },
        { "id": "home", "agent": "claude" },
    ]);
    let (store, problems) = with("glint.agent.profiles", &entries);
    assert!(problems.is_empty(), "{problems:?}");
    let glint = &store.settings().glint;
    let profiles = glint.agent_profiles();
    let profiles = profiles.iter().map(|one| (one.id.as_str(), one.paused));
    assert_eq!(
        profiles.collect::<Vec<_>>(),
        [("work", true), ("home", false)]
    );
    let own = |agent| (glint.default_name(agent), glint.default_paused(agent));
    assert_eq!(own(ProfileAgent::Claude), (Some("Team"), false));
    assert_eq!(own(ProfileAgent::Codex), (None, true));
}

/// An entry with no `kind`, as they were written before pairing by code, is a machine reached over
/// SSH; one paired by code is a link with its key.
#[test]
fn machines_without_kind_are_ssh() {
    let key = "0123456789abcdef".repeat(4);
    let entries = json!([
        { "id": "pc", "name": "Home PC", "ssh": "me@pc", "folder": "D:/work", "maxAgents": 4 },
        { "id": "home", "kind": "link", "key": key, "addresses": ["100.64.0.7:47107"] },
        { "id": "no-key", "kind": "link", "key": "nope" },
        { "id": "local", "ssh": "x" },
        { "id": "My PC", "ssh": "x" },
        { "id": "pc", "ssh": "x" },
        { "id": "none", "ssh": " " },
        { "id": "option", "ssh": "-oProxyCommand=x" },
        { "id": "two", "ssh": "a b" },
    ]);
    let (store, problems) = with("glint.machines", &entries);
    let machines = &store.settings().glint.machines;
    let [pc, home] = &machines[..] else {
        panic!("{machines:?}");
    };
    assert_eq!(
        (pc.id.as_str(), pc.kind, pc.ssh.as_str()),
        ("pc", MachineKind::Ssh, "me@pc")
    );
    assert_eq!(
        (pc.name.as_str(), pc.folder.as_str(), pc.max_agents),
        ("Home PC", "D:/work", 4)
    );
    assert_eq!(
        (home.id.as_str(), home.kind, &home.key),
        ("home", MachineKind::Link, &key)
    );
    assert_eq!(home.addresses, ["100.64.0.7:47107"]);
    assert_eq!(
        words(&problems),
        [
            "`no-key` has no key (`key`: 64 hex digits from pairing); connect it by code again",
            "`local` is this machine and cannot name another; this machine is ignored",
            "`My PC` is not a machine id (lower-case letters, digits and `-`); this machine is ignored",
            "`pc` names an earlier machine already; this machine is ignored",
            "`none` has no SSH target (`ssh`: a host, `user@host` or an alias); this machine is ignored",
            "`option` has no SSH target (`ssh`: a host, `user@host` or an alias); this machine is ignored",
            "`two` has no SSH target (`ssh`: a host, `user@host` or an alias); this machine is ignored"
        ]
    );
}

/// An entry is a program, an address, or only what changes in a connector's server.
#[test]
fn mcp_servers_entries_and_problems() {
    let mut store = SettingsStore::new();
    let text = r#"{ "glint.mcp.servers": {
  "a": { "command": "npx", "args": ["-y"], "env": { "A": "1" }, "from": "import:claude-code" },
  "b": { "type": "stdio", "command": "uvx", "enabled": false, "disabledTools": ["drop"] },
  "c": { "url": "https://c.example/mcp", "signIn": "token", "headers": { "X": "y" } },
  "d": { "type": "http", "url": "https://d.example/mcp", "signIn": "oauth" },
  "e": { "type": "streamable-http", "url": "https://e.example/mcp" },
  "f": { "type": "sse", "url": "https://f.example/sse" },
  "g": { "disabledTools": ["drop"] },
  "h": { "env": { "A": "1" } },
  "arguments": { "args": ["a"] },
  "pigeon": { "type": "carrier-pigeon", "url": "https://g.example" }
} }"#;
    let report = store.set_text(LayerKind::User, text);
    let servers = &store.settings().glint.mcp_servers;
    let kinds = servers.iter().map(|(name, server)| {
        let connector = server.is_partial().then_some("a connector's");
        (name.as_str(), server.transport(), connector)
    });
    use McpTransport::{Http, Sse, Stdio};
    assert_eq!(
        kinds.collect::<Vec<_>>(),
        [
            ("a", Stdio, None),
            ("b", Stdio, None),
            ("c", Http, None),
            ("d", Http, None),
            ("e", Http, None),
            ("f", Sse, None),
            ("g", Stdio, Some("a connector's")),
            ("h", Stdio, Some("a connector's")),
        ]
    );
    // Written as it was read, but for the older name of `http`.
    let mut written: Value = serde_json::from_str(text).expect("JSON");
    let written = written["glint.mcp.servers"]
        .as_object_mut()
        .expect("an object");
    written.retain(|name, _| servers.contains_key(name));
    for server in written.values_mut() {
        let on = server["enabled"] != json!(false);
        server["enabled"] = json!(on);
    }
    written["e"]["type"] = json!("http");
    assert_eq!(json!(servers), json!(written));
    let problems = report.diagnostics.iter().map(ToString::to_string);
    assert_eq!(
        problems.collect::<Vec<_>>(),
        [
            "10:16: warning: MCP server `arguments`: a local server needs a `command`; this entry is ignored",
            "11:13: warning: MCP server `pigeon`: unknown variant `carrier-pigeon`, expected one of `stdio`, `http`, `streamable-http`, `sse`; this entry is ignored"
        ]
    );
}
