// Local, Z-up coordinates and polygon winding of “Glint Crystal” from
// Glint Crystal Final.blend. Only the cut travels to the browser. The
// lights and the reflections take their colours from the page.
type Point = [number, number, number];
const vertices: Point[] = [
  [0.4, 0.35, 0.85], [0.4, 0.2, 1.0],
  [0.55, 0.2, 0.85], [0.4, 0.2, -1.0],
  [0.4, 0.35, -0.85], [0.55, 0.2, -0.85],
  [0.55, -0.2, 0.85], [0.4, -0.2, 1.0],
  [0.3, -0.47, 0.75], [0.55, -0.2, -0.85],
  [0.3, -0.47, -0.75], [0.4, -0.2, -1.0],
  [-0.4, 0.35, 0.85], [-0.55, 0.2, 0.85],
  [-0.4, 0.2, 1.0], [-0.55, 0.2, -0.85],
  [-0.4, 0.35, -0.85], [-0.4, 0.2, -1.0],
  [-0.55, -0.2, 0.85], [-0.3, -0.47, 0.75],
  [-0.4, -0.2, 1.0], [-0.4, -0.2, -1.0],
  [-0.3, -0.47, -0.75], [-0.55, -0.2, -0.85],
  [-0.4, -0.35, -0.85], [-0.4, -0.35, 0.85],
  [0.4, -0.35, 0.85], [0.4, -0.35, -0.85],
];
const faces = [
  [0, 1, 2], [3, 4, 5], [6, 7, 26],
  [9, 27, 11], [12, 13, 14], [15, 16, 17],
  [18, 25, 20], [21, 24, 23], [17, 21, 23, 15],
  [3, 17, 16, 4], [2, 5, 4, 0], [24, 25, 18, 23],
  [26, 27, 9, 6], [12, 16, 15, 13], [7, 20, 25, 26],
  [1, 7, 6, 2], [21, 11, 27, 24], [20, 14, 13, 18],
  [14, 1, 0, 12], [11, 3, 5, 9], [16, 12, 0, 4],
  [5, 2, 6, 9], [1, 14, 20, 7], [17, 3, 11, 21],
  [10, 8, 19, 22], [23, 18, 13, 15], [22, 19, 25, 24],
  [8, 10, 27, 26], [19, 8, 26, 25], [10, 22, 24, 27],
];

const cut = faces.map(indices => {
  const [a, b, c] = indices.map(index => vertices[index]);
  const [x, y, z] = b.map((v, i) => v - a[i]);
  const [u, v, w] = c.map((v, i) => v - a[i]);
  const cross = [y * w - z * v, z * u - x * w, x * v - y * u];
  const length = Math.hypot(...cross);
  return { indices, normal: cross.map(n => n / length) as Point };
});

function palette(gem: HTMLElement) {
  const css = getComputedStyle(gem);
  const shade = (n: number) => css.getPropertyValue("--a" + n).trim();
  return {
    rim: shade(100), light: shade(300), body: shade(500),
    low: shade(700), deep: shade(950), shade: shade(800),
  };
}

