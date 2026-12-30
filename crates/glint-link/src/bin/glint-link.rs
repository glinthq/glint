//! `glint-link --link-exec …`: the link helper on its own, for the tests of crates that cannot
//! start Glint itself. Glint answers the same arguments (see `glint_link::cli`).

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

fn main() {
    let code = glint_link::cli::main_if_asked(std::env::args_os()).unwrap_or_else(|| {
        eprintln!("usage: glint-link --link-exec --state <dir> --to <key> <request>");
        2
    });
    std::process::exit(code);
}
