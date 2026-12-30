import { isTask } from "./task-choice";
import { scrollScenes, sequence, tourDepth, type Track } from "./scroll-scenes";
import { carrySign, speedScene } from "./speed-scene";

// The still page is the original server render. The effects borrow its elements while
// the page is mounted and motion is allowed. Nothing here handles scrolling for the user.
const ease = "cubic-bezier(.2,.75,.2,1)";

function effects(signal: AbortSignal) {
  const active = new Set<Animation>();
  signal.addEventListener("abort", () => {
    for (const animation of active) animation.cancel();
  });
  return (target: Element, frames: Keyframe[], duration: number, timing: KeyframeAnimationOptions = {}) => {
    const animation = target.animate(frames, { duration, easing: ease, ...timing });
    active.add(animation);
    animation.oncancel = animation.onfinish = () => active.delete(animation);
    return animation;
  };
}

/** Starts an effect that ends when the visitor turns motion off. */
export type Play = ReturnType<typeof effects>;

function light(parent: HTMLElement, style: Partial<CSSStyleDeclaration>) {
  const layer = document.createElement("span");
  layer.ariaHidden = "true";
  Object.assign(layer.style, { position: "absolute", pointerEvents: "none" }, style);
  parent.append(layer);
  return layer;
}

// Keep one set of glyphs. A moving copy inside a text clip can also
// contribute to the clip, leaving stray letters above the first line.
function ink(at: string): Keyframe {
  return {
    backgroundImage: `linear-gradient(111deg,var(--foreground) 35%,var(--brand-text) 45%,light-dark(var(--a800),var(--a200)) 49%,var(--brand-text) 52%,var(--foreground) 64%)`,
    backgroundSize: "275% 100%",
    backgroundPosition: at + " 50%",
    backgroundClip: "text",
    color: "transparent",
  };
}

function glint(parent: HTMLElement, x: number, y: number, play: Play, signal: AbortSignal) {
  const spark = light(parent, {
    width: "84px", height: "84px", left: x - 42 + "px", top: y - 42 + "px", zIndex: "11",
    background: `radial-gradient(ellipse 49% 2%,white,transparent),radial-gradient(ellipse 2% 46%,white,transparent),
      radial-gradient(closest-side,white 3%,var(--glow) 32%,transparent)`,
  });
  const pulse = play(spark, [
    { opacity: 0, transform: "scale(.1)" },
    { opacity: 1, transform: "rotate(16deg) scale(1)", offset: .48 },
    { opacity: 0, transform: "rotate(58deg) scale(.3)" },
  ], 1720, { easing: "ease-in-out", fill: "both" });
  pulse.addEventListener("finish", () => spark.remove());
  signal.addEventListener("abort", () => spark.remove(), { once: true });
}

