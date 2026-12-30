//! The environment a `command` hook may give a program.
//!
//! "May run lua-language-server" says one program. A variable that makes that
//! program load other code (`LD_PRELOAD`, `NODE_OPTIONS`) would run more than the
//! sentence says, so Glint refuses it.

/// Prefixes of the dynamic loaders' variables.
const LOADER_PREFIXES: &[&str] = &["LD_", "DYLD_"];

/// Prefixes of .NET's variables that name a profiler to load.
const PROFILER_PREFIXES: &[&str] = &["CORECLR_", "COR_"];

/// Variables that name code for a program to load or programs for it to find.
const NAMES: &[&str] = &[
    "BASH_ENV",
    "CLASSPATH",
    "COMSPEC",
    "DOTNET_STARTUP_HOOKS",
    "ENV",
    "GCONV_PATH",
    "GEM_PATH",
    "GOFLAGS",
    "JAVA_TOOL_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "LUA_CPATH",
    "LUA_INIT",
    "LUA_PATH",
    "NODE_OPTIONS",
    "NODE_PATH",
    "OPENSSL_CONF",
    "PATH",
    "PATHEXT",
    "PERL5DB",
    "PERL5LIB",
    "PERL5OPT",
    "PYTHONHOME",
    "PYTHONPATH",
    "PYTHONSTARTUP",
    "RUBYLIB",
    "RUBYOPT",
    "RUSTC",
    "RUSTC_WORKSPACE_WRAPPER",
    "RUSTC_WRAPPER",
    "SHELL",
    "ZDOTDIR",
    "_JAVA_OPTIONS",
];

/// Whether the environment variable `name` can make a program run code other than
/// its own. Case is no difference: it is none on Windows.
pub(crate) fn loads_other_code(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    LOADER_PREFIXES
        .iter()
        .chain(PROFILER_PREFIXES)
        .any(|prefix| name.starts_with(prefix))
        || NAMES.contains(&name.as_str())
        // LUA_INIT_5_4 and the like.
        || ["LUA_INIT_", "LUA_PATH_", "LUA_CPATH_"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

/// Whether `name` can be a variable's name at all: starting a program with another
/// one fails, or panics.
pub(crate) fn is_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['=', '\0'])
}
