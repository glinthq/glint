import type { Play } from "./landing-motion";
import { keyArea, keycaps, swatches } from "./tour-layers";
import type { Track } from "./scroll-scenes";

function visible(root: Element, selector: string) {
  return [...root.querySelectorAll<HTMLElement>(selector)].find(el => el.offsetWidth);
}

function choreography(play: Play) {
  const cue = (target: Element, frames: Keyframe[], delay = 0, duration = 600) =>
    play(target, frames, duration, { delay, fill: "backwards" });
  // These examples are already readable during the gesture. Start
  // and end at the displayed pose so the pause never blanks a row.
  const start = (target: Element, emphasis: Keyframe, delay = 0, duration = 600) =>
    cue(target, [{}, { ...emphasis, offset: .4 }, {}], delay, duration);
  const trace = (target: Element, delay = 0) =>
    start(target, { transform: "translateX(4px)", opacity: .82 }, delay, 640);

  function review(view: Element) {
    view.querySelectorAll(".pair .code").forEach((column, i) => {
      start(column, { transform: "translateX(" + (i ? -5 : 5) + "px)" });
    });
    view.querySelectorAll(".removed .cl").forEach(row => {
      start(row, { opacity: .72, transform: "translateX(-4px)" }, 140);
    });
    view.querySelectorAll(".added .cl").forEach((row, i) => trace(row, 140 + i * 260));
    view.querySelectorAll(".cm-in").forEach((note, i) => {
      start(note, { transform: "translateY(-4px) scale(1.02)" }, 370 + i * 260, 700);
    });
    const count = view.querySelector(".row.added");
    if (count) start(count, { transform: "translateY(-3px)" }, 780);
  }

  function popup(view: Element, entering: boolean, life?: AbortSignal) {
    const palette = view.closest(".palette");
    if (palette) {
      const code = palette.querySelector(".code");
      if (code) cue(code, [
        {}, { opacity: .13, transform: "scale(.94)", offset: .33 }, {},
      ], 0, 1380);
    } else {
      const partial = view.parentElement?.querySelector(".partial .caret");
      if (partial && view.matches(".alt-completion")) {
        // Mask the two letters to the right of the caret while they type in.
        play(partial, [
          { transform: "translateX(-2ch)", boxShadow: "1ch 0 0 1ch var(--w-isl)" },
          { transform: "none", boxShadow: "1ch 0 0 1ch var(--w-isl)" },
        ], 230, { easing: "steps(2)" });
      }
      if (view.matches(".alt-rename,.alt-references")) {
        view.parentElement?.querySelectorAll(".code .t").forEach(word => {
          if (word.textContent === "Caret") {
            cue(word, [{}, { backgroundColor: "var(--glow)", color: "var(--brand-text)" }, {}], 90, 1100);
          }
        });
      }
    }
    const wait = palette && entering && life ? keycaps(palette, play, life) : 0;
    if (wait) {
      const folded = { transform: "perspective(900px) rotateX(28deg) translateY(56px) scale(.78)" };
      // A slow scroll can expose the top of the popup before the shortcut
      // fits. Fold the visible tab strip into the keys instead of cutting it.
      play(view, [
        { easing: "ease-out" },
        { ...folded, opacity: 0, offset: .14 },
        { ...folded, opacity: 0, offset: .48, easing: "cubic-bezier(.2,.75,.2,1)" },
        {},
      ], 1530, { easing: "linear" });
    } else {
      start(view, { transform: "translateY(-3px)" }, 0, 510);
    }
    view.querySelectorAll(".ci,.row,.compl-src").forEach((row, i) => {
      if (view.matches(".alt-rename") && i === 1) trace(row, 230);
      else start(row, { transform: "translateY(-3px)", opacity: .84 }, wait + 110 + i * 52, 460);
    });
  }

  function chat(chat: Element) {
    chat.querySelectorAll(":scope > div:not(.perm)").forEach((row, i) => {
      start(row, { transform: i === 0 ? "translateX(4px)" : "translateY(-4px)" }, i * 96, 520);
    });
  }

  function permission(box: Element) {
    start(box, { transform: "scale(1.02)" }, 240);
    const command = box.querySelector(".perm-cmd");
    if (command) trace(command, 380);
  }

  function transfer(pair: Element) {
    const file = pair.querySelector(".perm");
    const settings = pair.querySelector(".steps");
    if (!file || !settings) return;
    trace(file);
    start(settings, { transform: "translateY(-5px)" }, 250, 720);
    if (settings.firstElementChild) trace(settings.firstElementChild, 490);
  }

  return { start, trace, chat, permission, review, popup, transfer };
}