function opening(page: HTMLElement, heading: HTMLElement, play: Play, signal: AbortSignal) {
  const gem = page.querySelector(".logo .gem-500");
  const win = page.querySelector<HTMLElement>(".stage .win");
  if (!gem || !win || heading.getBoundingClientRect().bottom <= 0) return;

  // Measure the actual gem. The floating menu changes width with the language,
  // the platform and the fonts. The light stays behind the text and the links.
  const origin = gem.getBoundingClientRect();
  const bounds = page.getBoundingClientRect();
  const x = origin.left - bounds.left + origin.width / 2;
  const y = origin.top - bounds.top;
  const radius = Math.ceil(Math.hypot(Math.min(page.clientWidth, 1320), win.getBoundingClientRect().top - origin.top));
  const source = light(page, { left: x + "px", top: y + "px", zIndex: "-1" });
  const fan = light(source, {
    // The rays are soft. Paint a half-size surface and let the compositor enlarge it.
    width: radius + "px", height: radius + "px", left: -radius / 2 + "px", top: -radius / 2 + "px", scale: "2",
    maskImage: "radial-gradient(closest-side,#000 7%,#0009 32%,transparent 77%)",
    background: `conic-gradient(from 142deg,transparent,var(--glow) 17deg,transparent 18deg,
      var(--glow) 25deg,transparent 26deg,var(--glow) 32deg,var(--glow) 41deg,transparent 42deg,
      var(--glow) 48deg,transparent 56deg,var(--glow) 60deg,transparent 72deg)`,
  });
  const prism = light(fan, {
    inset: "0", filter: "blur(2.5px)",
    background: `conic-gradient(from 151deg,transparent,var(--glow) 9deg,transparent 12deg,
      var(--glow) 19deg,var(--a400) 25deg,transparent 26deg,var(--glow) 36deg,
      transparent 41deg,var(--glow) 43deg,transparent 59deg)`,
  });
  glint(page, x, y, play, signal);
  const clear = () => source.remove();
  signal.addEventListener("abort", clear, { once: true });
  play(fan, [
    { opacity: 0, transform: "rotate(37deg)" },
    { opacity: .8, transform: "rotate(-8deg)", offset: .45 },
    { opacity: 0, transform: "rotate(-74deg)" },
  ], 2100, { easing: "ease-in-out" });
  play(prism, [{ transform: "rotate(-12deg)" }, { transform: "rotate(14deg)" }], 2100)
    .addEventListener("finish", clear);
  play(heading, [ink("100%"), ink("0%")], 1590, { delay: 230, easing: "ease-in-out" });
}

function footer(word: HTMLElement, track: Track) {
  track(word, (play, signal) => {
    // The dot of the i echoes the gem. Measure where it is across, because the
    // visitor's own serif may stand in for Merriweather.
    const text = word.firstChild;
    if (text instanceof Text && text.length >= 3) {
      const range = document.createRange();
      range.setStart(text, 2);
      range.setEnd(text, 3);
      const dot = range.getBoundingClientRect();
      const box = word.getBoundingClientRect();
      glint(word, dot.left - box.left + dot.width / 2, box.height * .18, play, signal);
    }
    play(word, [ink("100%"), ink("0%")], 1750, { easing: "ease-in-out" });
  }, .45);
}

// A short close-up when the window settles. The completion is only part of the
// illustration. Keep the original line and the server's accessible description.
function complete(editor: HTMLElement, play: Play, signal: AbortSignal) {
  const caret = editor.querySelector<HTMLElement>(".caret");
  const menu = editor.querySelector<HTMLElement>(".compl");
  const code = editor.querySelector<HTMLElement>(".code");
  if (!caret || !menu || !code) return;
  const rect = code.getBoundingClientRect();
  const start = (caret.getBoundingClientRect().left - rect.left) * code.offsetWidth / rect.width;
  const shift = Math.min(0, code.clientWidth - start - 115);
  const token = document.createElement("span");
  token.textContent = "line_height;";
  token.ariaHidden = "true";
  caret.before(token);
  signal.addEventListener("abort", () => token.remove(), { once: true });

  const slide = { transform: `translateX(${shift}px)` };
  play(code, [{}, { ...slide, offset: .24 }, { ...slide, offset: .79 }, {}], 2360, { easing: "linear" });
  const column = editor.closest(".win")?.querySelector(".status .end");
  if (column) {
    play(column, [{ opacity: 1 }, { opacity: 0, offset: .3 }, { opacity: 0, offset: .92 }, { opacity: 1 }],
      2360, { easing: "linear" });
  }
  play(menu, [
    { opacity: 1 }, { opacity: 1, offset: .26 },
    { opacity: 0, transform: "translateY(-5px)", offset: .31 },
    { opacity: 0, offset: .87 }, { opacity: 1 },
  ], 2360, { easing: "linear" });
  // The menu and caret move over the code. Changing their background
  // or blur here repaints the whole panel during the close-up.
  const selected = menu.querySelector(".sel");
  if (selected) play(selected, [{ opacity: 1 }, { opacity: .72 }, { opacity: 1 }], 950);
  // Keep the line box fixed. Reveal the text and advance the caret together.
  token.style.position = "absolute";
  const steps = [0, .3, .61, .79, .91, 1];
  const frames = (show: boolean) => steps.map(offset => {
    const typed = offset === .61 || offset === .79;
    return {
      offset, easing: offset === .3 ? "steps(12)" : "linear",
      ...(show ? { clipPath: typed ? "inset(0)" : "inset(0 100% 0 0)" }
        : { transform: typed ? "translateX(12ch)" : "none" }),
    };
  });
  play(token, frames(true), 2360, { easing: "linear" });
  play(caret, frames(false), 2360, { easing: "linear" });
}

