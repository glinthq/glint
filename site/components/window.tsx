// The Glint window, drawn in HTML and CSS: one element with role="img", no script, no canvas, and
// no image but the agent's mark. It shows only what Glint does today, with the title bar the
// visitor's system gets, in the look they pick.
import { cache, createElement, Fragment } from "react";
import { Menu } from "lucide-react";
import cursorDark from "@/brand/cursor-cube-dark.svg";
import cursorLight from "@/brand/cursor-cube-light.svg";
import openaiDark from "@/brand/openai-blossom-white.svg";
import openaiLight from "@/brand/openai-blossom-black.svg";
import { demoTasks, tasks, type DemoTask } from "@/lib/demo-tasks";
import controls from "@/brand/window-controls.svg";
import claude from "@/brand/claude-spark.svg";
import { shownSystem, type System } from "@/lib/os";

const icon = (id: string) => <svg key={id} width="14" height="14" aria-hidden><use href={controls.src + "#" + id} /></svg>;

function Tools({ icons }: { icons: string[] }) {
  return <span className="w-chip">{icons.map(icon)}</span>;
}

const leftTools = <Tools icons={["left", "bottom", "right", "tools", "agents"]} />;
const rightTools = <Tools icons={["bolt", "search", "bell", "gear"]} />;

/** Window controls and project title shared by the landing page examples. The hero's names the
 * branch too, since picking a task there switches it. */
export function TitleBar({ system, name = "glint", tools = false, branch = false }: {
  system: System;
  name?: string;
  tools?: boolean;
  branch?: boolean;
}) {
  return titleBar(shownSystem(system) === "mac", name, tools, branch);
}

const titleBar = cache((mac: boolean, name: string, tools: boolean, branch: boolean) => {
  return (
    <div className="w-title">
      {mac ? (
        <div className="w-dots"><i /><i /><i /></div>
      ) : <span className="ib"><Menu size={15} /></span>}
      {tools ? leftTools : null}
      <span className="w-name">
        {name}
        {branch ? <span className="w-chip">
          {icon("branch")}
          {tasks.map(t => <span key={t.id} className={`example ex-${t.id}`}>{t.branch}</span>)}
        </span> : null}
      </span>
      <span className="w-fill" />
      {tools ? rightTools : null}
      {mac ? null : <span className="wb"><span>−</span><span>□</span><span>×</span></span>}
    </div>
  );
});

/** The parts of a drawing, one after another. The server draws them once and nothing moves them, so they go
 * without keys: React would send one with every line and every word of the code. */
export const inOrder = (parts: React.ReactNode[]) => createElement(Fragment, null, ...parts);

export const Line = ({ n, cur, children }: { n: number; cur?: boolean; children?: React.ReactNode }) => (
  <div className={cur ? "cl cur" : "cl"}>
    <span className="ln">{n}</span>
    {children}
  </div>
);

// Only the small Rust vocabulary in the examples needs highlighting.
const tokens = /(\/\/.*|"[^"]*"|\b(?:use|pub|struct|impl|fn|let|mut|self|for|in|[A-Z]\w*|\w+(?=\())\b)/;

/** Show the selected lines of a Rust file in the editor. */
export function Code({ text, start = 1, current, completion }: { text: string; start?: number; current?: number; completion?: number }) {
  return <div className="code">{sourceLines(text, start, current, completion)}</div>;
}

function sourceLines(text: string, start: number, current?: number, completion?: number) {
  return inOrder(text.split("\n").map((line, i) => {
    const number = start + i;
    return sourceLine(line, number, current === number, completion === number);
  }));
}

// The same numbered lines appear in several illustrations. Reuse their
// elements so the server can send a single copy of each in the React tree.
const sourceLine = cache((line: string, n: number, current: boolean, completion: boolean) => (
  <Line n={n} cur={current}>
    {completion ? (
      <><span className="partial">{"        "}<span className="k">let</span> t = ea<span className="caret" /></span><span className="complete">{line}</span></>
    ) : inOrder(line.split(tokens).map((word, j, parts) => {
      if (j % 2 === 0) return word;
      const color = word.startsWith("//") ? "c" : /^[A-Z]/.test(word) ? "t"
        : word.startsWith('"') ? "n" : parts[j + 1]?.startsWith("(") ? "f" : "k";
      return createElement("span", { className: color }, word);
    }))}
    {current ? <span className="caret" /> : null}
  </Line>
));

