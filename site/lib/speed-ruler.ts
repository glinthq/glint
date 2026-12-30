// The canvases are mounted before the first scroll. Only the drawing code
// and the offscreen buffers wait until the measurement is nearby.
import { clamp, facePosition, outline, smooth } from "./speed-scene";

type Brush = CanvasRenderingContext2D;
type Ink = { accent: string; bright: string; paper: string; text: string; muted: string };
type Layers = { shape: Path2D; brush: Brush; trail: Brush; key: string };

// Both halves have the cut corners of the gem next to the wordmark. Each
// slice projects a little closer to the eye than the one behind it.
function character(ctx: Brush, ink: Ink, t: number, layers: Layers) {
  const { shape, brush, trail } = layers;
  ctx.clearRect(-280, -280, 896, 560);
  const face = ctx.createLinearGradient(-64, 95, 64, -80);
  face.addColorStop(0, ink.accent);
  face.addColorStop(.29, ink.bright);
  face.addColorStop(.56, ink.accent);
  face.addColorStop(1, ink.text);
  // All rear slices share one small texture. Only their projections and
  // brightness change. Keep the front bevel and the ruler at display density.
  const key = ink.accent + ink.bright + ink.text + ink.paper;
  if (layers.key !== key) {
    layers.key = key;
    brush.setTransform(2, 0, 0, 2, 128, 324);
    brush.clearRect(-64, -162, 128, 324);
    brush.fillStyle = ink.paper;
    brush.globalAlpha = .22;
    brush.fill(shape);
    brush.fillStyle = brush.strokeStyle = face;
    brush.globalAlpha = .09;
    brush.fill(shape);
    brush.lineWidth = 1.2;
    brush.globalAlpha = 1;
    brush.stroke(shape);
  }
  const burst = 1 - smooth((t - .13) / .72);
  ctx.save();
  // Keep the tip at the end of the incoming path while light continues
  // down the stack. Bring the lateral motion in without a change of pose.
  const drift = Math.max(0, t - 1);
  const sway = Math.sin(drift * 3) * smooth(drift * 2);
  // Compose depth in the glyph's own coordinate space. Scaling the result
  // once bounds overdraw on Retina screens without softening the front face.
  trail.clearRect(-280, -280, trail.canvas.width, trail.canvas.height);
  const haze = trail.createRadialGradient(0, 0, 0, 0, 0, 280);
  haze.addColorStop(0, ink.accent);
  haze.addColorStop(1, "transparent");
  trail.globalAlpha = .15;
  trail.fillStyle = haze;
  trail.fillRect(-280, -280, 560, 560);

  for (let i = 0; i < 230; i++) {
    const phase = (i * .618034 + t * (1 + i % 7 / 9)) % 1;
    const y = 165 * Math.sin(i * 27) * (.55 + phase * .45);
    const x = 42 + (1 - phase) * 470;
    trail.globalAlpha = (.09 + .43 * burst) * phase * (i % 9 ? .6 : 1);
    trail.fillStyle = i % 5 ? ink.accent : ink.text;
    trail.fillRect(x, y, 2 + (i % 29) * (1 + burst * 2), i % 3 ? 1 : 2);
  }

  for (let i = 58; i > 0; i--) {
    const z = i / 58;
    const depth = 1 / (1 + z * (.25 + burst));
    const twist = burst * Math.sin(z * 4.3 + t * 6) + z * sway * .12;
    trail.save();
    trail.translate(z * (188 + 320 * burst + 30 * sway), z * (-45 + 72 * twist));
    trail.rotate(.07 + .1 * z + twist * .7);
    trail.transform(depth * (1 - burst * .6), -.095, 0, depth, 0, 0);
    const light = .5 + .5 * Math.cos(14 * z - t * 12);
    trail.globalAlpha = (1 - z) * (.19 + .74 * light);
    trail.drawImage(brush.canvas, -64, -162, 128, 324);
    trail.restore();
  }
  ctx.drawImage(trail.canvas, -280, -280);
  ctx.rotate(.07);
  ctx.transform(1 - burst * .6, -.095, 0, 1, 0, 0);
  ctx.globalAlpha = .9;
  ctx.fillStyle = ink.paper;
  ctx.fill(shape);
  ctx.fillStyle = ctx.strokeStyle = face;
  ctx.globalAlpha = .19;
  ctx.fill(shape);
  ctx.lineWidth = 2;
  ctx.globalAlpha = 1;
  ctx.stroke(shape);
  ctx.clip(shape);
  for (let k = -160; k < 160; k += 3.5) {
    const cut = Math.cos(k * .032 + t * 9);
    ctx.globalAlpha = .24 + .45 * cut * cut;
    ctx.fillRect(-54, k, 108, 1.2);
  }
  ctx.restore();
}