function islands(win: HTMLElement, signal: AbortSignal) {
  const selected = win.parentElement?.querySelector<HTMLInputElement>('[name="hero"]:checked');
  const project = win.querySelector<HTMLElement>(`[data-project="${selected?.value}"]`);
  if (!project) return;
  const files = project.querySelector<HTMLElement>(".w-files");
  const editor = project.querySelector<HTMLElement>(".code")?.parentElement;
  const agent = project.querySelector<HTMLElement>(".w-agent");
  const terminal = project.querySelector<HTMLElement>(".w-term");
  if (!editor || !files || !agent || !terminal) return;
  const stage = win.parentElement;
  if (!stage) return;
  // The zoom follows the scroll. The two typing sequences have their own
  // clock so stopping on the close-up still completes the example.
  const reply = project.querySelector(".typing")?.animate(
    [{ clipPath: "inset(0 100% 0 0)" }, { clipPath: "inset(0)" }],
    { duration: 1850, easing: "steps(34)" });
  reply?.pause();
  let stop: (() => void) | undefined;
  const panels = [files, editor, agent, terminal];
  const offsets = [[-18, -4, -2, 0], [0, -12, 0, .055], [12, 1, 2, 0], [0, 18, 0, 0]];
  const streaks = panels.map(panel => {
    panel.style.position = "relative";
    return light(panel, {
      inset: "0", opacity: "0",
      background: "linear-gradient(110deg,transparent 34%,var(--glow) 48%,var(--a200) 50%,var(--glow) 52%,transparent 66%)",
    });
  });
  const chrome = win.querySelectorAll<HTMLElement>(".w-title,.status");
  let frame = 0;
  let raised = false;
  let focused = false;

  const settle = () => {
    if (focused) {
      editor.style.transform = editor.style.boxShadow = editor.style.zIndex = "";
      focused = false;
    }
    if (!raised) return;
    raised = false;
    for (const panel of panels) {
      panel.style.transform = panel.style.boxShadow = "";
    }
    for (const streak of streaks) streak.style.opacity = "0";
    for (const bar of chrome) bar.style.opacity = "";
    win.style.transform = win.style.overflow = "";
  };

  const rewind = () => {
    stop?.();
    stop = undefined;
    reply?.pause();
    if (reply) reply.currentTime = 0;
  };

  // Scroll distance, not time, sets the depth. Only read geometry while the
  // window is entering. Fast scrolling can skip directly to the resting frame.
  const draw = () => {
    frame = 0;
    const box = stage.getBoundingClientRect();
    const top = box.top;
    const start = Math.min(innerHeight * .7, top + scrollY);
    const end = Math.max(0, (innerHeight - win.offsetHeight) / 2) + 32;
    const progress = (start - top) / Math.max(1, start - end);
    const focus = (end - top) / (innerHeight * .32);
    // A landscape screen may never show the full window at once.
    const visible = Math.min(innerHeight, box.bottom) - Math.max(0, top);
    const wide = focus > 0 && focus < 1 && innerWidth > 980 && editor.clientWidth > 500;
    const entering = progress > 0 && progress < 1 && files.offsetWidth > 0;
    if (stop && visible <= 0) rewind();
    if (!stop && visible >= Math.min(box.height * .63, innerHeight * .8)) {
      stop = sequence((play, life) => {
        if (project.dataset.project === "glide") complete(editor, play, life);
        else {
          const line = editor.querySelector(".cur");
          if (line) play(line, [{ clipPath: "inset(0 100% 0 0)" }, { clipPath: "inset(0)" }], 820, { easing: "steps(32)" });
        }
      });
      reply?.play();
    }
    if (focus > 0 && focus < 1) {
      if (raised) settle();
      focused = true;
      const lift = Math.sin(Math.PI * Math.min(1, Math.min(focus, 1 - focus) / .3) / 2) ** 2;
      const move = wide ? `translate(${4 * lift}%, ${11 * lift}%) ` : "";
      editor.style.transform = move + "scale(" + (1 + (wide ? .35 : .035) * lift) + ")";
      editor.style.zIndex = "1";
      editor.style.boxShadow = "0 24px 80px #0005,0 0 0 1px var(--a500)";
    } else if (!entering) {
      settle();
    } else {
      if (focused) settle();
      if (!raised) {
        // Rasterize each shadow once. Only its panel's transform follows the scroll.
        for (const panel of panels) panel.style.boxShadow = "0 20px 42px #0003, inset 0 1px var(--glow)";
        win.style.overflow = "visible";
        raised = true;
      }
      const amount = Math.sin(progress * Math.PI) ** 2;
      win.style.transform = `perspective(1500px) rotateX(${8 * amount}deg) rotateY(${-3 * amount}deg) scale(${1 - .1 * amount})`;
      for (const bar of chrome) bar.style.opacity = String(1 - amount);
      panels.forEach((panel, i) => {
        const [x, y, tilt, grow] = offsets[i];
        streaks[i].style.opacity = String(.16 * amount);
        streaks[i].style.transform = `translateX(${(progress - .41 - i * .05) * 260}%)`;
        panel.style.transform = `translate(${x * amount}%, ${y * amount}%) rotate(${tilt * amount}deg) scale(${1 + grow * amount})`;
      });
    }
  };
  const schedule = () => {
    if (!frame) frame = requestAnimationFrame(draw);
  };
  // Keep the panel textures through the change from tilt to zoom.
  // Release them when this part of the page leaves the viewport.
  const prepare = (near: boolean) => {
    for (const panel of [win, ...panels]) panel.style.willChange = near ? "transform" : "";
  };
  // The first scroll can arrive before the observer reports the editor.
  const watch = () => {
    window.addEventListener("scroll", schedule, { signal, passive: true });
    window.addEventListener("resize", schedule, { signal });
    schedule();
  };
  const observer = new IntersectionObserver(([entry]) => {
    if (signal.aborted) return;
    prepare(entry.isIntersecting);
    if (entry.isIntersecting) {
      watch();
    } else {
      window.removeEventListener("scroll", schedule);
      window.removeEventListener("resize", schedule);
      cancelAnimationFrame(frame);
      frame = 0;
      rewind();
      settle();
    }
  }, { rootMargin: "640px 0px" });
  observer.observe(stage);
  watch();
  signal.addEventListener("abort", () => {
    observer.disconnect();
    cancelAnimationFrame(frame);
    settle();
    prepare(false);
    stop?.();
    reply?.cancel();
    panels.forEach((panel, i) => {
      panel.style.position = "";
      streaks[i].remove();
    });
  });
}