/** One highlighted line of a diff, shared with the editors that show the same line. */
export const codeLine = (line: string, n: number) => sourceLine(line, n, false, false);

/** The application's agent marks adapt to the current appearance. */
export const agentMark = cache((task: DemoTask) => {
  if (task.id === "glide") return <img src={claude.src} width={15} height={15} alt="" />;
  const codex = task.id === "wrap";
  return (
    <span className={codex ? "agent-mark" : undefined}>
      <img className="l-only" src={codex ? openaiLight.src : cursorLight.src} width={codex ? 32 : 15} height={codex ? 32 : 15} alt="" />
      <img className="d-only" src={codex ? openaiDark.src : cursorDark.src} width={codex ? 32 : 15} height={codex ? 32 : 15} alt="" />
    </span>
  );
});

/** Keep the focusable controls outside the single window illustration. */
export function HeroTasks({ label, ru }: { label: string; ru: boolean }) {
  return (
    <div className="hero-tasks" dir="ltr" role="radiogroup" aria-label={label}>
      {demoTasks(ru).map(task => (
        <label key={task.id} className="pick">
          <input className="vh" type="radio" name="hero" value={task.id} id={`hero-${task.id}`} defaultChecked={task.id === "glide"} />
          {agentMark(task)}
          <span>
            <strong>{task.short}</strong>
            <small>{task.agent}<span className="branch">{` · ${task.branch}`}</span></small>
          </span>
          <span className={task.color}>{`${task.mark} ${task.status}`}</span>
        </label>
      ))}
    </div>
  );
}

function CompletionExample() {
  const task = tasks[0];
  return (
    <div className="code">
      {sourceLines(task.text.replace("line_height;", ""), task.first, task.line)}
      <div className="compl">
        <div className="ci sel">
          <span className="kind">F</span>line_height<em>Pixels</em>
        </div>
        <div className="ci">
          <span className="kind">F</span>caret<em>Hsla</em>
        </div>
        <div className="ci">
          <span className="kind">F</span>digit_width<em>Pixels</em>
        </div>
        <div className="ci">
          <span className="kind">F</span>font_size<em>Pixels</em>
        </div>
        <div className="compl-src">rust-analyzer</div>
      </div>
    </div>
  );
}

/** The project, chat and review tabs use the same compact chrome. */
export const tabs = cache((first: string, other?: string, second = false) => (
  <div className="tabs">
    {[first, other].map((name, i) => name ? (
      <span key={i} className={second === !!i ? "tab on" : "tab"}>
        {name.endsWith(".rs") ? <i className="rust" /> : null}
        <span className="subject">{name}</span>
      </span>
    ) : null)}
    <span className="tab">+</span>
  </div>
));

/** The modified files in the tree and both review panels. */
export const fileRow = cache((name: string, selected: boolean) => (
  <div className={selected ? "row sel" : "row"} key={name}>
    <i className="rust" />{name}<span className="gs m">M</span>
  </div>
));

const terminal = cache((task: DemoTask) => (
  <div className="term">
    <b>$</b>{` ${task.id === "glide" ? "cargo test -p glint-editor layout" : task.command}\n`}
    {task.id === "wrap" ? "running 1 test…" : <>test result: <b>ok</b>. {task.id === "glide" ? 12 : 18} passed; 0 failed</>}
  </div>
));