function draw(ctx: Brush, glyph: Brush, data: DOMStringMap, progress: number, code: string, layout: boolean) {
  const { canvas } = ctx;
  const ms = Number(data.ms);
  const interval = Number(data.interval);
  const w = canvas.clientWidth;
  const h = canvas.clientHeight;
  if (!w || !h) return;
  const scale = Math.min(3, devicePixelRatio * canvas.getBoundingClientRect().width / w);
  const width = Math.round(w * scale);
  const height = Math.round(h * scale);
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
  }
  ctx.setTransform(width / w, 0, 0, height / h, 0, 0);
  // The number, the line of code and the scale read left to right on an Arabic page too: a canvas
  // takes its direction from the page and would reorder the code. Set on every frame, since a new
  // size resets the context.
  ctx.direction = "ltr";
  ctx.clearRect(0, 0, w, h);
  const style = getComputedStyle(canvas);
  const css = (key: string) => style.getPropertyValue("--" + key);
  const ink = {
    text: style.color, muted: style.borderTopColor, paper: style.backgroundColor,
    accent: css("a500"), bright: style.outlineColor,
  };
  const mono = css("font-mono");
  const mobile = w < 660;
  const y = h - 44;
  const space = y - 68;
  const { x, middle, size } = facePosition(w, h);
  // The halo needs more headroom than the ruler. Keep the sign in its
  // own coordinate space so its loop never has to repaint the text.
  const sprite = glyph.canvas;
  const unit = size / 320;
  const resolution = Math.min(2, scale * unit);
  if (layout) {
    sprite.width = Math.round(896 * resolution);
    sprite.height = Math.round(560 * resolution);
    Object.assign(sprite.style, {
      width: 896 * unit + "px", height: 560 * unit + "px",
      left: x - 280 * unit + "px", top: middle - 280 * unit + "px",
    });
    glyph.setTransform(resolution, 0, 0, resolution, 280 * resolution, 280 * resolution);
  }

  const figure = mobile ? Math.min(92, w * .27) : Math.min(w * .18, space * .56);
  const origin = mobile ? w / 2 : 0;
  const baseline = mobile ? 243 : middle + figure * .22;
  const offset = 1 - smooth(progress * 1.65);
  ctx.textAlign = mobile ? "center" : "left";
  ctx.font = figure + "px " + css("font-serif");
  ctx.fillStyle = ink.text;
  ctx.fillText(data.metric ?? "", origin, baseline + offset * 34, w * (mobile ? .96 : .51));

  const font = Math.min(mobile ? 13 : Math.min(20, w / 52), w * (mobile ? .95 : .51) / ((code.length + 2) * .61));
  ctx.font = font + "px " + mono;
  ctx.textAlign = "left";
  let left = mobile ? (w - ctx.measureText(code + "; ").width) / 2 : 3;
  const line = mobile ? 288 : baseline + 42 + figure * .14;
  const typed = progress >= .48;
  for (const part of ["let", code.slice(3), typed ? ";" : ""]) {
    ctx.fillStyle = part.startsWith(" ") ? ink.muted : ink.bright;
    ctx.fillText(part, left, line);
    left += ctx.measureText(part).width;
  }
  ctx.fillStyle = ink.bright;
  ctx.fillRect(left + 2, line - font, 2, font * 1.2);

  // The last keystroke draws a short reflection into the lower bevel.
  // Stay below the numerals on desktop and to the right of them on mobile.
  const flight = (progress - .48) / .38;
  if (flight > 0 && flight < 1) {
    ctx.save();
    ctx.lineCap = "round";
    ctx.strokeStyle = ink.bright;
    ctx.shadowColor = ink.accent;
    ctx.shadowBlur = 9;
    const endY = middle + size * .28;
    const corner = mobile ? w * .99 : x - size * .23;
    for (let i = 0; i < 26; i++) {
      const f = clamp(flight - i / 110);
      const a = 1 - f;
      const px = a * a * left + 2 * a * f * corner + f * f * x;
      const py = a * a * (line - font / 2) + 2 * a * f * (mobile ? endY : line) + f * f * endY;
      ctx.globalAlpha = Math.sin(Math.PI * flight) * (1 - i / 26);
      ctx.beginPath();
      ctx.arc(px, py, 2.6 - i / 12, 0, 2 * Math.PI);
      ctx.fill();
    }
    ctx.restore();
  }

  // Fit the longer duration if a future measurement exceeds a refresh.
  const limit = Math.max(ms, interval);
  const stop = w * ms / limit;
  const scan = smooth((progress - .14) / .81) * w;
  ctx.fillStyle = ink.muted;
  ctx.globalAlpha = .4;
  ctx.fillRect(0, y, w, 1);
  const count = Math.max(32, Math.round(w / 80) * 10);
  for (let i = 0; i <= count; i++) {
    const at = (w - 1) * i / count;
    const wave = Math.exp(-Math.abs(at - scan) / 36) * (1 - smooth((progress - .8) * 6));
    ctx.fillStyle = at <= stop ? ink.bright : ink.muted;
    ctx.globalAlpha = at <= scan ? .73 : .25;
    ctx.fillRect(at, y, 1, -(i % 10 ? 8 : 18) - 16 * wave);
  }
  ctx.globalAlpha = 1;
  ctx.fillStyle = ink.bright;
  ctx.fillRect(0, y - 2, stop, 3);
  ctx.fillRect(stop - 1, y - 37, 2, 42);
  ctx.font = (mobile ? 12 : 14) + "px " + mono;
  ctx.fillStyle = ink.muted;
  ctx.fillText("0", 0, y + 26);
  ctx.textAlign = "right";
  ctx.fillText(data.frame ?? "", w * interval / limit, y + 26);
  ctx.fillStyle = ink.bright;
  ctx.textAlign = "left";
  const label = "Glint · " + Math.round(ms / interval * 100) + "%";
  ctx.fillText(label, Math.min(w - ctx.measureText(label).width, stop + 6), y - 27);
  return ink;
}

