// The editor, conversations and Git review are views of the same example files.
const element = `impl EditorElement {
    /// Moves each caret toward its new place.
    fn paint_carets(&mut self, layout: &LayoutState) {
        for caret in &layout.carets {
            let t = caret.glide.progress(now);
            let at = caret.from.lerp(caret.to, t);
            let h = self.style.line_height;
            window.paint_quad(fill(Bounds::new(at, size(px(2.0), h))));
        }
    }
}`;

/** The illustrations share these excerpts. All line numbers, including
 * the first line of each change, refer to the original file. */
export const tasks = [
  {
    id: "glide", title: "Make the caret glide on wrapped lines", project: "glint",
    agent: "Claude Code", branch: "caret-glide", short: "Glide the caret",
    command: "cargo test -p glint-editor caret",
    review: {
      start: 18, before: "let at = caret.to;",
      notes: ["Clamp progress after a long frame?", "Skip the glide with Reduce Motion."],
    },
    status: "Needs you", mark: "!", color: "gs m", file: "element.rs", first: 14, text: element, line: 20,
    files: ["element.rs", "caret.rs", "tokens.rs"],
    reply: "Run the caret tests?",
  },
  {
    id: "wrap", title: "Add a test for word wrap", project: "glint",
    agent: "Codex", branch: "word-wrap", short: "Test word wrap",
    command: "cargo test -p glint-editor wrap",
    review: {
      start: 7, before: 'assert_eq!(rows.len(), 3);',
      notes: ["Check the exact column limit too.", "Add a case with two spaces?"],
    },
    status: "Working", mark: "◌", color: "gs", file: "wrap.rs", first: 1, line: 6,
    text: `use crate::layout::wrap;

#[test]
fn wraps_at_word_boundary() {
    let text = "one two three";
    let rows = wrap(text, 7);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], "one two");
    assert_eq!(rows[1], "three");
}`,
    files: ["wrap.rs", "layout.rs"],
    reply: "Checking the exact column limit…",
  },
  {
    id: "config", title: "Rename the config loader", project: "glint",
    agent: "Cursor", branch: "config-loader", short: "Rename loader",
    command: "cargo test -p glint-settings config",
    review: {
      start: 4, before: "pub fn read(path: &Path) -> io::Result<Self> {",
      notes: ["Update the example in the docs.", "Include the path in the error?"],
    },
    status: "Unseen", mark: "●", color: "gs u", file: "config.rs", first: 1, line: 5,
    text: `use std::{fs, io, path::Path};

impl Config {
    pub fn load(path: &Path) -> io::Result<Self> {
        let source = fs::read_to_string(path)?;
        Self::parse(&source)
    }
}`,
    files: ["config.rs", "lib.rs"],
    reply: "Renamed both callers. All 18 tests passed.",
  },
] as const;

// Keep commands, source and terminal output verbatim, as in the app.
const russian = {
  glide: {
    title: "Сгладь ход курсора при переносе", short: "Ход курсора",
    status: "Ждёт вас", reply: "Запустить тесты курсора?",
    notes: ["А если кадр задержится?", "Учти режим «Уменьшение движения»."],
  },
  wrap: {
    title: "Добавь тест переноса слов", short: "Тест переноса",
    status: "Работает", reply: "Проверяю границу строки…",
    notes: ["Проверь и точную границу строки.", "Добавим случай с двумя пробелами?"],
  },
  config: {
    title: "Переименуй загрузчик настроек", short: "Загрузчик",
    status: "Не просмотрен", reply: "Обновил оба вызова. 18 тестов прошли.",
    notes: ["Обнови пример в README.", "Показать путь при ошибке?"],
  },
} as const;

const translated = tasks.map(task => {
  const { notes, ...copy } = russian[task.id];
  return { ...task, ...copy, review: { ...task.review, notes } };
});

export type DemoTask = typeof tasks[number] | typeof translated[number];

/** All views of a task share its localized conversation and review. */
export function demoTasks(ru: boolean): readonly DemoTask[] {
  return ru ? translated : tasks;
}
