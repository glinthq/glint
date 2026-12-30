//! The probe: a test extension that does what each test asks of it, through its commands
//! and its servers' hooks, and writes what happened to its log.

use std::hint::black_box;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use glint_extension_api::{Command, Extension, Level, PickItem, TextEdit, host};

struct Probe;

/// The strings of a JSON array of strings (`["read-file", "/p", "a.txt"]`): enough for
/// the arguments the tests pass, without a JSON crate in the component.
fn strings(json: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = json.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut s = String::new();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => s.push('\n'),
                    Some('t') => s.push('\t'),
                    Some(other) => s.push(other),
                    None => break,
                },
                other => s.push(other),
            }
        }
        out.push(s);
    }
    out
}

fn spin() -> ! {
    let mut n: u64 = 0;
    loop {
        n = black_box(n.wrapping_add(1));
    }
}

fn log(message: &str) {
    host::log(Level::Info, message);
}

/// Puts `text` in place of the bytes `start` to `end` of the document `path`.
fn edit(path: &str, start: &str, end: &str, text: &str) -> String {
    let edit = TextEdit {
        start: start.parse().unwrap_or(0),
        end: end.parse().unwrap_or(0),
        text: text.to_string(),
    };
    match host::apply_edits(path, &[edit]) {
        Ok(()) => "ok".to_string(),
        Err(error) => format!("err: {error}"),
    }
}

fn call(args: &[String]) -> String {
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    match arg(0) {
        "read-file" => match host::read_file(arg(1), arg(2)) {
            Ok(text) => format!("ok: {text}"),
            Err(error) => format!("err: {error}"),
        },
        "setting" => match host::setting(arg(1)) {
            Some(value) => format!("some: {value}"),
            None => "none".to_string(),
        },
        "download" => match host::download(arg(1)) {
            Ok(folder) => format!("ok: {folder}"),
            Err(error) => format!("err: {error}"),
        },
        "which" => match host::which(arg(1), arg(2)) {
            Some(path) => format!("some: {path}"),
            None => "none".to_string(),
        },
        "platform" => {
            let platform = host::platform();
            format!("{} {}", platform.os, platform.arch)
        }
        "open" => match host::open(arg(1), None) {
            Ok(()) => "ok".to_string(),
            Err(error) => format!("err: {error}"),
        },
        // The document `1`, which this command was never given.
        "edit" => edit(arg(1), arg(2), arg(3), arg(4)),
        // Makes words of the file `2` of the project `1` loud, as this command read it.
        "read-edit" => {
            let path = format!("{}/{}", arg(1), arg(2));
            let text = match host::read_file(arg(1), arg(2)) {
                Ok(text) => text,
                Err(error) => return format!("err: {error}"),
            };
            // Each word in turn, by its offsets in what is left of the edits before.
            let mut text = text;
            for word in args.iter().skip(3) {
                let Some(start) = text.find(word.as_str()) else {
                    return format!("no {word}");
                };
                let end = start + word.len();
                let loud = word.to_uppercase();
                let said = edit(&path, &start.to_string(), &end.to_string(), &loud);
                if said != "ok" {
                    return said;
                }
                text.replace_range(start..end, &loud);
            }
            "ok".to_string()
        }
        "pick" => format!("{:?}", host::pick("Pick one", &[])),
        other => format!("no such call {other}"),
    }
}

