//! Links in code without a server: `glint_lsp::links::Resolver` turns a module specifier, a CSS
//! path or an HTML path into the file it names, as TypeScript and VS Code's CSS and HTML servers
//! find it, and into nothing when no file is there.

use std::path::PathBuf;

use glint_lsp::links::{ReferenceKind as K, Resolver};

/// A project in a folder of its own under the system's temporary folder; removed when
/// dropped.
struct Project {
    root: PathBuf,
}

impl Project {
    fn new(name: &str) -> Self {
        let root = glint_platform::temp::run_dir(&format!("glint-links-{name}"));
        std::fs::remove_dir_all(&root).ok();
        std::fs::create_dir_all(&root).expect("project folder");
        // The canonical path: the system's temporary folder is a symbolic link on macOS.
        let root = root.canonicalize().expect("canonical");
        Self { root }
    }

    fn file(&self, path: &str, text: &str) -> &Self {
        let path = self.root.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        std::fs::write(path, text).expect("write");
        self
    }

    /// Empty files.
    fn files(&self, paths: &[&str]) -> &Self {
        for path in paths {
            self.file(path, "");
        }
        self
    }

    /// Checks rows of the file a reference is in, the reference and the file it leads to
    /// (`None`: no link).
    #[track_caller]
    fn leads(&self, kind: K, rows: &[(&str, &str, Option<&str>)]) {
        for (from, target, to) in rows {
            let found = Resolver::new(Some(&self.root))
                .resolve(kind, target, &self.root.join(from))
                .map(|path| {
                    path.strip_prefix(&self.root)
                        .expect("in the project")
                        .to_path_buf()
                });
            assert_eq!(found, to.map(PathBuf::from), "{target:?} in {from}");
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

#[test]
fn relative_specifiers_like_typescript() {
    let project = Project::new("relative");
    project
        .files(&[
            "src/main.ts",
            "src/foo.ts",
            "src/foo.tsx",
            "src/foo.d.ts",
            "src/foo.js",
            "src/only.tsx",
            "src/types.d.ts",
            "lib/x.ts",
            "src/dir/index.ts",
            "src/texts/readme.md",
            "src/pkg/lib/main.d.ts",
            "src/esm.ts",
            "src/esm.js",
            "src/plain.js",
            "src/data.json",
            "src/styles.css",
            "src/App.vue",
            "src/vite.config.ts",
        ])
        .file("src/pkg/package.json", "{ \"types\": \"./lib/main.d.ts\" }");
    let main = "src/main.ts";
    project.leads(
        K::Module,
        &[
            // `.ts` before `.tsx`, `.d.ts` and `.js`.
            (main, "./foo", Some("src/foo.ts")),
            (main, "./only", Some("src/only.tsx")),
            (main, "./types", Some("src/types.d.ts")),
            (main, "../lib/x.ts", Some("lib/x.ts")),
            (main, "./dir", Some("src/dir/index.ts")),
            (main, "./dir/", Some("src/dir/index.ts")),
            // A folder's package.json.
            (main, "./pkg", Some("src/pkg/lib/main.d.ts")),
            // A `.js` path names its `.ts` first, and the `.js` itself without one.
            (main, "./esm.js", Some("src/esm.ts")),
            (main, "./plain.js", Some("src/plain.js")),
            (main, "./data.json", Some("src/data.json")),
            (main, "./styles.css", Some("src/styles.css")),
            (main, "./App.vue", Some("src/App.vue")),
            (main, "./vite.config", Some("src/vite.config.ts")),
            // A query is not on disk.
            (main, "./styles.css?inline", Some("src/styles.css")),
            // Folders without an index, and what is not there.
            (main, ".", None),
            (main, "./texts", None),
            (main, "./nope", None),
            (main, "react", None),
            (main, "@/foo", None),
        ],
    );
}

#[test]
fn tsconfig_paths_extends_and_references() {
    let project = Project::new("tsconfig");
    project
        .files(&[
            "web/app/page.tsx",
            "web/lib/api.ts",
            "base/src/main.ts",
            "base/src/util/x.ts",
            "base/src/settings/index.ts",
            "base/src/lib/y.ts",
            "ext/main.ts",
            "ext/app/z.ts",
            "admin/src/main.ts",
            "admin/src/stores/user.ts",
            "js/main.js",
            "js/lib/w.js",
        ])
        // A config with comments and trailing commas, `paths` without `baseUrl`.
        .file(
            "web/tsconfig.json",
            "{\n  // Next.js\n  \"compilerOptions\": {\n    \"paths\": { \"@/*\": [\"./*\"], },\n  },\n}\n",
        )
        // `baseUrl` and two substitutions, the first one missing.
        .file(
            "base/tsconfig.json",
            "{ \"compilerOptions\": { \"baseUrl\": \"src\", \"paths\": { \"~/*\": [\"missing/*\", \"*\"], \"config\": [\"settings/index.ts\"] } } }",
        )
        // Through `extends`.
        .file(
            "ext/tsconfig.base.json",
            "{ \"compilerOptions\": { \"paths\": { \"#app/*\": [\"./app/*\"] } } }",
        )
        .file("ext/tsconfig.json", "{ \"extends\": \"./tsconfig.base.json\" }")
        // A Vite-style `admin/` layout: no files of its own, only `references`.
        .file(
            "admin/tsconfig.json",
            "{ \"files\": [], \"references\": [{ \"path\": \"./tsconfig.app.json\" }, { \"path\": \"./tsconfig.node.json\" }] }",
        )
        .file(
            "admin/tsconfig.app.json",
            "{ \"compilerOptions\": { \"baseUrl\": \".\", \"paths\": { \"@/*\": [\"./src/*\"] } } }",
        )
        .file("admin/tsconfig.node.json", "{ \"compilerOptions\": {} }")
        // jsconfig.json for JavaScript.
        .file(
            "js/jsconfig.json",
            "{ \"compilerOptions\": { \"paths\": { \"@lib/*\": [\"lib/*\"] } } }",
        );
    project.leads(
        K::Module,
        &[
            ("web/app/page.tsx", "@/lib/api", Some("web/lib/api.ts")),
            ("base/src/main.ts", "~/util/x", Some("base/src/util/x.ts")),
            // An exact pattern, and a path from `baseUrl`.
            (
                "base/src/main.ts",
                "config",
                Some("base/src/settings/index.ts"),
            ),
            ("base/src/main.ts", "lib/y", Some("base/src/lib/y.ts")),
            ("ext/main.ts", "#app/z", Some("ext/app/z.ts")),
            (
                "admin/src/main.ts",
                "@/stores/user",
                Some("admin/src/stores/user.ts"),
            ),
            ("js/main.js", "@lib/w", Some("js/lib/w.js")),
        ],
    );
}

#[test]
fn packages_types_first() {
    let project = Project::new("packages");
    project
        .files(&[
            "src/main.ts",
            "packages/app/src/deep/file.ts",
            "node_modules/react/index.d.ts",
            "node_modules/react/index.js",
            "node_modules/lodash/lodash.js",
            "node_modules/@types/lodash/index.d.ts",
            "node_modules/@scope/pkg/main.js",
            "node_modules/@types/scope__pkg/index.d.ts",
            "node_modules/untyped/lib/index.js",
            "node_modules/modern/dist/index.d.mts",
            "node_modules/modern/dist/index.mjs",
            "node_modules/modern/dist/sub.d.ts",
            "node_modules/modern/dist/icons/star.js",
            "node_modules/modern/dist/icons/star.d.ts",
            "node_modules/plainsub/utils/fmt.js",
            "node_modules/@types/node/index.d.ts",
            "node_modules/@types/node/fs.d.ts",
            "node_modules/@types/node/fs/promises.d.ts",
        ])
        .file(
            "node_modules/react/package.json",
            "{ \"name\": \"react\", \"types\": \"index.d.ts\", \"main\": \"index.js\" }",
        )
        .file("node_modules/lodash/package.json", "{ \"main\": \"lodash.js\" }")
        .file("node_modules/@types/lodash/package.json", "{}")
        .file("node_modules/@scope/pkg/package.json", "{ \"main\": \"main.js\" }")
        .file("node_modules/untyped/package.json", "{ \"main\": \"lib/index.js\" }")
        .file(
            "node_modules/modern/package.json",
            r#"{ "exports": { ".": { "import": { "types": "./dist/index.d.mts", "default": "./dist/index.mjs" }, "require": "./dist/index.cjs" }, "./sub": { "types": "./dist/sub.d.ts", "default": "./dist/sub.js" }, "./icons/*": "./dist/icons/*.js" }, "types": "./wrong.d.ts" }"#,
        )
        .file("node_modules/plainsub/package.json", "{}")
        .file(
            "node_modules/@types/node/package.json",
            "{ \"types\": \"index.d.ts\" }",
        );
    let main = "src/main.ts";
    let fs = Some("node_modules/@types/node/fs.d.ts");
    let promises = Some("node_modules/@types/node/fs/promises.d.ts");
    project.leads(
        K::Module,
        &[
            (main, "react", Some("node_modules/react/index.d.ts")),
            (
                main,
                "lodash",
                Some("node_modules/@types/lodash/index.d.ts"),
            ),
            (
                main,
                "@scope/pkg",
                Some("node_modules/@types/scope__pkg/index.d.ts"),
            ),
            (main, "untyped", Some("node_modules/untyped/lib/index.js")),
            (main, "modern", Some("node_modules/modern/dist/index.d.mts")),
            (
                main,
                "modern/sub",
                Some("node_modules/modern/dist/sub.d.ts"),
            ),
            (
                main,
                "modern/icons/star",
                Some("node_modules/modern/dist/icons/star.d.ts"),
            ),
            (
                main,
                "plainsub/utils/fmt",
                Some("node_modules/plainsub/utils/fmt.js"),
            ),
            // `node_modules` from the file's folder up.
            (
                "packages/app/src/deep/file.ts",
                "react",
                Some("node_modules/react/index.d.ts"),
            ),
            // Node's own modules, in its types.
            (main, "node:fs", fs),
            (main, "fs", fs),
            (main, "node:fs/promises", promises),
            (main, "fs/promises", promises),
        ],
    );

    // Without its types, Node's modules lead nowhere.
    let bare = Project::new("packages-bare");
    bare.files(&[main]);
    bare.leads(K::Module, &[(main, "node:fs", None), (main, "fs", None)]);
}

#[test]
fn css_and_html_paths() {
    let project = Project::new("styles");
    project.files(&[
        "src/a.css",
        "src/base.css",
        "src/img/x.png",
        "public/logo.svg",
        "src/b.scss",
        "src/_parts.scss",
        "src/theme/_index.scss",
        "src/c.less",
        "src/vars.less",
        "node_modules/pkg/x.css",
        "index.html",
        "src/main.ts",
    ]);
    project.leads(
        K::Css,
        &[
            ("src/a.css", "./base.css", Some("src/base.css")),
            ("src/a.css", "img/x.png", Some("src/img/x.png")),
            ("src/a.css", "/public/logo.svg", Some("public/logo.svg")),
            ("src/b.scss", "parts", Some("src/_parts.scss")),
            ("src/b.scss", "theme", Some("src/theme/_index.scss")),
            ("src/c.less", "vars", Some("src/vars.less")),
            ("src/a.css", "~pkg/x.css", Some("node_modules/pkg/x.css")),
            ("src/a.css", "./nope.css", None),
        ],
    );
    project.leads(
        K::Html,
        &[
            ("index.html", "src/a.css", Some("src/a.css")),
            ("index.html", "/src/main.ts", Some("src/main.ts")),
            ("src/page.html", "./img/x.png", Some("src/img/x.png")),
            ("index.html", "//cdn.example/x.js", None),
            ("index.html", "nope.png", None),
            // A folder is not a file.
            ("index.html", "src", None),
        ],
    );
}