// Project the cut and its normals with the same rotation. The eye is
// six units from the origin, looking down the positive depth axis.
function draw(ctx: CanvasRenderingContext2D, colors: ReturnType<typeof palette>, angle: number) {
  const { width, height } = ctx.canvas;
  const scale = height * .39;
  const pitch = .23 + .09 * Math.sin(angle);
  const cp = Math.cos(pitch), sp = Math.sin(pitch);
  const cs = Math.cos(angle), sn = Math.sin(angle);
  function rotate([x, y, z]: Point): Point {
    const depth = sn * x + cs * y;
    return [cs * x - sn * y, -cp * z - sp * depth, cp * depth - sp * z];
  }
  const points = vertices.map(rotate);
  const screen = points.map(([x, y, z]) => [x * 6 / (6 + z), y * 6 / (6 + z)] as const);
  ctx.resetTransform();
  ctx.clearRect(0, 0, width, height);
  ctx.setTransform(scale, 0, 0, scale, width / 2, height * (.49 + .012 * Math.sin(angle * 2)));
  const { rim, light, body, low, deep, shade } = colors;
  const glow = ctx.createRadialGradient(0, 0, 0, 0, 0, .81);
  glow.addColorStop(0, body + "6b");
  glow.addColorStop(1, body + "00");
  ctx.save();
  ctx.scale(1, 1.47);
  ctx.fillStyle = glow;
  ctx.fillRect(-1, -1, 2, 2);
  ctx.restore();

  // The far faces show through the glass. Draw them first so the
  // near faces tint them as the crystal turns.
  const facets = cut.map(({ normal, indices }) => {
    const [x, y, z] = rotate(normal);
    const [px, py, pz] = points[indices[0]];
    const front = x * px + y * py + z * (6 + pz) < 0;
    const path = new Path2D();
    for (const i of indices) path.lineTo(...screen[i]);
    path.closePath();
    return { normal, path, front, x, y, z };
  });
  for (const { path, front, normal } of facets) {
    if (front) continue;
    ctx.fillStyle = normal[2] > 0 ? body : normal[0] < 0 ? deep : low;
    ctx.fill(path);
  }
  for (const { normal, path, front, x, y, z } of facets) {
    if (!front) continue;
    // The crown catches a softbox above the left shoulder. A narrow strip
    // of light travels across the table independently of the rim.
    const key = Math.max(0, -.64 * x - .64 * y - .42 * z);
    const strip = Math.pow(Math.max(0, .29 * x - .23 * y - .929 * z), 24);
    const base = ctx.createLinearGradient(-.32, -1, .32, 1);
    base.addColorStop(0, normal[2] > 0 ? rim : light);
    base.addColorStop(.28, body);
    base.addColorStop(.72, shade);
    base.addColorStop(1, normal[2] < 0 ? low : body);
    ctx.fillStyle = base;
    ctx.globalAlpha = .81;
    ctx.fill(path);
    ctx.globalAlpha = key ** 3;
    ctx.fillStyle = "#fff";
    ctx.fill(path);
    ctx.globalAlpha = .84 * Math.max(0, x * .85 + y * .5);
    ctx.fillStyle = deep;
    ctx.fill(path);

    if (Math.abs(normal[2]) < .01) {
      const offset = x * 1.3;
      const sheen = ctx.createLinearGradient(offset - .9, -.4, offset + .9, .4);
      sheen.addColorStop(0, light + "00");
      sheen.addColorStop(.3, light);
      sheen.addColorStop(.52, "#fff");
      sheen.addColorStop(.57, light + "00");
      ctx.globalAlpha = .29 + .66 * strip;
      ctx.fillStyle = sheen;
      ctx.fill(path);
    }
    ctx.globalAlpha = 1;
  }
  // The white four-point reflection is the one on the mark in the nav.
  // It only catches on the front left bevel once per turn.
  const flare = Math.max(0, Math.cos(angle - .39)) ** 16;
  if (flare > .01) {
    const [x, y] = screen[19];
    const radius = .155 * flare;
    const halo = ctx.createRadialGradient(x, y, 0, x, y, radius * 2);
    halo.addColorStop(0, "#fff");
    halo.addColorStop(1, light + "00");
    ctx.fillStyle = halo;
    ctx.fillRect(x - 2 * radius, y - 2 * radius, radius * 4, radius * 4);
    ctx.translate(x, y);
    ctx.scale(radius, radius);
    ctx.fillStyle = "#fff";
    ctx.fill(new Path2D("M0 -1.2 Q.08 -.08 1 0 Q.08 .08 0 1.2 Q-.08 .08 -1 0 Q-.08 -.08 0 -1.2"));
  }
}

/** Animate the footer while it can be seen. Preserve the current angle across visits. */
export function mountCrystal(gem: HTMLElement) {
  const canvas = document.createElement("canvas");
  const context = canvas.getContext("2d");
  const logo = gem.querySelector("svg");
  if (!context || !logo) return;
  const reduced = matchMedia("(prefers-reduced-motion: reduce), (forced-colors: active)");
  const theme = matchMedia("(prefers-color-scheme: dark)");
  const start = .43;
  let angle = start;
  let colors: ReturnType<typeof palette>;
  let visible = false;
  let previous = 0;
  let frame = 0;
  const tick = (now: number) => {
    if (previous) angle += Math.min(80, now - previous) * 2 * Math.PI / 7400;
    previous = now;
    draw(context, colors, angle);
    frame = requestAnimationFrame(tick);
  };
  const refresh = () => {
    cancelAnimationFrame(frame);
    previous = 0;
    if (!visible || document.hidden) return;
    const ratio = Math.min(devicePixelRatio, 2);
    const width = Math.round(gem.clientWidth * ratio), height = Math.round(gem.clientHeight * ratio);
    if (!width || !height) return;
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
    }
    colors = palette(gem);
    draw(context, colors, reduced.matches ? start : angle);
    if (!canvas.isConnected) {
      logo.style.display = "none";
      gem.append(canvas);
    }
    if (!reduced.matches) frame = requestAnimationFrame(tick);
  };
  const viewport = new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting;
    refresh();
  });
  const size = new ResizeObserver(refresh);
  size.observe(gem);
  viewport.observe(gem);
  const events = new AbortController();
  const { signal } = events;
  reduced.addEventListener("change", refresh, { signal });
  theme.addEventListener("change", refresh, { signal });
  document.addEventListener("visibilitychange", refresh, { signal });
  document.addEventListener("change", refresh, { signal });
  return () => {
    cancelAnimationFrame(frame);
    events.abort();
    viewport.disconnect();
    size.disconnect();
    canvas.remove();
    logo.style.display = "";
  };
}
