// The ruler is a scale drawing of two durations. The semicolon is an
// illustration: its shape and its travel don't encode benchmark data.

/** Limit progress to a single pass. */
export function clamp(x: number) {
  return Math.max(0, Math.min(1, x));
}

/** Ease both ends of the flight. */
export function smooth(x: number) {
  const t = clamp(x);
  return t * t * (3 - 2 * t);
}

/** The same front facet is drawn in the SVG and on the canvas. */
export const outline =
  "M-52-136L-32-156H32L52-136V-72L32-52H-32L-52-72Z" +
  "M-52 15L-32-5H32L52 15V73Q52 121-33 159L-58 126Q-12 101-10 87H-32L-52 67Z";

/** The landing point in the ruler’s local coordinates. */
export function facePosition(width: number, height: number) {
  const small = width < 660;
  const space = height - 112;
  return {
    x: small ? width * .44 : width * .674,
    middle: small ? 88 : space * .5,
    size: small ? 137 : Math.min(space * .78, width * .3),
  };
}

/** Carry just the front facet out of the language tools' editor, from the end of the line that
 * the figure below shows. Only the SVG transform follows the scroll. The shaded layers in the
 * canvas settle on their own. */
export function carrySign(page: HTMLElement, signal: AbortSignal) {
  const canvas = page.querySelector<HTMLCanvasElement>(".pace canvas");
  const glyph = page.querySelector<HTMLCanvasElement>(".pace .glyph");
  const editor = page.querySelector(".language");
  // The completion shows a half-typed line, the other tools the whole one.
  const ends = editor?.querySelectorAll(".partial .caret,.complete");
  if (!canvas || !glyph || !editor || !ends) return;
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  // A few progressively lighter edges echo the deeper stack in the canvas.
  for (let i = 5; i >= 0; --i) {
    const edge = document.createElementNS(svg.namespaceURI, "path");
    edge.setAttribute("d", outline);
    edge.setAttribute("transform", `translate(${i * 8} ${-i * 2})`);
    edge.setAttribute("opacity", i ? String((6 - i) * .1) : "1");
    if (i) edge.setAttribute("fill", "none");
    svg.append(edge);
  }
  svg.setAttribute("viewBox", "-64 -160 128 320");
  svg.setAttribute("aria-hidden", "true");
  svg.classList.add("handoff");
  // Centre the moving sign on its path before the first scroll. Its
  // geometry and ink must be ready even if the effects sheet is late.
  Object.assign(svg.style, {
    position: "absolute", inset: "-160px auto auto -64px", width: "128px", height: "320px",
    zIndex: "2", opacity: "0", overflow: "visible", pointerEvents: "none",
    fill: "color-mix(in srgb, var(--brand-text) 26%, var(--background))",
    stroke: "var(--brand-text)", strokeWidth: "3", filter: "drop-shadow(0 0 11px var(--glow))",
  });
  page.append(svg);
  signal.addEventListener("abort", () => {
    svg.remove();
    glyph.hidden = false;
    glyph.style.opacity = canvas.style.opacity = "";
  });
  let previous = -1;
  let frame = 0;
  const draw = () => {
    frame = 0;
    const target = canvas.getBoundingClientRect();
    const zoom = target.width / canvas.clientWidth;
    const { x, middle, size } = facePosition(canvas.clientWidth, canvas.clientHeight);
    const lead = Math.min(innerHeight * .09, 94);
    const t = (innerHeight + lead - target.top) / (lead + middle * zoom + 64);
    // The two faces exchange opacity over the final part of the path.
    // Compositing this layer leaves the finished canvas untouched.
    const arrived = smooth((t - .66) / .34);
    // A transparent canvas still intersects the viewport. Retire the
    // sign's surface until the handoff actually needs it.
    const flying = t > 0 && t < 1;
    const from = flying && [...ends].map(end => end.getBoundingClientRect()).find(end => end.height);
    if (previous !== arrived) {
      glyph.hidden = arrived === 0;
      glyph.style.opacity = canvas.style.opacity = String(arrived);
      previous = arrived;
    }
    if (!from) {
      svg.style.opacity = "0";
      return;
    }
    const box = page.getBoundingClientRect();
    const start = Math.min(from.right, editor.getBoundingClientRect().right - 16);
    const travel = clamp(t / .87);
    const bend = Math.sin(travel * Math.PI);
    const u = smooth(travel);
    // Route the sign past the outer end of the caption before it lands.
    const end = target.left + x * zoom;
    const arc = target.left + target.width * .87;
    const left = start + (end - start) * u + (arc - (start + end) / 2) * bend ** 2;
    const top = from.top + (target.top + middle * zoom - from.top) * u;
    const scale = (14 + (size * zoom - 14) * u ** 2) / 320;
    svg.style.opacity = String(smooth(t * 6) * (1 - arrived));
    svg.style.transform = `translate(${left - box.left}px, ${top - box.top}px) rotate(${.07 - .25 * bend}rad) scale(${scale})`;
  };
  const schedule = () => {
    if (!frame) frame = requestAnimationFrame(draw);
  };
  window.addEventListener("scroll", schedule, { signal, passive: true });
  window.addEventListener("resize", schedule, { signal });
  // Another tool or look can move the end of the line.
  page.addEventListener("change", schedule, { signal });
  signal.addEventListener("abort", () => cancelAnimationFrame(frame));
  draw();
}

/** Give the handoff a stable target immediately. Keep the plain number
 * visible while the drawing code loads, including on a failed download. */
export function speedScene(page: HTMLElement, motion: MediaQueryList) {
  const panel = page.querySelector<HTMLElement>(".pace");
  const number = panel?.querySelector("em");
  const canvas = document.createElement("canvas");
  const ctx = canvas.getContext("2d");
  const glyph = document.createElement("canvas").getContext("2d");
  if (!panel || !number || !ctx || !glyph || !window.Path2D || !window.ResizeObserver) return () => {};
  glyph.canvas.className = "glyph";
  canvas.style.gridArea = number.style.gridArea = "1 / 1";
  // Neither has its place yet: the drawing code sizes them, and a visible canvas would count
  // as a layout shift when it does.
  canvas.style.visibility = glyph.canvas.style.visibility = "hidden";
  number.after(canvas, glyph.canvas);
  let active = true;
  let loading = false;
  let stop: (() => void) | undefined;
  const ready = () => {
    number.hidden = true;
    canvas.style.visibility = glyph.canvas.style.visibility = "";
  };
  // Load at the first scroll, or immediately on a deep link that already
  // shows the figure. A tall screen alone need not download hidden art.
  const load = () => {
    if (!active || loading) return;
    loading = true;
    near.disconnect();
    window.removeEventListener("scroll", load);
    void import("./speed-ruler").then(({ runRuler }) => {
      if (active) stop = runRuler(page, panel, ctx, glyph, motion, ready);
    }, () => {});
  };
  const near = new IntersectionObserver(([entry]) => {
    if (entry.isIntersecting) load();
  });
  near.observe(canvas);
  window.addEventListener("scroll", load, { passive: true });
  return () => {
    active = false;
    near.disconnect();
    window.removeEventListener("scroll", load);
    stop?.();
    canvas.remove();
    glyph.canvas.remove();
    number.style.gridArea = "";
    number.hidden = false;
  };
}
