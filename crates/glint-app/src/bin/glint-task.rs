//! `Glint task` as a console program, for Windows.
//!
//! A released `Glint.exe` is a window's program. PowerShell starts such a program and goes on: an
//! agent there would read nothing and see no refusal. This one stands beside `Glint.exe` and is what
//! an agent's `GLINT` names there (`glint_platform::process::task_program`). It takes the same
//! words, `task` first.

fn main() {
    if let Some(data) = glint_settings::paths::data_dir() {
        glint_tasks::json::set_data_dir(data);
    }
    let mut args = std::env::args().skip(1).peekable();
    if args.next_if(|word| word == "task").is_none() {
        eprintln!("glint-task task <command>: show, status, step, finding, note…");
        std::process::exit(2);
    }
    std::process::exit(glint_tasks::cli::main(args));
}