/** Reuse the same conversation in the hero, the chats and the agents' section. */
export const conversation = cache((task: DemoTask, ru: boolean) => {
  const glide = task.id === "glide";
  return (
    <>
      <div className="chat">
        <div className="bubble">{task.title}</div>
        <div className="steps">
          {`▸ ${ru ? "Изменён" : "Edited"} ${task.file} `}<span className="plus">+2</span> <span className="minus">−1</span>
        </div>
        {glide ? (
          <div className="perm">
            <span className="perm-q">{ru ? "Выполнить команду?" : "Run this command?"}</span>
            <span className="perm-cmd">{task.command}</span>
            <div className="perm-b">
              <span className="mini go">{ru ? "Разрешить" : "Allow"}</span>
              <span className="mini">{ru ? "Всегда" : "Always Allow"}</span>
              <span className="mini">{ru ? "Отказать" : "Deny"}</span>
            </div>
          </div>
        ) : terminal(task)}
        <span className="typing">{task.reply}</span>
      </div>
      <div className="composer">
        <span>{ru ? "Что изменить в коде?" : "Ask the agent to change your code…"}</span>
        <span className="mini">
          {glide ? agentMark(task) : null}{`${task.agent} ▾`}
        </span>
      </div>
    </>
  );
});

/** A file, the corresponding conversation and the terminal on one branch. */
function Project({ task, ru }: { task: DemoTask; ru: boolean }) {
  const glide = task.id === "glide";
  const line = task.line;
  const column = glide ? 31 : task.text.split("\n")[line - task.first].length + 1;
  return (
    <div className={`example ex-${task.id}`} data-project={task.id}>
      <div className="w-body">
        <div className="isl w-files">
          {tabs(ru ? "Файлы" : "Files")}
          <div className="row dim">▾ crates</div>
          <div className="row dim d1">{task.id === "config" ? "▾ glint-settings" : "▾ glint-editor"}</div>
          <div className="row dim d2">▾ src</div>
          <div className="d3">{task.files.map((name, i) => fileRow(name, !i))}</div>
          <div className="row dim d1">▸ glint-text</div>
          <div className="row dim d1">▸ glint-syntax</div>
          <div className="row dim">Cargo.toml</div>
        </div>
        <div className="isl">
          {tabs(task.file, task.files[1])}
          {glide ? <CompletionExample /> : <Code text={task.text} start={task.first} current={task.line} />}
        </div>
        <div className="isl w-agent">
          {tabs(task.short, ru ? "Структура" : "Structure")}
          {conversation(task, ru)}
        </div>
        <div className="isl w-term">
          {tabs(ru ? "Терминал" : "Terminal")}
          {terminal(task)}
        </div>
      </div>
      <div className="status">
        <span>{task.branch}</span>
        <span className="st-x">✕ 0 ⚠ 0</span>
        <span className="st-x">● rust-analyzer</span>
        <span className="end">{ru ? `Стр. ${line}, ст. ${column}` : `Ln ${line}, Col ${column}`}</span>
        <span className="st-x">rust</span>
      </div>
    </div>
  );
}

export function HeroWindow({ system, label, ru }: { system: System; label: string; ru: boolean }) {
  return (
    <div className={`win sys-${shownSystem(system)}`} dir="ltr" role="img" aria-label={label} data-picture="">
      <TitleBar system={system} tools branch />
      {demoTasks(ru).map(task => <Project key={task.id} task={task} ru={ru} />)}
    </div>
  );
}

/** A piece of the window for "Make it yours": Source Control and an editor. */
export function LookWindow({ system, label, ru }: { system: System; label: string; ru: boolean }) {
  return (
    <div className={`win spm sys-${shownSystem(system)}`} dir="ltr" role="img" aria-label={label} data-picture="">
      <TitleBar system={system} />
      <div className="spm-body">
        <div className="isl">
          {tabs("Git 3", ru ? "Файлы" : "Files")}
          <div className="sc-l">{ru ? "ИЗМЕНЕНИЯ" : "CHANGES"}</div>
          <div className="row sel">
            <i className="rust" />element.rs<span className="gs m">M</span>
          </div>
          <div className="row">
            <i className="rust" />caret.rs<span className="gs u">U</span>
          </div>
          <div className="row">
            <i className="rust" />layout.rs<span className="gs m">M</span>
          </div>
          <span className="w-fill" />
          <div className="cm-in">{ru ? "Плавное движение курсора" : "Glide the caret to its new place"}</div>
          <div className="mini go cm-b">{ru ? "Коммит" : "Commit"}</div>
        </div>
        <div className="isl">
          {tabs("element.rs", "caret.rs")}
          <Code text={tasks[0].text.split("\n").slice(0, 7).join("\n")} start={tasks[0].first} current={18} />
        </div>
      </div>
    </div>
  );
}
