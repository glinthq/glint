//! Asks the real tools what the tests have from stand-ins: `tsc` prints what was recorded, ESLint
//! offers its fix, its rule's suggestions and page, and Prettier formats the text it is given. Run
//! it when `fixtures/tools` moves to other versions of them:
//!
//! ```text
//! (cd fixtures/tools && npm ci --ignore-scripts)
//! cargo run -p glint-lint --example real_tools
//! ```

use std::path::Path;

use glint_lint::prettier::{self, FormatOptions};
use glint_lint::{Cancel, Found, Linter, Places, QuickFixAction, QuickFixOptions, Severity};
use glint_platform::Platform;
use glint_platform::timing::HANG_GUARD;

fn main() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tools = here.join("../../fixtures/tools");
    let programs = tools.join("node_modules/.bin");
    assert!(
        programs.exists(),
        "run `npm ci --ignore-scripts` in fixtures/tools first"
    );
    // The tools, then the system's own `PATH` (Node.js).
    let system = std::env::var_os("PATH").unwrap_or_default();
    let path = std::iter::once(programs).chain(std::env::split_paths(&system));
    let places = Places {
        tools: Default::default(),
        path: Some(std::env::join_paths(path).expect("a PATH")),
    };
    let linter = |linter: Linter, file: &Path, project: &Path| -> Found {
        glint_lint::linters(file, project, &places)
            .found
            .into_iter()
            .find(|found| found.linter == linter)
            .expect("found")
    };

    let project = here.join("tests/fixtures/typescript/project");
    let findings = linter(Linter::TypeScript, &project.join("src/errors.ts"), &project)
        .lint_project(&Cancel::default())
        .expect("tsc ran");
    let mut printed = String::new();
    for found in findings {
        assert_eq!(found.severity, Severity::Error);
        let file = found.path.strip_prefix(&project).unwrap_or(&found.path);
        printed += &format!(
            "{}({},{}): error {}: {}\n",
            file.display().to_string().replace('\\', "/"),
            found.start.line + 1,
            found.start.column + 1,
            found.code.unwrap_or_default(),
            found.message
        );
    }
    let recorded = include_str!("../tests/fixtures/typescript/tsc-6.0.3.txt");
    assert_eq!(printed, recorded.replace("\r\n", "\n"));
    println!("tsc: as recorded");

    let project = glint_platform::temp::run_dir("glint-lint-real-tools");
    std::fs::create_dir_all(&project).expect("a folder");
    let config = format!(
        "import {{ createRequire }} from \"node:module\";\n\
         const tools = createRequire({:?});\n\
         const js = tools(\"@eslint/js\");\n\
         const tseslint = tools(\"typescript-eslint\");\n\
         export default tseslint.config(js.configs.recommended, \
         ...tseslint.configs.recommended);\n",
        tools.join("package.json")
    );
    std::fs::write(project.join("eslint.config.mjs"), config).expect("a configuration");
    let file = project.join("app.ts");
    let text = "let a: any = 1;\nexport const b = a;\n";
    let eslint = linter(Linter::Eslint, &file, &project);
    let report = eslint
        .lint_with_fixes(&file, Some(text), &Cancel::default())
        .expect("ESLint ran");
    let rows = report.quick_fixes(&file, text, 0..=0, 0, &QuickFixOptions::default());
    let action = |title: &str| {
        let row = rows.iter().find(|row| row.title.starts_with(title));
        row.unwrap_or_else(|| panic!("no {title} in {rows:?}"))
            .action
            .clone()
    };
    for (title, line) in [
        ("Fix this prefer-const problem", "const a: any = 1;"),
        ("Use `unknown` instead", "let a: unknown = 1;"),
    ] {
        let QuickFixAction::Edit(edits) = action(title) else {
            panic!("an edit: {title}");
        };
        let mut fixed = text.to_owned();
        for edit in edits.iter().rev() {
            fixed.replace_range(edit.range.clone(), &edit.text);
        }
        assert_eq!(fixed.lines().next(), Some(line));
    }
    assert_eq!(
        action("Show documentation for @typescript-eslint/no-explicit-any"),
        QuickFixAction::Open("https://typescript-eslint.io/rules/no-explicit-any".into())
    );
    assert_eq!(
        eslint.fix(&file, text, &Cancel::default()),
        Ok(Some("const a: any = 1;\nexport const b = a;\n".into()))
    );
    println!("ESLint: its fixes, suggestions and pages");

    let formatted = prettier::find(&file, &project, None, &places, Platform::native())
        .expect("found")
        .format(
            &file,
            "const   a={b:1}\n",
            &FormatOptions::default(),
            HANG_GUARD,
            &Cancel::default(),
        );
    assert_eq!(formatted, Ok("const a = { b: 1 };\n".into()));
    println!("Prettier: the text it was given");
    std::fs::remove_dir_all(&project).ok();
}
