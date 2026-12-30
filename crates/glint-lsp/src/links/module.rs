//! Module specifiers, as TypeScript resolves them (`moduleResolution` `bundler` and
//! `node16`), types first: what its server answers for a definition on an import.

use std::path::{Path, PathBuf};

use super::{Resolver, ancestors, file, with_suffix};

/// What TypeScript tries after a path without an extension it knows, in its order.
const EXTENSIONS: [&str; 5] = [".ts", ".tsx", ".d.ts", ".js", ".jsx"];

/// Node's own modules (`fs`, `node:fs`), whose types are `@types/node/<name>.d.ts`.
const BUILTINS: &[&str] = &[
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "sea",
    "sqlite",
    "stream",
    "string_decoder",
    "test",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

impl Resolver {
    pub(super) fn module(&mut self, specifier: &str, from: &Path, dir: &Path) -> Option<PathBuf> {
        if is_relative(specifier) {
            return path_or_folder(self, &dir.join(specifier));
        }
        if Path::new(specifier).is_absolute() {
            return path_or_folder(self, Path::new(specifier));
        }
        if let Some(found) = self.aliased(specifier, from) {
            return Some(found);
        }
        if let Some(found) = self.builtin(specifier, dir) {
            return Some(found);
        }
        if specifier.starts_with("node:") {
            return None;
        }
        self.package(specifier, dir)
    }

    /// Through `compilerOptions.paths`, else from `baseUrl`, of the configuration that
    /// governs `from`.
    fn aliased(&mut self, specifier: &str, from: &Path) -> Option<PathBuf> {
        let config = self.config_for(from)?;
        for candidate in config.candidates(specifier) {
            if let Some(found) = path_or_folder(self, &candidate) {
                return Some(found);
            }
        }
        let base = config.base_url.as_ref()?;
        path_or_folder(self, &base.join(specifier))
    }

    /// `node:fs`, `fs` and `fs/promises`: their declarations in `@types/node`.
    fn builtin(&mut self, specifier: &str, dir: &Path) -> Option<PathBuf> {
        let name = specifier.strip_prefix("node:").unwrap_or(specifier);
        let head = name.split('/').next().unwrap_or(name);
        if !BUILTINS.contains(&head) {
            return None;
        }
        ancestors(dir).find_map(|up| {
            let types = up.join("node_modules/@types/node");
            file(with_suffix(&types.join(name), ".d.ts"))
                .or_else(|| file(types.join(name).join("index.d.ts")))
        })
    }
}

fn is_relative(specifier: &str) -> bool {
    specifier == "."
        || specifier == ".."
        || specifier.starts_with("./")
        || specifier.starts_with("../")
}

/// `path` as a file with TypeScript's extensions, else as a folder.
pub(super) fn path_or_folder(resolver: &mut Resolver, path: &Path) -> Option<PathBuf> {
    as_file(path).or_else(|| as_folder(resolver, path))
}

/// `path` as TypeScript reads a file path: a `.js` path names its `.ts` (`.jsx` its
/// `.tsx`, `.mjs` its `.mts`, `.cjs` its `.cts`) first; a path without an extension it
/// knows gets one of [`EXTENSIONS`]; any other file is itself (`.css`, `.json`, `.vue`).
pub(super) fn as_file(path: &Path) -> Option<PathBuf> {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let swaps: &[&str] = match extension {
        "js" => &["ts", "tsx", "d.ts"],
        "jsx" => &["tsx", "d.ts"],
        "mjs" => &["mts", "d.mts"],
        "cjs" => &["cts", "d.cts"],
        _ => &[],
    };
    if !swaps.is_empty() {
        return swaps
            .iter()
            .find_map(|swap| file(path.with_extension(swap)))
            .or_else(|| file(path.to_path_buf()));
    }
    if matches!(extension, "ts" | "tsx" | "mts" | "cts") {
        return file(path.to_path_buf());
    }
    EXTENSIONS
        .iter()
        .find_map(|extension| file(with_suffix(path, extension)))
        .or_else(|| file(path.to_path_buf()))
}

/// A folder as TypeScript reads one: its `package.json` (`types`, `typings`, `main`), then
/// its `index`.
fn as_folder(resolver: &mut Resolver, path: &Path) -> Option<PathBuf> {
    if !path.is_dir() {
        return None;
    }
    if let Some(manifest) = resolver.json(&path.join("package.json")) {
        for field in ["types", "typings", "main"] {
            if let Some(entry) = manifest.get(field).and_then(|v| v.as_str())
                && let Some(found) = as_file(&path.join(entry))
            {
                return Some(found);
            }
        }
    }
    as_file(&path.join("index"))
}
