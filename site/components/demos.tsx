// The native scenes in glint-shot supply the examples. Keep the same parts as
// the editor so a change of task can move its code and its diff independently.
import { cache } from "react";
import { demoTasks, tasks, type DemoTask } from "@/lib/demo-tasks";
import { turns } from "@/lib/demo-work";
import type { Strings } from "@/lib/content";
import { KbdGroup } from "./ui/kbd";
import { ACCENTS } from "@/lib/look";
import { keysFor, shownSystem, type System } from "@/lib/os";
import { agentMark, conversation, fileRow, tabs, Code, codeLine, Line, TitleBar } from "./window";

type Props = { system: System; s: Strings; ru: boolean };
type Children = { children: React.ReactNode };

function Window({ system, label, tools = false, children }: Children & {
  system: System; label: string; tools?: boolean;
}) {
  return (
    <div className={`win demo sys-${shownSystem(system)}`} dir="ltr" data-picture="" role="group" aria-label={label}>
      <TitleBar system={system} tools={tools} />
      {children}
    </div>
  );
}

/** Whose turn it is, on a card: yours is filled in, an agent's has a frame, a waiting one a dashed one. */
const chip = (kind: "you" | "agent" | "none", text: string, mark?: React.ReactNode) => (
  <span className={`chipt ${kind}`}>{mark}{text}</span>
);

/** The board of a project's tasks, and the open one beside it. The three tasks of the other
 * examples are cards to pick; the rest show what else the columns hold. */