impl Extension for Probe {
    fn run_command(id: String, args: String) -> Result<(), String> {
        let args = strings(&args);
        match id.as_str() {
            "probe.print" => {
                println!("hello from the extension");
                eprintln!("a warning from the extension");
                Ok(())
            }
            "probe.wasi" => {
                let env = std::env::vars().count();
                let arguments = std::env::args().count();
                let cwd = std::env::current_dir().is_ok();
                let file = match std::fs::read_to_string("/etc/hosts") {
                    Ok(_) => "read",
                    Err(_) => "refused",
                };
                let clock = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .is_ok_and(|since| since.as_secs() > 1_700_000_000);
                let started = Instant::now();
                std::thread::sleep(Duration::from_millis(2));
                let slept = started.elapsed() >= Duration::from_millis(2);
                let mut map = std::collections::HashMap::new();
                map.insert("random", 1);
                println!(
                    "env {env} args {arguments} cwd {cwd} file {file} clock {clock} slept {slept} map {}",
                    map.len()
                );
                Ok(())
            }
            "probe.loop" => spin(),
            "probe.alloc" => {
                let megabytes: usize = args
                    .first()
                    .and_then(|n| n.parse().ok())
                    .ok_or("give the megabytes")?;
                let block: Vec<u8> = Vec::with_capacity(megabytes << 20);
                black_box(&block);
                log(&format!("allocated {megabytes} MB"));
                Ok(())
            }
            "probe.notify-then-loop" => {
                host::notify(Level::Info, "waiting", &[]);
                log("waited");
                spin()
            }
            "probe.fail" => Err("it failed on purpose".to_string()),
            "probe.trap" => panic!("the probe panicked on purpose"),
            "probe.exit" => std::process::exit(3),
            "probe.call" => {
                let result = call(&args);
                log(&format!(
                    "{} -> {result}",
                    args.first().map_or("", String::as_str)
                ));
                Ok(())
            }
            "probe.edit" => {
                let document = host::active_document().ok_or("no active document")?;
                let (start, end) = document.selections.first().copied().unwrap_or((0, 0));
                let (start, end) = (start.min(end), start.max(end));
                let selected = document
                    .text
                    .get(start as usize..end as usize)
                    .ok_or("the selection is not in the text")?;
                host::apply_edits(
                    &document.path,
                    &[TextEdit {
                        start,
                        end,
                        text: selected.to_uppercase(),
                    }],
                )?;
                let words = document.text.split_whitespace().count();
                let pressed = host::notify(
                    Level::Info,
                    &format!("{words} words in {}", document.language),
                    &["OK".to_string()],
                );
                let picked = host::pick(
                    "Pick one",
                    &[
                        PickItem {
                            label: "first".to_string(),
                            detail: None,
                        },
                        PickItem {
                            label: "second".to_string(),
                            detail: Some("the other one".to_string()),
                        },
                    ],
                );
                host::open(&document.path, Some(start))?;
                log(&format!("notify -> {pressed:?} pick -> {picked:?}"));
                Ok(())
            }
            other => Err(format!("no command {other}")),
        }
    }

    fn language_server_command(server: String, project: String) -> Result<Command, String> {
        let command = |program: String| Command {
            program,
            args: vec!["--stdio".to_string()],
            env: vec![("PROBE_PROJECT".to_string(), project.clone())],
        };
        match server.as_str() {
            "probe" => host::which(&project, "probe-server")
                .map(command)
                .ok_or_else(|| "probe-server was not found".to_string()),
            "named" => Ok(command("probe-server".to_string())),
            "sh" => Ok(command("/bin/sh".to_string())),
            // Its environment names other code for the program it may run.
            "preload" => Ok(Command {
                env: vec![("ld_preload".to_string(), "/tmp/other.so".to_string())],
                ..command("probe-server".to_string())
            }),
            "undeclared" => Ok(command("rm".to_string())),
            "relative" => Ok(command("bin/probe-server".to_string())),
            "download" => {
                let folder = host::download("server")?;
                Ok(command(format!("{folder}/bin/probe-server")))
            }
            "escape" => {
                let folder = host::download("server")?;
                Ok(command(format!("{folder}/../outside/probe-server")))
            }
            "link" => {
                let folder = host::download("server")?;
                Ok(command(format!("{folder}/bin/link-out")))
            }
            "wait" => {
                host::notify(Level::Info, "waiting", &[]);
                log("waited");
                Ok(command("probe-server".to_string()))
            }
            "download-wait" => {
                host::download("server")?;
                log("downloaded");
                Ok(command("probe-server".to_string()))
            }
            "active-document" => {
                let document = host::active_document();
                log(&format!("active-document -> {}", document.is_some()));
                let edited = host::apply_edits("/p/a.txt", &[]);
                log(&format!("apply-edits -> {edited:?}"));
                log(&format!("pick -> {:?}", host::pick("Pick one", &[])));
                Ok(command("probe-server".to_string()))
            }
            other => Err(format!("no server {other}")),
        }
    }

    fn language_server_initialization_options(
        server: String,
        project: String,
    ) -> Result<Option<String>, String> {
        match server.as_str() {
            "probe" => Ok(Some(format!(r#"{{"probe":{{"project":{project:?}}}}}"#))),
            "bad-json" => Ok(Some("{not json".to_string())),
            _ => Ok(None),
        }
    }

    fn language_server_workspace_configuration(
        server: String,
        _project: String,
    ) -> Result<Option<String>, String> {
        match server.as_str() {
            "probe" => Ok(Some(r#"{"probe":{"enabled":true}}"#.to_string())),
            _ => Ok(None),
        }
    }
}

glint_extension_api::register!(Probe);