/** Paint the ruler on entry and keep the visible sign in motion. */
export function runRuler(page: HTMLElement, panel: HTMLElement, ctx: Brush, glyph: Brush,
  motion: MediaQueryList, ready: () => void) {
  const { canvas } = ctx;
  const brush = document.createElement("canvas").getContext("2d");
  const trail = document.createElement("canvas").getContext("2d");
  if (!brush || !trail) return;
  brush.canvas.width = 256;
  brush.canvas.height = 648;
  const shape = new Path2D(outline);
  trail.canvas.width = 896;
  trail.canvas.height = 560;
  trail.translate(280, 280);
  const layers = { shape, brush, trail, key: "" };
  // The line the sign came from, in the editor above the figure.
  const code = page.querySelector<HTMLElement>(".language")?.dataset.code ?? "";
  const lifetime = new AbortController();
  const { signal } = lifetime;
  let frame = 0;
  let painted = false;
  let visible = false;
  let glyphVisible = false;
  let started = false;
  let progress = 0;
  let animate = motion.matches;
  let ink: Ink | undefined;
  let last = 0;
  let elapsed = 0;
  let tick = 0;
  let pause = 32;
  const request = () => {
    if (visible && !frame && !signal.aborted) frame = requestAnimationFrame(paint);
  };
  const schedule = () => {
    ink = undefined;
    request();
  };
  const paint = (now: number) => {
    frame = 0;
    if (!visible || signal.aborted) return;
    const settled = progress === 1;
    if (!animate) elapsed = 1;
    else if (started) {
      if (tick) elapsed += Math.min(50, now - tick) / 1550;
      tick = now;
      if (elapsed < 1 || glyphVisible) request();
    }
    progress = clamp(elapsed);
    // Limit the raster work even on high refresh displays. Never skip a
    // geometry change or the last frame of the ruler's entrance.
    if (ink && (settled || progress < 1) && now - last < pause) return;
    last = now;
    const start = performance.now();
    const again = !!ink;
    if (!ink || !settled) {
      ink = draw(ctx, glyph, panel.dataset, progress, code, !ink);
    }
    if (!ink) return;
    character(glyph, ink, elapsed, layers);
    // Without a graphics card the browser draws this on the thread that scrolls the page. Leave
    // most of its time to the visitor: the sign moves in fewer steps, and the page does not. A
    // frame that also sets up the canvases says nothing about the next one.
    if (again) pause = Math.min(240, Math.max(32, 3 * (performance.now() - start)));
    if (!painted) {
      painted = true;
      ready();
    }
  };
  // Resizing and changing color can repaint the current frame, but only
  // a new visit can restart the flight.
  const observer = new IntersectionObserver(entries => {
    for (const entry of entries) {
      // On a phone only the ruler may still be in view.
      if (entry.target === glyph.canvas) {
        glyphVisible = entry.isIntersecting;
        if (glyphVisible && animate) request();
        continue;
      }
      visible = entry.isIntersecting;
      if (!visible) {
        cancelAnimationFrame(frame);
        frame = 0;
        started = false;
        tick = elapsed = progress = 0;
      } else if (!started && entry.intersectionRatio >= .2) {
        started = true;
        schedule();
      } else if (!started) schedule();
    }
  }, { threshold: [0, .2] });
  observer.observe(canvas);
  observer.observe(glyph.canvas);
  const size = new ResizeObserver(schedule);
  size.observe(canvas);
  // During the appearance reveal the document temporarily holds its
  // previous colors. Sample again when that override is released.
  const appearance = new MutationObserver(schedule);
  appearance.observe(page, { attributes: true, attributeFilter: ["style"] });
  document.fonts.ready.then(schedule);
  // Keep the frame loop independent of media query evaluation. A preference
  // change must reach the rest of the page even during a canvas repaint.
  motion.addEventListener("change", event => {
    animate = event.matches;
    schedule();
  }, { signal });
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", schedule, { signal });
  window.addEventListener("resize", schedule, { signal });
  page.addEventListener("change", schedule, { signal });
  return () => {
    lifetime.abort();
    cancelAnimationFrame(frame);
    observer.disconnect();
    size.disconnect();
    appearance.disconnect();
  };
}