export function WorkDemo({ system, s, ru }: Props) {
  const l = ru ? 1 : 0;
  const stories = demoTasks(ru);
  const story = (id: DemoTask["id"]) => {
    const task = stories.find((t) => t.id === id)!;
    return (
      <label key={id} className="card pick">
        <input className="vh" type="radio" name="work" value={id} id={`work-${id}`} defaultChecked={id === "glide"} />
        <small>{turns[id].number}</small>
        {task.title}
        {id === "wrap" ? chip("agent", turns[id].turn[l], agentMark(task)) : chip("you", turns[id].turn[l])}
      </label>
    );
  };
  const card = (number: string, title: string, turn?: React.ReactNode) => (
    <div key={number} className="card"><small>{number}</small>{title}{turn}</div>
  );
  const column = (name: React.ReactNode, ...cards: React.ReactNode[]) => (
    <div><div className="sc-l">{name}</div>{cards}</div>
  );
  const here = {
    mac: ["This Mac", "Этот Mac"], windows: ["This PC", "Этот ПК"], linux: ["This computer", "Этот компьютер"],
  }[shownSystem(system)][l];
  return (
    <Window system={system} label={ru ? "Работа" : "Work"} tools>
      <div className="desk board">
        <div className="isl">
          <div className="tabs">
            <span className="tab">{ru ? "Список" : "List"}</span>
            <span className="tab on">{ru ? "Доска" : "Board"}</span>
            <span className="tab m">{ru ? "! Ждут вас 3" : "! Waiting for you 3"}</span>
            <span className="tab history">{ru ? "Агенты 2 / 2" : "Agents 2 / 2"}</span>
            <span className="w-fill" />
            <span className="mini history">{ru ? "+ Задача" : "+ Task"}</span>
          </div>
          <div className="cols" role="radiogroup" aria-label={s.work_label}>
            {column(ru ? "Входящие 1" : "Inbox 1",
              card("044", ru ? "Запоминай открытую панель" : "Remember the last open panel", chip("none", ru ? "Не начата" : "Not started")))}
            {column(ru ? "План 1" : "Plan 1",
              card("043", ru ? "Сокращай длинные пути" : "Show long paths in the middle", chip("you", ru ? "Вы: утвердить план" : "You: approve plan")))}
            {column(ru ? "В работе 3" : "In Progress 3", story("glide"), story("wrap"),
              card("040", ru ? "Убирай пробелы при сохранении" : "Trim spaces on save", chip("none", ru ? "В очереди · слоты 2/2" : "Queued · slots 2/2")))}
            {column(ru ? "Ревью 1" : "Review 1", story("config"))}
            {/* The app keeps this column folded into a strip until it is opened. */}
            {column(<>{ru ? "Готово · 4" : "Done · 4"}<small>{ru ? "за неделю" : "this week"}</small></>)}
          </div>
        </div>
        <div className="isl">
          {tabs(ru ? "Задача" : "Task")}
          {stories.map((task) => {
            const { number, stage, step, why, buttons, roles, machine } = turns[task.id];
            return (
              <div key={task.id} className={`alt alt-${task.id}`} role="img" aria-label={`${s.alt_work} ${task.title}. ${step[l]}.`}>
                <div className="chat">
                  <div><b>{task.title}</b><small>{`${number} · ${stage[l]}`}</small><small>{`main ← ${task.branch}`}</small></div>
                  <div className="perm">
                    <span className="perm-q">{step[l]}</span>
                    {why[l]}
                    <div className="perm-b">
                      {buttons.map((button, i) => <span key={i} className={i ? "mini" : "mini go"}>{button[l]}</span>)}
                    </div>
                  </div>
                  <div>
                    <b>{ru ? "Роли" : "Roles"}</b>
                    {roles.map(([agent, state], i) => (
                      <div className="role" key={i}><small>{(ru ? ["План", "Сборка", "Ревью"] : ["Plan", "Build", "Review"])[i]}</small>{agent}<small className="gs">{state[l]}</small></div>
                    ))}
                  </div>
                  <div><b>{ru ? "Где" : "Where"}</b><div className="role">{machine ?? here}</div></div>
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </Window>
  );
}

const indentOf = (line: string) => line.search(/\S/);

/** The two lines a task adds, less the spaces its excerpt starts with. */
const edits = cache((task: DemoTask, cut: number) => {
  const { start } = task.review;
  const lines = task.text.split("\n");
  return task.review.notes.map((_, i) => (
    <div className="added" key={i}>{codeLine(lines[start - task.first + i].slice(cut), start + i)}</div>
  ));
});

function Task({ task, s, ru }: { task: DemoTask; s: Strings; ru: boolean }) {
  const lines = task.text.split("\n");
  const added = lines.slice(task.review.start - task.first).slice(0, 2);
  return (
    <div className={`task task-${task.id}`}>
      <div className="isl">
        <div className="alt alt-file" role="img" aria-label={s.alt_workspace_file + " · " + task.file}>
          {tabs(task.short, task.file, true)}
          <Code text={task.text} start={task.first} current={task.line} />
          <div className="status">
            {`src / ${task.file}`}<span className="end">{`${task.line}:${lines[task.line - task.first].length + 1}`}</span>UTF-8 · Rust
          </div>
        </div>
        <div className="alt alt-island" role="img" aria-label={s.alt_workspace_chat + " · " + task.title + ". " + task.reply}>
          {tabs(task.short, task.file)}
          {conversation(task, ru)}
        </div>
      </div>
      <div className="isl changes">
        {tabs(ru ? "Изменения" : "Changes", ru ? "Файлы" : "Files")}
        <div className="row">{`main → ${task.branch}`}</div>
        <div className="perm-b">
          <span className="mini go">{ru ? "Влить в main" : "Merge into main"}</span>
          <span className="mini">Pull Request</span>
          <span className="mini">{ru ? "Найти проблемы" : "Find Issues"}</span>
        </div>
        <div className="sc-l">{ru ? `Изменено файлов ${task.files.length} ` : `${task.files.length} files changed `}<span className="plus">+2</span> <span className="minus">−1</span></div>
        {task.files.map((name, i) => fileRow(name, !i))}
        <div className="row dim">{ru ? "▾ Без изменений" : "▾ Unchanged lines"}</div>
        {edits(task, Math.min(...added.map(indentOf)))}
      </div>
    </div>
  );
}

/** Each chat owns its file and its branch's changes, even without hydration. */
export function ChatsDemo({ system, s, ru }: Props) {
  return (
    <Window system={system} label={ru ? "Чаты" : "Chats"} tools>
      <div className="desk">
        <div className="isl chats" role="radiogroup" aria-label={s.workspace_chat}>
          <div className="tabs"><span className="tab">{ru ? "Работа" : "Work"}</span><span className="tab on">{ru ? "Чаты" : "Chats"}</span><span className="tab">+</span></div>
          <div className="row dim">{ru ? "⌕ Поиск по чатам…" : "⌕ Search chats…"}</div>
          {demoTasks(ru).map(task => (
            <label key={task.id} className="pick">
              <input className="vh" type="radio" name="task" value={task.id} id={`task-${task.id}`} defaultChecked={task.id === "glide"} />
              <span className="row">
                {agentMark(task)}
                <span className="subject">{task.title}</span>
                <span className={task.color}>{`${task.mark} ${task.status}`}</span>
              </span>
              <span className="row dim d2">{`${task.project} · ${task.agent}`}</span>
            </label>
          ))}
          <div className="history">
            <div className="sc-l">{ru ? "Вчера" : "Yesterday"}</div>
            <div className="row dim"><span>✳</span>{ru ? "Настрой сборку релиза" : "Set up the release build"}<span className="gs">{ru ? "1 дн." : "1d"}</span></div>
            <div className="sc-l">{ru ? "За неделю" : "Previous 7 Days"}</div>
            <div className="row dim"><span>✳</span>{ru ? "Как мигает курсор?" : "Explain the caret blink"}<span className="gs">{ru ? "2 дн." : "2d"}</span></div>
          </div>
        </div>
        {demoTasks(ru).map(task => <Task key={task.id} task={task} s={s} ru={ru} />)}
      </div>
    </Window>
  );
}

/** How much of an account's limit is used, as the status bar shows it. */
const limit = (mark: React.ReactNode, used: number, profile = "") => (
  <span className="limit">
    {mark}
    <svg width="24" height="4" fill="currentColor" aria-hidden><rect width="24" height="4" rx="2" opacity=".3" /><rect width={used * .24} height="4" rx="2" /></svg>
    {`${used}% ${profile}`}
  </span>
);

/** The narrow chat island from the project window, over its status bar. */
export function ChatDemo({ system, s, ru }: Props) {
  return (
    <Window system={system} label={s.alt_agent}>
      {demoTasks(ru).map(task => (
        <div key={task.id} className={`story story-${task.id}`}>
          <div className="isl">
            {tabs(task.short, ru ? "Структура" : "Structure")}
            <div className="row">{agentMark(task)}{`${task.agent} · ${task.branch}`}</div>
            {conversation(task, ru)}
          </div>
        </div>
      ))}
      <div className="status">
        {limit(agentMark(tasks[0]), 62, ru ? "Личный" : "Personal")}
        {limit(agentMark(tasks[0]), 18, ru ? "Рабочий" : "Work")}
        {limit(agentMark(tasks[1]), 41)}
      </div>
    </Window>
  );
}

// The two reviews share both the context and the edits. Only the inline
// view has comments. The split view aligns the old line with two new ones.
function Review({ task, s, ru }: { task: DemoTask; s: Strings; ru: boolean }) {
  const { start, before, notes } = task.review;
  const lines = task.text.split("\n");
  const at = start - task.first;
  const first = Math.max(0, at - 3);
  const folded = task.first + first - 1;
  // Keep the shape of the code and drop what every line shares, so a phone has room for it.
  const cut = indentOf(lines[first]);
  const shown = (from: number, to: number | undefined, n: number) => lines.slice(from, to)
    .map((line, i) => ({ line, n: n + i })).filter(({ line }) => !line || indentOf(line) >= cut)
    .map(({ line, n }) => codeLine(line.slice(cut), n));
  const context = (
    <>
      {folded ? <div className="row sel">{ru ? `▾ Без изменений ${folded}` : `▾ ${folded} unchanged lines`}</div> : null}
      {shown(first, at, folded + 1)}
    </>
  );
  const removed = <div className="removed">{codeLine(" ".repeat(indentOf(lines[at]) - cut) + before, start)}</div>;
  const additions = edits(task, cut);
  const rest = (offset: number) => shown(at + 2, undefined, start + offset);
  const unchanged = rest(2);
  return (
    <>
      <div className="alt alt-inline" role="img" aria-label={s.alt_git.replace("element.rs", task.file)}>
        <div className="row">{ru ? "Индекс → Копия" : "Index → Working Tree"}<span className="gs">{ru ? "+2 −1 · В строке" : "+2 −1 · Inline"}</span></div>
        <div className="row added">{ru ? "✧ 2 комментария" : "✧ 2 comments"}<span className="w-fill" /><span className="mini go">{`${ru ? "Отправить в" : "Send to"} ${task.agent}`}</span></div>
        <div className="code">
          {context}{removed}
          {notes.map((note, i) => <div key={i}>{additions[i]}<div className="cm-in">{note}</div></div>)}
          {unchanged}
        </div>
      </div>
      <div className="alt alt-side" role="img" aria-label={s.alt_git_side.replace("element.rs", task.file)}>
        <div className="row">{ru ? "Индекс → Копия" : "Index → Working Tree"}<span className="gs">{ru ? "Рядом" : "Side by side"}</span></div>
        <div className="pair">
          <div className="code">{context}{removed}<div className="cl" aria-hidden>&nbsp;</div>{rest(1)}</div>
          <div className="code">{context}{additions}{unchanged}</div>
        </div>
      </div>
    </>
  );
}

/** A single task supplies both review layouts and the destination for comments. */
export function GitDemo({ system, s, ru }: Props) {
  return (
    <Window system={system} label={s.diff_switch}>
      <div className="desk git">
        {demoTasks(ru).map(task => (
          <div key={task.id} className={`story story-${task.id}`}>
            <div className="isl">
              {tabs(`Git ${task.files.length}`, ru ? "Файлы" : "Files")}
              <div className="row">{`⑂ ${task.branch}`}</div>
              <div className="cm-in">{ru ? "Коммит по " + keysFor("⌘Enter", system) : "Commit message, " + keysFor("⌘Enter", system) + " to commit"}</div>
              <div className="mini go cm-b">{ru ? "✓ Коммит 1" : "✓ Commit 1"}</div>
              <div className="sc-l">{ru ? "▾ В индексе 1" : "▾ Staged 1"}</div>
              {fileRow(task.files[1], false)}
              <div className="sc-l">{`▾ ${ru ? "Вне индекса" : "Unstaged"} ${task.files.length - 1}`}</div>
              {task.files.map((name, i) => i === 1 ? null : fileRow(name, !i))}
            </div>
            <div className="isl">
              {tabs(task.file + (ru ? " (Рабочая копия)" : " (Working Tree)"), task.branch)}
              <Review task={task} s={s} ru={ru} />
            </div>
          </div>
        ))}
      </div>
    </Window>
  );
}

const caret = `use glint_theme::{motion::*, px};

pub struct Caret {
    pub from: Point,
    pub to: Point,
    pub started: Instant,
}

impl Caret {
    pub fn place(&self) -> Point {
        let t = ease_out_cubic(self.age());
        // Between the two places.
        self.from.lerp(self.to, t)
    }
}`;

/** The line the suggestions complete, without its semicolon: the speed figure carries that away. */
const completed = 11;
const code = caret.split("\n")[completed - 1].trim().slice(0, -1);

/** Suggestions and the documentation panel sit over the source. */
export function LanguageDemo({ system, s, ru }: Props) {
  return (
    <Window system={system} label={s.lsp_switch}>
      <div className="isl language" data-code={code}>
        {tabs("caret.rs")}
        <Code text={caret} completion={completed} />
        <div className="alt alt-completion compl" role="img" aria-label={s.alt_lsp_completion}>
          <div className="ci sel"><span className="kind">ƒ</span>ease_out_cubic<em>(t: f32) → f32</em></div>
          <div className="ci"><span className="kind">ƒ</span>ease_in_out<em>(t: f32) → f32</em></div>
          <div className="ci"><span className="kind">S</span>EaseCurve</div>
          <div className="ci"><span className="kind">C</span>EASE_DURATION</div>
          <div className="compl-src">{ru ? "Быстрый старт и плавная остановка." : "Smooth deceleration toward the end: a fast start, a soft stop."}</div>
        </div>
        <div className="alt alt-hover compl" role="img" aria-label={s.alt_lsp_hover}>
          <div className="ci sel"><span className="k">pub fn </span>place(&amp;self) → Point</div>
          <div className="compl-src">{ru ? "Возвращает текущую позицию курсора." : "Returns the current point along the caret’s path."}</div>
        </div>
        <div className="alt alt-references compl" role="img" aria-label={s.alt_lsp_references}>
          <div className="ci">{ru ? "Caret · 2 ссылки" : "Caret · 2 references"}</div>
          <div className="ci sel">caret.rs<em>9 · impl Caret</em></div>
          <div className="ci">element.rs<em>18 · caret: &amp;Caret</em></div>
          <Line n={9}><span className="k">impl</span> Caret {"{"}</Line>
        </div>
        <div className="alt alt-rename compl" role="img" aria-label={s.alt_lsp_rename}>
          <div className="ci">{ru ? "Переименовать Caret" : "Rename Caret"}</div>
          <div className="ci sel">EditorCaret<span className="caret" /></div>
          <div className="compl-src">{ru ? "Enter — переименовать · Esc — отменить" : "Enter to rename · Esc to cancel"}</div>
        </div>
        <div className="alt alt-quick-fix compl" role="img" aria-label={s.alt_lsp_quick_fix}>
          <div className="ci sel">{ru ? "Убрать неиспользуемый импорт" : "Remove unused import"}</div>
          <div className="ci">{ru ? "Разрешить лишние импорты" : "Allow unused imports"}</div>
          <div className="compl-src">rust-analyzer</div>
        </div>
      </div>
    </Window>
  );
}

/** The three command palette modes share their frame and backdrop. */
export function PaletteDemo({ system, s, ru }: Props) {
  const wrap = tasks[1];
  const all = ru ? "Все" : "All";
  const actions = ru ? "Действия" : "Actions";
  const search = ru ? "Поиск" : "Search";
  const modes = [
    ["all", all, ru ? "Искать файлы, действия, инструменты и текст" : "Search files, actions, tools and text", [
      ["caret.rs", "glint-editor/src"], ["element.rs", "glint-editor/src"], ["Cargo.toml", "glint-editor"],
      ["README.md", ru ? "Файлы" : "Files"], ["DESIGN.md", "docs"],
    ]],
    ["actions", actions, ru ? "Поиск действий…" : "Search actions…", [
      [ru ? "Перейти к файлу" : "Go to File", "⌘P"], [ru ? "Найти в файлах" : "Find in Files", "⇧⌘F"], [ru ? "Открыть чат" : "Open Agent Chat", "⌘L"],
      [ru ? "Тема" : "Color Theme", "⌘K ⌘T"], [ru ? "Настройки" : "Open Settings", "⌘,"],
    ]],
    ["search", search, "Caret", [
      ["caret.rs", ru ? "2 совпадения" : "2 matches"], ["pub struct Caret {", "3"], ["impl Caret {", "9"],
      ["element.rs", ru ? "1 совпадение" : "1 match"], ["for caret in &layout.carets {", "18"],
    ]],
  ] as const;
  return (
    <Window system={system} label={s.pop_switch}>
      <div className="isl palette">
        <Code text={wrap.text} start={wrap.first} />
        {modes.map(([id, title, prompt, items]) => (
          <div className={`alt alt-${id} compl`} key={id} role="img" aria-label={s[`alt_popup_${id}`]}>
            <div className="tabs">
              {[all, ru ? "Переход" : "Go to", actions, ru ? "Инструменты" : "Tools", search].map(item => <span key={item} className={item === title ? "tab on" : "tab"}>{item}</span>)}
            </div>
            <div className="row">{`⌕ ${prompt}`}</div>
            <div className="sc-l">{ru
              ? { all: "Недавние", actions: "Команды", search: "2 файла" }[id]
              : { all: "Recent", actions: "Commands", search: "2 files" }[id]}</div>
            {items.map(([label, hint], i) => (
              <div className={i === 0 ? "row sel" : "row"} key={label}>
                {id === "actions" ? <span>✳</span> : null}
                {label}<span className="gs">{id === "actions" ? <KbdGroup chord={hint} system={system} /> : hint}</span>
              </div>
            ))}
            {id === "all" ? <Code text={caret.split("\n").slice(2, 7).join("\n")} start={3} /> : null}
            <div className="status"><span className="end">{ru ? "↵ открыть · Esc закрыть" : "↵ open · Esc close"}</span></div>
          </div>
        ))}
      </div>
    </Window>
  );
}

/** The first-run import preview, including the settings that will apply. */
export function ImportDemo({ system, s, ru }: Props) {
  return (
    <Window system={system} label={s.alt_first_run}>
      <div className="isl chat">
        <b>{ru ? "Добро пожаловать в Glint" : "Welcome to Glint"}</b>
        <div className="perm-b">{ru ? "Тема " : "Look "}<span className="mini">{ru ? "Тёмная" : "Dark"}</span><span className="mini">{ru ? "Светлая" : "Light"}</span></div>
        <div className="perm-b">{ru ? "Акцент " : "Accent "}<span className="dotstrip">{ACCENTS.map(a => <i key={a} className={`sw-${a}`} />)}</span></div>
        <div className="perm-b">{ru ? "Палитра " : "Grays "}<span className="mini">Neutral</span><span className="mini">Stone</span><span className="mini">Zinc</span></div>
        <div className="perm-b">{ru ? "Стиль " : "Style "}<span className="mini">Vega</span><span className="mini">Nova</span><span className="mini">Maia</span></div>
        <b>{ru ? "Переходите из другого редактора?" : "Moving in from another editor?"}</b>
        <div className="pair">
          <div>
            <div className="perm">Visual Studio Code<span className="compl-src">settings.json · keybindings.json</span></div>
            {["Cursor", "Zed", "JetBrains", "Sublime Text"].map(name => <div className="row dim" key={name}>{name}</div>)}
          </div>
          <div className="steps">
            <div>
              {ru ? "✓ Сочетания клавиш\n✓ Настройки редактора\n✓ Настройки языков" : "✓ Keyboard shortcuts\n✓ Editor settings\n✓ Language settings"}
              <div className="sc-l">{ru ? "Будет применено 11" : "Applies 11"}</div>
              {"editor.fontSize = 14\neditor.tabSize = 2\neditor.formatOnSave = true"}
            </div>
          </div>
        </div>
        <div className="perm-b"><span className="mini go">{ru ? "Импорт из VS Code" : "Import from Visual Studio Code"}</span><span className="mini">{ru ? "С нуля" : "Start fresh"}</span></div>
      </div>
    </Window>
  );
}