// The two outlines are concentric cuts of the gem in the wordmark. The
// space between them lets a sliver of the selected accent show through.
function reveal(x: number, y: number, radius: number, accent: string, play: Play) {
  const vertices = [[-.5, -1.67], [.5, -1.67], [1, -1.17], [1, 1.17], [.5, 1.67], [-.5, 1.67], [-1, 1.17], [-1, -1.17]];
  const outline = (size: number, angle: number) => {
    const c = Math.cos(angle) * size, s = Math.sin(angle) * size;
    return vertices.map(([dx, dy]) => `${x + dx * c - dy * s}px ${y + dy * c + dx * s}px`);
  };
  const cuts = [0, .25, .55, .8, 1];
  const root = document.documentElement;
  const timing = { easing: "cubic-bezier(.34,0,.25,1)" };
  const frames = (outside: boolean) => cuts.map(t => {
    const angle = .44 * (1 - t);
    const bevel = outside ? 16 * Math.sin(t * Math.PI) : 0;
    const points = outline(radius * t + bevel, angle);
    const edge = outside ? `evenodd,0 0,100% 0,100% 100%,0 100%,0 0,${points.at(-1)},` : "";
    return { offset: t, clipPath: `polygon(${edge}${points.join(",")})` };
  });
  play(root, frames(false), 820, { ...timing, pseudoElement: "::view-transition-new(root)" });
  play(root, frames(true), 820, { ...timing, pseudoElement: "::view-transition-old(root)" });
  const glass = { backgroundImage: `linear-gradient(115deg, ${accent}, white, ${accent})` };
  play(root, [glass, glass], 820, { ...timing, pseudoElement: "::view-transition-image-pair(root)" });
}

