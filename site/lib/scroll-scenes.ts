import type { Play } from "./landing-motion";

type Build = (play: Play, signal: AbortSignal) => void;

/** Run a short illustration on the browser clock. Release the temporary
 * elements on completion, interruption or a change of motion preference. */
export function sequence(build: Build) {
  const group: Animation[] = [];
  const life = new AbortController();
  build((target, keyframes, duration, options) => {
    const animation = target.animate(keyframes, {
      duration, easing: "cubic-bezier(.2,.75,.2,1)", fill: "backwards", ...options,
    });
    group.push(animation);
    return animation;
  }, life.signal);
  const clear = () => {
    if (life.signal.aborted) return;
    life.abort();
    for (const animation of group) animation.cancel();
    group.length = 0;
  };
  void Promise.all(group.map(animation => animation.finished)).then(clear, clear);
  return clear;
}

/** A visit starts when enough of the illustration is visible. It ends
 * only when the entire anchor leaves, so small reversals never restart it. */
export function scrollScenes(signal: AbortSignal) {
  return (anchor: Element, build: (play: Play, life: AbortSignal, manual: boolean) => void,
    trigger: number | Element = .15) => {
    let stop: (() => void) | undefined;
    let manual = false;
    const start = () => sequence((play, life) => build(play, life, manual));
    const leave = () => {
      stop?.();
      stop = undefined;
      manual = false;
    };
    // A tall panel can move inside a short viewport without changing
    // its visible fraction. Observe the part that must fit to start, and
    // keep the full panel as the boundary between visits.
    const target = typeof trigger === "number" ? anchor : trigger;
    const fraction = typeof trigger === "number" ? trigger : .99;
    const observer = new IntersectionObserver(entries => {
      if (signal.aborted) return;
      for (const entry of entries) {
        if (entry.target === anchor && !entry.isIntersecting) leave();
        if (entry.target === target && !stop && entry.intersectionRatio >= fraction) stop = start();
      }
    }, { threshold: [0, fraction] });
    observer.observe(anchor);
    if (target !== anchor) observer.observe(target);
    signal.addEventListener("abort", () => {
      observer.disconnect();
      leave();
    });
    return () => {
      manual = true;
      if (!stop) return;
      stop();
      stop = start();
    };
  };
}

/** Register one independently replayable illustration. */
export type Track = ReturnType<typeof scrollScenes>;

// Anchor every moving part to a still parent. Reading a child's transformed
// bounds here would feed the last frame back into the next one.
export function tourDepth(page: HTMLElement, signal: AbortSignal) {
  const cards = page.querySelector<HTMLElement>(".bento");
  const git = page.querySelector<HTMLElement>(".git")?.parentElement;
  const frame = git?.parentElement;
  if (!cards || !git || !frame) return;
  const stack = [...cards.querySelectorAll<HTMLElement>(".b")];
  const nearby = new Set<Element>();
  let next = 0;

  const draw = () => {
    next = 0;
    const remaining = (node: Element, offset = 0) => {
      if (!nearby.has(node)) return 0;
      const top = node.getBoundingClientRect().top + offset;
      const t = Math.min(1, Math.max(0, (top / innerHeight - .45) / .55));
      return t * t * (3 - 2 * t);
    };
    const lift = remaining(frame, -innerHeight * .09);
    const spread = remaining(cards);
    const across = !nearby.has(cards) || stack[1]?.offsetTop === stack[0]?.offsetTop;
    const rise = across ? [] : stack.map(card => remaining(cards, card.offsetTop - stack[0].offsetTop));
    git.style.transform = lift
      ? "perspective(1600px) rotateX(" + 19 * lift + "deg) rotateY(" + -5 * lift + "deg) scale(" + (1 - lift * .14) + ")"
      : "";
    stack.forEach((card, i) => {
      const shift = spread * (1 - i);
      if (across) {
        card.style.transform = spread
          ? "translate(" + shift * 84 + "%," + Math.abs(shift) * 46 + "px) rotate(" + -shift * 7 + "deg)"
          : "";
      } else {
        card.style.transform = rise[i] ? "translateY(" + 38 * rise[i] + "px) scale(" + (1 - rise[i] * .075) + ")" : "";
      }
    });
  };
  const schedule = () => {
    if (!next && !signal.aborted) next = requestAnimationFrame(draw);
  };
  const observer = new IntersectionObserver(entries => {
    for (const entry of entries) {
      if (entry.isIntersecting) nearby.add(entry.target);
      else nearby.delete(entry.target);
    }
    schedule();
  });
  observer.observe(cards);
  observer.observe(frame);
  window.addEventListener("scroll", () => { if (nearby.size) schedule(); }, { passive: true, signal });
  window.addEventListener("resize", schedule, { signal });
  signal.addEventListener("abort", () => {
    observer.disconnect();
    cancelAnimationFrame(next);
    git.style.transform = "";
    for (const card of stack) card.style.transform = "";
  });
}