// The names stay readable while the list scrolls. Send one streak
// towards each label without making a second moving layer for its text.
function languages(list: Element, play: Play, signal: AbortSignal) {
  const area = list.getBoundingClientRect();
  const boxes = [...list.children].map(item => item.getBoundingClientRect());
  const span = 540;
  [...list.children].forEach((chip, i) => {
    const box = boxes[i];
    const x = (box.left + box.width / 2 - area.left) / area.width - .5;
    const reach = Math.abs(x) * 2;
    const seed = (i * 37 % 61) / 61;
    const delay = (box.top - area.top) * .66 + span * (.58 * reach + .09 * seed);
    const fromLeft = x < 0;
    const flight = (fromLeft ? -1 : 1) * (32 + Math.min(270, area.width * .32) * reach);
    const tail = document.createElement("span");
    tail.ariaHidden = "true";
    const side = fromLeft ? "right" : "left";
    // Keep delayed streaks hidden without applying all 61 transforms
    // and shadows on the first frame. Each flight supplies its opacity.
    Object.assign(tail.style, {
      opacity: "0",
      position: "absolute", [side]: "15%", top: "90%", height: "3px", borderRadius: "50%",
      width: Math.min(158, 36 + Math.abs(flight)) + "px",
      pointerEvents: "none", transformOrigin: fromLeft ? "right" : "left",
      background: `radial-gradient(ellipse 3% 48% at ${side},white,transparent),
        radial-gradient(ellipse 13% 24% at ${side},var(--a200),transparent),
        linear-gradient(to ${side},transparent,var(--a500) 74%,var(--brand-text) 95%,var(--foreground)) center / 100% 2px no-repeat`,
    });
    chip.append(tail);
    signal.addEventListener("abort", () => tail.remove(), { once: true });
    const travel = (fraction: number, scale: number) =>
      `translateX(${flight * fraction}px) scaleX(${scale})`;
    // Rasterize the glow with the streak. Only its transform and opacity change.
    const boxShadow = "0 0 7px var(--a400)";
    play(tail, [
      { opacity: 0, transform: travel(1, .15), boxShadow },
      { opacity: .85, transform: travel(.35, 1), boxShadow, offset: .42 },
      { opacity: .6, transform: travel(.05, .28), boxShadow, offset: .78 },
      { opacity: 0, transform: travel(0, 0), boxShadow },
    ], span * .6, { delay, easing: "linear", fill: "none" });
  });
}

// The panes stack on small screens. Each follows its own position so the
// open task can enter a full viewport after the board, and the diff after the chat.
function desks(page: HTMLElement, track: Track) {
  for (const pane of page.querySelectorAll(".cols,.board .alt,.chats,.task .alt,.task .changes")) {
    track(pane, play => {
      const list = pane.matches(".cols,.chats");
      const diff = pane.matches(".changes");
      const rows = list ? "label" : diff ? ".row,.added" : ".cl,.bubble,.perm,.composer,.role";
      const transform = list ? "translateX(5px)" : diff ? "translateY(-3px)" : "translateX(3px)";
      pane.querySelectorAll(rows).forEach((row, i) => {
        play(row, [{}, { opacity: .82, transform }, {}],
          list ? 620 : 410, { delay: i * (list ? 95 : diff ? 60 : 20) });
      });
      const addition = pane.querySelector(".added");
      if (addition) play(addition, [
        {}, { transform: "translateX(5px)" }, {},
      ], 640, { delay: 360 });
    });
  }
}

/** Each entrance has its own anchor since the phone layout can put
 * parts of the same illustration several screens apart. */
export function tourMotion(page: HTMLElement, track: Track, signal: AbortSignal, chosen: Set<Element>) {
  desks(page, track);
  const enter = (selector: string, scene: (actions: ReturnType<typeof choreography>, node: Element) => void) => {
    page.querySelectorAll(selector).forEach(node => track(node, play => scene(choreography(play), node)));
  };
  enter(".agents2 .chat", (a, node) => a.chat(node));
  enter(".agents2 .perm", (a, node) => a.permission(node));
  enter(".picker", (a, node) => {
    node.querySelectorAll(".mk").forEach((mark, i) =>
      a.start(mark, { transform: "rotate(-8deg) scale(1.1)" }, i * 105));
  });
  const chips = page.querySelector(".chips");
  if (chips) track(chips, (play, life) => languages(chips, play, life), .09);
  enter(".twocol .pair", (a, node) => a.transfer(node));
  const dots = page.querySelector(".dots-a");
  if (dots) track(dots, (play, life) => swatches(page, dots, play, life));
  enter(".spm .code", (a, node) => {
    node.querySelectorAll(".cl").forEach((line, i) =>
      a.start(line, { opacity: .8, transform: "translateX(4px)" }, 50 * i));
  });
  enter(".spec .cell", (a, node) => {
    const badge = node.querySelector(".state");
    if (badge) a.start(badge, { transform: "translateY(-3px)" });
  });

  for (const panel of page.querySelectorAll(".git,.language,.palette")) {
    const git = panel.matches(".git");
    // Git's window tilts independently of the rows. Only the figure
    // outside that transform is a reliable reference for the scroll.
    const anchor = git ? panel.closest(".frame") ?? panel : panel;
    const reset = track(anchor, (play, life, manual) => {
      const view = visible(panel, ".alt");
      if (!view) return;
      const actions = choreography(play);
      if (git) actions.review(view);
      else actions.popup(view, !manual, life);
    }, git ? .18 : panel.matches(".palette") ? keyArea(panel, signal) : .55);
    if (chosen.has(panel)) reset();
    panel.closest("section")?.addEventListener("change", reset, { signal });
  }
}
