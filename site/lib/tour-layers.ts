import type { Play } from "./landing-motion";

function layer(parent: Element, name: string, style: Partial<CSSStyleDeclaration>) {
  const item = document.createElement("span");
  item.className = name;
  item.ariaHidden = "true";
  Object.assign(item.style, { position: "absolute", pointerEvents: "none", zIndex: "2" }, style);
  parent.append(item);
  return item;
}

/** Reserve the key row's flight below the menu in both directions.
 * The row fills the top 78% of the panel and its center is at 39%. */
export function keyArea(panel: Element, signal: AbortSignal) {
  const area = layer(panel, "key-area", {
    top: "calc(39% - min(135px, 46vh))", height: "calc(min(135px, 46vh) + min(90px, 32vh))",
    left: "50%", width: "2px", visibility: "hidden",
  });
  signal.addEventListener("abort", () => area.remove());
  return area;
}

/** Show the actual shortcut once. Switching modes goes straight to the results. */
export function keycaps(panel: Element, play: Play, life: AbortSignal) {
  const keys = panel.closest("section")?.querySelectorAll(".seg label:has(:checked) kbd");
  if (!keys?.length) return 0;
  const size = Math.min(72, panel.clientWidth / 5);
  const row = layer(panel, "keycaps", {
    display: "flex", alignItems: "center", justifyContent: "center", gap: size * .2 + "px",
    inset: "0 0 22%", perspective: "540px",
  });
  keys.forEach((node, i) => {
    const key = node.textContent;
    const cap = document.createElement("span");
    cap.textContent = key;
    row.append(cap);
    Object.assign(cap.style, {
      minWidth: size + "px", padding: "0 12px", textAlign: "center", borderRadius: "14px",
      fontSize: size * (key.length > 1 ? .3 : .48) + "px", lineHeight: size + "px",
      background: "linear-gradient(150deg,var(--w-sel),var(--w-isl))", color: "var(--w-tx)",
      border: "1px solid var(--w-line)",
      boxShadow: "0 6px 0 var(--border),0 12px 30px #0003,inset 0 1px var(--w-line)",
    });
    play(cap, [
      { transform: "translateY(32px) rotateX(-60deg)", opacity: .1 },
      { transform: "none", opacity: 1, offset: .39 },
      { transform: "translateY(5px)", opacity: .72, offset: .7 },
      { transform: "none", opacity: 1 },
    ], 680, { delay: i * 70, fill: "backwards" });
  });
  life.addEventListener("abort", () => row.remove());
  play(row, [
    { opacity: 1, transform: "none" },
    { opacity: 0, transform: "translateY(-24%) scale(.25)" },
  ], 310, { delay: 670, fill: "forwards" });
  return 740;
}

/** Carry a trail of the first-run colors to the live accent picker. */
export function swatches(page: HTMLElement, dots: Element, play: Play, life: AbortSignal) {
  const origin = page.getBoundingClientRect();
  const sources = [...page.querySelectorAll(".twocol .dotstrip i")].map(node => node.getBoundingClientRect());
  const targets = [...dots.querySelectorAll(".dot")].map(dot => ({
    box: dot.getBoundingClientRect(), color: getComputedStyle(dot).backgroundColor,
  }));
  // A viewport read between insertions would force a layout for every color.
  const maxRise = innerHeight * .83;
  targets.forEach(({ box, color }, i) => {
    const source = sources[i];
    if (!source) return;
    const dx = source.left + source.width / 2 - box.left - box.width / 2;
    const dy = source.top + source.height / 2 - box.top - box.height / 2;
    // In the single-column layout the import window is several screens
    // back. Keep the visible part of the arc beside the picker.
    const height = Math.max(dy, -maxRise);
    const arc = Math.sin(i / targets.length * Math.PI) * 100;
    // Under the names and the captions, which stay readable, and over the cards.
    const dot = layer(page, "swatch-flight", {
      zIndex: "0",
      top: box.top - origin.top + "px", left: box.left - origin.left + "px",
      width: box.width + "px", height: box.height + "px",
      background: color, borderRadius: "50%",
      boxShadow: "0 0 0 3px var(--background),0 0 0 5px " + color + ",0 0 24px " + color,
    });
    life.addEventListener("abort", () => dot.remove());
    play(dots.children[i], [
      { transform: "none" }, { transform: "scale(1.15)" }, { transform: "none" },
    ], 490, { delay: 590 + i * 28 });
    play(dot, [
      { opacity: 0, transform: "translate(" + dx + "px," + height + "px) scale(.25)" },
      { opacity: .65, transform: "translate(" + (dx * .59 + arc) + "px," + (height * .4 - arc) + "px) scale(.4)", offset: .4 },
      { opacity: .9, transform: "translate(0,0) scale(1)", offset: .86 },
      { opacity: 0, transform: "scale(1.15)" },
    ], 910, { delay: i * 28, fill: "both", easing: "cubic-bezier(.44,0,.26,1)" });
  });
}