// Keep the browser's normal radio events, including arrow keys. By 'change'
// the new radio is already checked. Hold only the old colors long enough for
// the browser to capture them, then let the checked radio paint the new page.
function appearances(page: HTMLElement, play: Play, signal: AbortSignal) {
  if (!document.startViewTransition || !CSS.supports("selector(:active-view-transition)")) return;
  let previous = page.querySelector<HTMLInputElement>('[name="ap"]:checked')?.id;
  let current: ViewTransition | undefined;
  const release = () => {
    page.style.colorScheme = document.documentElement.style.colorScheme = "";
  };
  signal.addEventListener("abort", () => {
    current?.skipTransition();
    release();
  });
  // Chromium targets the root during a snapshot, even with pointer-events
  // disabled on the view transition. End the snapshot before hit testing.
  // Only forward a real click to the picker, never to a link underneath.
  document.addEventListener("click", event => {
    if (!current || !event.isTrusted || event.target !== document.documentElement) return;
    current.skipTransition();
    const target = document.elementFromPoint(event.clientX, event.clientY);
    target?.closest<HTMLLabelElement>(".lk label")?.click();
  }, { signal });
  // A keyboard focus change can already be scrolling a control into view.
  // Only a new scroll gesture should dismiss the snapshot.
  const dismiss = () => current?.skipTransition();
  window.addEventListener("wheel", dismiss, { passive: true, signal });
  window.addEventListener("touchmove", dismiss, { passive: true, signal });
  page.addEventListener("change", event => {
    const input = event.target;
    if (!(input instanceof HTMLInputElement) || input.name !== "ap") return;
    const before = previous;
    previous = input.id;
    if (current) {
      current.skipTransition();
      release();
      return;
    }
    const ring = input.parentElement?.querySelector(".ring");
    if (!ring || !before) return;
    // Hold the old scheme before any layout read can resolve the new colors. The document has a
    // scheme of its own: left to change here, it would restyle all of the page twice.
    page.style.colorScheme = document.documentElement.style.colorScheme =
      before === "ap-system" ? "light dark" : before.slice(3);
    const box = ring.getBoundingClientRect();
    const x = box.left + box.width / 2;
    const y = box.top + box.height / 2;
    const radius = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y));
    const transition = document.startViewTransition(release);
    current = transition;
    transition.ready.then(() => {
      if (signal.aborted) return;
      reveal(x, y, radius, getComputedStyle(page).getPropertyValue("--a400"), play);
    }).catch(() => {
      // A rapid second choice or a hidden tab can skip the transition.
      release();
    });
    void transition.finished.then(() => { current = undefined; });
  }, { signal });
}

function controls(page: HTMLElement, play: Play, signal: AbortSignal) {
  page.addEventListener("change", event => {
    const input = event.target;
    if (!(input instanceof HTMLInputElement) || input.type !== "radio") return;
    const label = input.closest("label");
    if (!label) return;
    // A language tool's text is placed from the row, so only the name may move with the press.
    play(label.querySelector("b") ?? label, [{ transform: "scale(.95)" }, { transform: "none" }], 290);
    if (!label.closest("#agents-tour .seg")) return;
    const view = [...label.closest("section")?.querySelectorAll<HTMLElement>(".alt") ?? []]
      .find(alt => alt.offsetWidth);
    if (view) play(view, [{ opacity: .55, transform: "translateY(8px) scale(1.015)" }, { opacity: 1, transform: "none" }], 395);
  }, { signal });
}

