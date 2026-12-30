// What the Work board and the open task say of the three example tasks. The words are the app's
// own, in its two languages: English, then Russian.
import type { DemoTask } from "./demo-tasks";

type Words = readonly [en: string, ru: string];
type Turn = {
  number: string;
  stage: Words;
  /** The card's chip: whose turn it is. */
  turn: Words;
  /** The open task's next step, why it is that step, and its buttons, the first one filled in. */
  step: Words;
  why: Words;
  buttons: readonly Words[];
  /** Who plans, builds and reviews, and how far each has come. */
  roles: readonly (readonly [agent: string, state: Words])[];
  /** Another computer that runs it; otherwise the visitor's own. */
  machine?: string;
};

const openChat: Words = ["Open Chat", "Открыть чат"];
const inProgress: Words = ["In Progress", "В работе"];
const review: Words = ["Review", "Ревью"];
const afterBuild: Words = ["next · after build", "следующий · после сборки"];
const done = (time: string): Words => ["done " + time, "готово " + time];

export const turns: Record<DemoTask["id"], Turn> = {
  glide: {
    number: "041",
    stage: inProgress,
    turn: ["You: answer Claude", "Вы: ответить Claude"],
    step: ["Your turn: Claude asks you", "Ваш ход: Claude спрашивает вас"],
    why: [
      "Its chat waits for an answer or a permission, and nothing moves until you give it.",
      "Его чат ждёт ответа или разрешения, и ничего не сдвинется, пока вы не ответите.",
    ],
    buttons: [openChat],
    roles: [["Claude", done("10:05")], ["Claude", ["waiting for you", "ждёт вас"]], ["Codex", afterBuild]],
  },
  wrap: {
    number: "042",
    stage: inProgress,
    turn: ["Codex · building 6m", "Codex · делает 6 мин"],
    step: ["Codex is building · 6m", "Codex делает задачу · 6 мин"],
    why: [
      "Its chat works on the task: open it to see each step. You get a notification when it needs you.",
      "Его чат работает над задачей: откройте его, чтобы видеть каждый шаг. Когда понадобитесь, придёт уведомление.",
    ],
    buttons: [openChat, ["Stop", "Остановить"]],
    roles: [["Claude", done("10:20")], ["Codex", ["working 6m", "работает 6 мин"]], ["Claude", afterBuild]],
    machine: "Home PC",
  },
  config: {
    number: "038",
    stage: review,
    turn: ["You: merge", "Вы: влить"],
    step: ["Your turn: merge", "Ваш ход: влейте"],
    why: ["Nothing is open: it is ready to merge.", "Открытых замечаний нет: можно вливать."],
    buttons: [["Merge into main", "Влить в main"], ["Send Back…", "Вернуть…"]],
    roles: [["Claude", done("9:10")], ["Cursor", done("9:42")], ["Codex", done("9:51")]],
  },
};
