//! `glint [dir|file]` — the Glint IDE.

// A released Glint on Windows is a window, not a console program: without this a
// console window opens beside it. Debug builds keep the console for their log.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

fn main() {
    if let Some(data) = glint_settings::paths::data_dir() {
        glint_tasks::json::set_data_dir(data);
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("task")) {
        let args = std::env::args().skip(2).collect::<Vec<_>>();
        let dir = match std::env::var_os("GLINT_TASK") {
            Some(path) => Ok(std::path::PathBuf::from(path)),
            None => std::env::current_dir()
                .map_err(glint_tasks::Error::from)
                .and_then(|cwd| glint_tasks::json::locate(&cwd)),
        };
        let actor = match (std::env::var("GLINT_AGENT"), std::env::var("GLINT_ROLE")) {
            (Ok(agent), Ok(role)) => format!("{agent} {role}"),
            _ => "you".into(),
        };
        match dir.and_then(|dir| glint_tasks::json::command(&dir, &args, &actor)) {
            Ok(text) => {
                if !text.is_empty() {
                    println!("{text}");
                }
                return;
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }
    // A panic in any thread leaves a report for the next start to offer.
    glint_app::crash_notice::install_hook();
    // Run by Claude Code or Codex as a header helper: print the current `Authorization` of an MCP
    // server Glint is signed in to, and nothing else, ever.
    if let Some(code) = glint_base::mcp_oauth::header_main() {
        std::process::exit(code);
    }
    // Run by an agent as an MCP server: its messenger to the Glint it works in.
    if let Some(code) = glint_app::child_chats::helper_main() {
        std::process::exit(code);
    }
    // Run by git or ssh to ask for a passphrase or a password: not the IDE,
    // but its messenger to the Glint that runs git.
    if let Some(code) = glint_base::askpass::helper_main() {
        std::process::exit(code);
    }
    // Run by another Glint's code over a link: one request to a paired host, as `ssh` runs one
    // command.
    if let Some(code) = glint_link::cli::main_if_asked(std::env::args_os()) {
        std::process::exit(code);
    }
    // Started at sign-in, or by a Glint that closed: the host with no window.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--host") {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn"))
            .target(env_logger::Target::Pipe(Box::new(
                glint_platform::crash::LogTee::default(),
            )))
            .init();
        std::process::exit(glint_base::link::headless_main(&args).unwrap_or(0));
    }
    // From here this process is the window's Glint: a panic on its main thread closes it,
    // and such a report is offered on the next start, a panic during the start included.
    glint_platform::crash::set_window_app(true);
    glint_app::timing::mark_start();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn"))
        // The log's last lines go into a crash report too.
        .target(env_logger::Target::Pipe(Box::new(
            glint_platform::crash::LogTee::default(),
        )))
        // Below info ureq dumps whole requests and answers, MCP sign-ins' tokens among them: never
        // in a log, whatever RUST_LOG asks.
        .filter_module("ureq", log::LevelFilter::Info)
        .filter_module("ureq_proto", log::LevelFilter::Info)
        .init();
    let target = glint_app::app::parse_args(std::env::args().skip(1));
    glint_app::run(target);
}