// The decorative entrances can wait for the visitor to approach the examples. The first of them
// starts right below the first screen, so nothing is downloaded before a scroll.
function prepareTour(page: HTMLElement, track: Track, signal: AbortSignal) {
  const features = page.querySelector("#features");
  if (!features) return;
  // A choice made during the download skips the entrance for this visit.
  const chosen = new Set<Element>();
  const early = new AbortController();
  const visits = new IntersectionObserver(entries => {
    for (const entry of entries) if (!entry.isIntersecting) chosen.delete(entry.target);
  });
  for (const panel of features.querySelectorAll(".git,.language,.palette")) {
    visits.observe(panel);
    panel.closest("section")?.addEventListener("change", () => chosen.add(panel), { signal: early.signal });
  }
  const release = () => {
    visits.disconnect();
    early.abort();
  };
  const near = new IntersectionObserver(([entry]) => {
    if (!entry.isIntersecting || signal.aborted) return;
    near.disconnect();
    void import("./tour-motion").then(({ tourMotion }) => {
      release();
      if (signal.aborted) return;
      tourMotion(page, track, signal, chosen);
    }, release);
  }, { rootMargin: "640px 0px" });
  const approach = () => near.observe(features);
  if (scrollY) approach();
  else window.addEventListener("scroll", approach, { signal, passive: true, once: true });
  signal.addEventListener("abort", () => {
    near.disconnect();
    release();
  });
}

/** Enhance only the landing page and restore the still illustration on a preference change. */
export function landingMotion() {
  const heading = document.getElementById("hero-title");
  const page = heading?.closest<HTMLElement>(".page");
  const win = page?.querySelector<HTMLElement>(".stage .win");
  if (!heading || !page || !win) return;
  if (!Element.prototype.animate || !window.IntersectionObserver || !window.Animation || !window.KeyframeEffect) return;
  // The scroll targets are ready immediately. Only the decorative
  // transitions and highlights can arrive after the first paint.
  void import("../app/motion.css").catch(() => {});
  const motion = matchMedia("(prefers-reduced-motion: no-preference) and (forced-colors: none)");
  const closeSpeed = speedScene(page, motion);
  let opened = false;
  let session: AbortController | undefined;
  const update = () => {
    session?.abort();
    if (!motion.matches) return;
    session = new AbortController();
    const { signal } = session;
    const play = effects(signal);
    // Let the browser follow the link, including its normal focus and history.
    // Smooth scrolling is sampled when the default action starts.
    page.addEventListener("click", event => {
      if (!(event.target instanceof Element && event.target.closest('a[href^="#"]'))) return;
      page.dataset.anchor = "";
      requestAnimationFrame(() => requestAnimationFrame(() => delete page.dataset.anchor));
    }, { signal });
    const track = scrollScenes(signal);
    if (CSS.supports("background-clip: text")) {
      if (!opened) {
        opened = true;
        opening(page, heading, play, signal);
      }
      const word = page.querySelector<HTMLElement>(".bigword");
      if (word) footer(word, track);
    }
    let project: AbortController;
    const showProject = () => {
      project?.abort();
      project = new AbortController();
      islands(win, project.signal);
    };
    showProject();
    signal.addEventListener("abort", () => project.abort());
    page.addEventListener("change", event => {
      if (isTask(event.target)) showProject();
    }, { signal });
    carrySign(page, signal);
    tourDepth(page, signal);
    prepareTour(page, track, signal);
    controls(page, play, signal);
    appearances(page, play, signal);
  };
  motion.addEventListener("change", update);
  update();
  return () => {
    closeSpeed();
    motion.removeEventListener("change", update);
    session?.abort();
  };
}
