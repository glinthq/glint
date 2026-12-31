// Reads the numbers of the original in Chromium, at 14 px to a rem (a switch's at the web's 16, as
// app/src/index.css says), into nova.json, and takes its pictures into pictures/ (git ignores them;
// the gallery sets them beside the kit's).
//
//   cd crates/glint-kit/shadcn/app && npm install && npm run build
//   NODE_PATH=<where Playwright is> node ../measure.cjs [case...]
//
// With names, or how they start, only those are measured again, and the others stay as they were.
//
// By hand, when the original is fetched again. CI needs neither Node nor a browser.
const { chromium } = require("playwright")
const crypto = require("node:crypto")
const fs = require("node:fs")
const http = require("node:http")
const path = require("node:path")

const dist = path.join(__dirname, "app/dist")
const registry = path.join(__dirname, "registry")
const pictures = path.join(__dirname, "pictures")
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".ttf": "font/ttf" }

/** A part of a case, or a color, to a line: a change of the original reads as one. */
function written(value, depth, pad = "") {
  if (typeof value !== "object" || value === null || Array.isArray(value) || depth === 0) {
    return JSON.stringify(value)
  }
  const lines = Object.entries(value).map(([key, inner]) => {
    if (key === "charts") return `${pad}  "charts": ${marked(inner, pad + "  ")}`
    const deeper = key === "tokens" ? 2 : depth - 1
    return `${pad}  ${JSON.stringify(key)}: ${written(inner, deeper, pad + "  ")}`
  })
  return `{\n${lines.join(",\n")}\n${pad}}`
}

/** What charts draw, a mark to a line. */
function marked(charts, pad) {
  const cases = Object.entries(charts).map(([name, marks]) => {
    const lines = marks.map((mark) => `${pad}    ${JSON.stringify(mark)}`)
    return `${pad}  ${JSON.stringify(name)}: [\n${lines.join(",\n")}\n${pad}  ]`
  })
  return `{\n${cases.join(",\n")}\n${pad}}`
}

/** The parts of the case on the page: boxes from the root's corner, and how each is drawn. */
function read() {
  const round = (n) => Math.round(n * 1000) / 1000
  // A color that no sRGB screen shows is shown as the nearest one.
  const shown = (n) => round(Math.min(1, Math.max(0, n)))
  const probe = document.body.appendChild(document.createElement("i"))
  const rgba = (color, faded = 1) => {
    probe.style.color = `color-mix(in srgb, ${color}, ${color})`
    const text = getComputedStyle(probe).color
    const n = text.match(/-?[\d.]+(e-?\d+)?/g).map(Number)
    const alpha = (n.length > 3 ? n[3] : 1) * faded
    return alpha === 0 ? null : [...n.slice(0, 3).map(shown), round(alpha)]
  }
  const layers = (shadow) =>
    shadow === "none" ? [] : shadow.split(/,(?![^(]*\))/).map((layer) => {
      const [, color, rest] = layer.trim().match(/^(\S+\(.*?\)|#\w+)\s+(.*)$/)
      const [x, y, blur, spread] = rest.split(" ").map(parseFloat)
      return { color: rgba(color), x, y, blur, spread }
    }).filter((layer) => layer.color)
  /** What a component draws inside itself, by its slot. */
  const INNER = {
    '[data-slot="switch-thumb"]': "thumb",
    '[data-slot="radio-group-indicator"] > span': "dot",
    '[data-slot="progress-track"]': "track",
    '[data-slot="progress-track"] > [data-slot="progress-indicator"]': "bar",
    '[data-slot="questionnaire-choice-indicator"]': "box",
    '[data-slot="questionnaire-choice-indicator"] > [data-slot="questionnaire-choice-indicator-dot"]': "dot",
    '[data-slot="questionnaire-choice-shortcut"]': "key",
    '[data-slot="trace-collapsible-content"] > [data-slot="trace-collapsible-content-inner"]': "inside",
    '[data-slot="scroll-area-viewport"]': "view",
    '[data-slot="scroll-area-scrollbar"]:not([data-part])': "bar",
    '[data-slot="scroll-area-scrollbar"]:not([data-part]) > [data-slot="scroll-area-thumb"]': "thumb",
    '[data-slot="scroll-area-thumb"]': "thumb",
    ".absolute > .animate-caret-blink": "caret",
    'div[class~="z-10"][class~="h-6"]': "grip",
    'div > [data-slot="slider-track"]': "track",
    'div > [data-slot="slider-track"] > [data-slot="slider-range"]': "bar",
    'div > [data-slot="slider-thumb"]': "thumb",
    'div > [data-slot="slider-thumb"] ~ [data-slot="slider-thumb"]': "thumb-end",
  }
  const root = document.querySelector("[data-root]") ?? document.querySelector('[data-slot="dialog-content"]')
  const origin = root.getBoundingClientRect()
  const parts = {}
  const PULSES = ["pulse", "caret-blink"]
  const faded = (element) => {
    let opacity = 1
    for (let e = element; e; e = e.parentElement) {
      const c = getComputedStyle(e)
      // What comes and goes is measured as it stands at its fullest.
      if (!PULSES.includes(c.animationName)) opacity *= parseFloat(c.opacity)
    }
    return opacity
  }
  const box = (r) => [r.left - origin.left, r.top - origin.top, r.width, r.height].map(round)
  const describe = (element) => {
    const c = getComputedStyle(element)
    const opacity = faded(element)
    if (element.tagName === "svg") {
      return { icon: true, box: box(element.getBoundingClientRect()), color: rgba(c.color, opacity) }
    }
    if ("text" in element.dataset) {
      return {
        text: true, box: box(element.getBoundingClientRect()), color: rgba(c.color, opacity),
        size: parseFloat(c.fontSize), line: parseFloat(c.lineHeight), weight: Number(c.fontWeight),
      }
    }
    const SIDES = ["Top", "Right", "Bottom", "Left"]
    const borders = SIDES.map((side) => parseFloat(c[`border${side}Width`]))
    const border = Math.max(...borders)
    const part = {
      box: box(element.getBoundingClientRect()), fill: rgba(c.backgroundColor, opacity),
      radius: round(parseFloat(c.borderTopLeftRadius)), border,
      border_color: border ? rgba(c[`border${SIDES[borders.indexOf(border)]}Color`], opacity) : null,
      shadow: layers(c.boxShadow),
    }
    // The fill ends where the border starts.
    if (part.border && c.backgroundClip === "padding-box") part.inside = true
    // A side or a corner of its own: what stands beside another in a group.
    if (new Set(borders).size > 1) part.borders = borders
    const radii = ["TopLeft", "TopRight", "BottomRight", "BottomLeft"].map((at) => round(parseFloat(c[`border${at}Radius`])))
    if (new Set(radii).size > 1) part.radii = radii
    if (c.outlineStyle !== "none" && parseFloat(c.outlineWidth)) {
      part.outline = { width: parseFloat(c.outlineWidth), color: rgba(c.outlineColor, opacity) }
    }
    if (c.animationName === "tw-shimmer") part.shimmer = parseFloat(c.animationDuration)
    if (PULSES.includes(c.animationName)) part.pulse = parseFloat(c.animationDuration)
    if (c.animationName === "enter") {
      part.motion = {
        seconds: parseFloat(c.animationDuration),
        x: c.getPropertyValue("--tw-enter-translate-x"), y: c.getPropertyValue("--tw-enter-translate-y"),
        opacity: c.getPropertyValue("--tw-enter-opacity"), scale: c.getPropertyValue("--tw-enter-scale"),
      }
    }
    return part
  }
  if (!("part" in root.dataset)) parts.dialog = describe(root)
  for (const element of document.querySelectorAll("[data-part]")) {
    const name = element.dataset.part
    // Not shown now: a button of another question.
    if (!element.getClientRects().length) continue
    parts[name] = describe(element)
    // What a component adds by itself.
    const own = [...element.querySelectorAll(
      ':scope > svg:not([data-part]), :scope > .absolute:not(button):not([data-part]) svg, :scope > [data-slot="checkbox-indicator"] > svg, '
        + ':scope > [data-slot="trace-icon"]:not([data-part]) > svg, :scope > [data-slot="questionnaire-choice-indicator"] > svg',
    ), ...element.parentElement.querySelectorAll(':scope > [data-slot="native-select"][data-part] + svg')]
      // Of two that take turns, the one that is shown.
      .find((icon) => icon.getClientRects().length)
    if (own) parts[`${name}-own-icon`] = describe(own)
    for (const [slot, inner] of Object.entries(INNER)) {
      const found = element.querySelector(`:scope > ${slot}`)
      // What is not shown has no box.
      if (found && found.getClientRects().length) parts[`${name}-${inner}`] = describe(found)
    }
    // The words of a field: no element of their own, so the room the browser gives them.
    if (element.matches(`[data-slot="input"], [data-slot="textarea"], [data-slot="input-group-control"], [data-slot="questionnaire-input"], [data-slot="native-select"]`)) {
      const c = getComputedStyle(element)
      const r = element.getBoundingClientRect()
      const [left, right] = ["Left", "Right"].map((at) => parseFloat(c[`padding${at}`]) + parseFloat(c[`border${at}Width`]))
      const [top, bottom] = ["Top", "Bottom"].map((at) => parseFloat(c[`padding${at}`]) + parseFloat(c[`border${at}Width`]))
      parts[`${name}-words`] = {
        // A select says what is chosen, a field its placeholder.
        words: true,
        color: rgba(element.tagName === "SELECT" ? c.color : getComputedStyle(element, "::placeholder").color, faded(element)),
        box: box({ left: r.left + left, top: r.top + top, width: r.width - left - right, height: r.height - top - bottom }),
        size: parseFloat(c.fontSize), line: parseFloat(c.lineHeight), weight: Number(c.fontWeight),
      }
    }
    const after = getComputedStyle(element, "::after")
    if (after.content !== "none" && parseFloat(after.borderTopWidth)) {
      parts[`${name}-edge`] = {
        box: box(element.getBoundingClientRect()), fill: null, radius: round(parseFloat(after.borderTopLeftRadius)),
        border: parseFloat(after.borderTopWidth), border_color: rgba(after.borderTopColor), shadow: [],
      }
    }
    if (element.dataset.slot === "drawer-swipe-handle") {
      // The bar a hand takes stands in the row of the handle, where that row says.
      const r = element.getBoundingClientRect()
      const c = getComputedStyle(element)
      const [width, height] = [parseFloat(after.width), parseFloat(after.height)]
      // Chromium calls `flex-end` by another name here.
      const free = { center: 0.5, "flex-end": 1, "flow-end": 1 }
      parts["drawer-handle-bar"] = {
        box: box({
          left: r.left + (r.width - width) * (free[c.justifyContent] ?? 0), top: r.top + (r.height - height) * (free[c.alignItems] ?? 0),
          width, height,
        }),
        fill: rgba(after.backgroundColor), radius: parseFloat(after.borderTopLeftRadius), border: 0, border_color: null, shadow: [],
      }
      continue
    }
    // What a drawer has beyond the edge of the window is seen only while it is pulled.
    if (element.dataset.slot === "drawer-popup") continue
    if (after.content !== "none" && parseFloat(after.opacity) && rgba(after.backgroundColor)) {
      const r = element.getBoundingClientRect()
      const b = parseFloat(getComputedStyle(element).borderTopWidth)
      const [width, height] = [parseFloat(after.width), parseFloat(after.height)]
      // One in the row, after everything else, or one that is placed.
      const inRow = after.position === "static"
      const [left, top] = inRow ? [r.width - width, (r.height - height) / 2] : [parseFloat(after.left), parseFloat(after.top)]
      parts[`${name}-line`] = {
        box: box({ left: r.left + b + left, top: r.top + b + top, width, height }),
        fill: rgba(after.backgroundColor), radius: 0, border: 0, border_color: null, shadow: [],
      }
    }
  }
  const cross = document.querySelector('[data-slot="dialog-close"]')
  if (cross) {
    parts.close = describe(cross)
    parts["close-own-icon"] = describe(cross.querySelector("svg"))
  }
  const tooltip = document.querySelector('[data-slot="tooltip-content"]')
  if (tooltip) {
    const arrow = tooltip.lastElementChild
    parts.arrow = { arrow: true, box: box(arrow.getBoundingClientRect()), color: rgba(getComputedStyle(arrow).backgroundColor) }
  }
  const field = document.querySelector('[data-slot="input-group"]:not([data-part])')
  if (field) {
    parts["input-frame"] = describe(field)
    parts["input-frame-own-icon"] = describe(field.querySelector("svg"))
  }
  const heading = document.querySelector("[cmdk-group-heading]")
  if (heading) parts.heading = describe(heading)
  probe.remove()
  // The picture: every part but the trigger, with 24 px around, and the buttons of a carousel, which
  // stand beside it. The gallery frames the kit's so.
  const around = document.querySelector('[data-root][data-slot="carousel"]') ? 24 + 42 : 24
  const seen = Object.entries(parts).filter(([name, { box }]) => name !== "trigger" && box[2] > 0)
  const edge = (of) => Math.max(...seen.map(([, { box }]) => of(box)))
  const clip = {
    x: origin.left - around, y: origin.top - around,
    width: edge(([x, , width]) => x + width) + around * 2, height: edge(([, y, , height]) => y + height) + around * 2,
  }
  return { parts, clip }
}

/**
 * All that a chart draws in its SVG, one thing after another as it is painted, from its top left
 * corner: outlines by points along them, words by where they are held.
 */
function readMarks() {
  const root = document.querySelector("[data-root]")
  const svg = root.querySelector("svg.recharts-surface")
  if (!svg) return []
  const round = (n) => Math.round(n * 100) / 100
  const canvas = document.createElement("canvas").getContext("2d")
  const rgba = (color, faded) => {
    canvas.clearRect(0, 0, 1, 1)
    const probe = document.body.appendChild(document.createElement("i"))
    probe.style.color = `color-mix(in srgb, ${color}, ${color})`
    const n = getComputedStyle(probe).color.match(/-?[\d.]+(e-?\d+)?/g).map(Number)
    probe.remove()
    const shown = (x) => Math.round(Math.min(1, Math.max(0, x)) * 1000) / 1000
    const alpha = shown((n.length > 3 ? n[3] : 1) * faded)
    return alpha === 0 ? null : [...n.slice(0, 3).map(shown), alpha]
  }
  const faded = (element) => {
    let opacity = 1
    for (let e = element; e && e !== root; e = e.parentElement) opacity *= parseFloat(getComputedStyle(e).opacity)
    return opacity
  }
  const frame = svg.getScreenCTM().inverse()
  const inSvg = (element, { x, y }) => {
    const point = new DOMPoint(x, y).matrixTransform(frame.multiply(element.getScreenCTM()))
    return [point.x, point.y]
  }
  const marks = []
  for (const element of svg.querySelectorAll("path, line, circle, rect, text, svg.lucide")) {
    if (element.closest("defs, clipPath")) continue
    const within = element.parentElement.closest("svg")
    if (within !== svg && element.tagName !== "svg") continue
    const c = getComputedStyle(element)
    const opacity = faded(element)
    if (element.tagName === "svg") {
      const [x, y, side] = [element.x, element.y, element.width].map((n) => round(n.baseVal.value))
      marks.push({ icon: true, at: [x, y], side, colors: { stroke: rgba(c.stroke, opacity) } })
      continue
    }
    if (element.tagName === "text") {
      marks.push(...lines(element))
      continue
    }
    const length = element.getTotalLength()
    if (length < 0.01) continue
    let fill = []
    const gradient = c.fill.match(/^url\("?#(.*?)"?\)/)
    const ink = parseFloat(c.fillOpacity) * opacity
    if (gradient) {
      fill = [...document.getElementById(gradient[1]).querySelectorAll("stop")].map((stop) => {
        const s = getComputedStyle(stop)
        return rgba(s.stopColor, parseFloat(s.stopOpacity) * ink)
      })
    } else if (c.fill !== "none" && element.tagName !== "line") {
      fill = [rgba(c.fill, ink)].filter(Boolean)
    }
    // A line is filled with nothing that is seen.
    if (element.matches(".recharts-tooltip-cursor.recharts-curve, .recharts-tooltip-cursor.recharts-sector")) fill = []
    const width = parseFloat(c.strokeWidth)
    const stroke = c.stroke === "none" || !width ? null : rgba(c.stroke, parseFloat(c.strokeOpacity) * opacity)
    if (!fill.length && !stroke) continue
    const PARTS = 16
    const points = Array.from({ length: PARTS + 1 }, (_, ix) => inSvg(element, element.getPointAtLength((length * ix) / PARTS)).map(round))
    const mark = { points, length: round(length), colors: { fill, stroke } }
    if (stroke) mark.width = width
    if (stroke && c.strokeDasharray !== "none") mark.dash = parseFloat(c.strokeDasharray)
    marks.push(mark)
  }
  /** The words of a `<text>`, a line after another. */
  function lines(text) {
    const found = []
    const along = text.querySelector("textPath")
    const leaves = along ? [along] : text.querySelector("tspan") ? [...text.querySelectorAll("tspan")] : [text]
    for (const leaf of leaves) {
      const said = leaf.textContent
      if (!said || leaf.querySelector("tspan")) continue
      const c = getComputedStyle(leaf)
      const color = rgba(c.fill, parseFloat(c.fillOpacity) * faded(leaf))
      if (!color) continue
      const size = parseFloat(c.fontSize)
      canvas.font = `${c.fontWeight} 100px ${c.fontFamily}`
      const metrics = canvas.measureText("x")
      const up = (metrics.fontBoundingBoxAscent / 100) * size
      if (along) {
        // Each letter by itself, at its middle.
        for (let ix = 0; ix < said.length; ix++) {
          const [a, b] = [leaf.getStartPositionOfChar(ix), leaf.getEndPositionOfChar(ix)]
          const turn = round(((leaf.getRotationOfChar(ix) % 360) + 360) % 360)
          // The path goes through the middle of the letters (`central`); they stand under it.
          const drop = up - ((metrics.fontBoundingBoxAscent + metrics.fontBoundingBoxDescent) / 200) * size
          const [sin, cos] = [Math.sin((turn * Math.PI) / 180), Math.cos((turn * Math.PI) / 180)]
          const at = inSvg(text, { x: (a.x + b.x) / 2 - sin * drop, y: (a.y + b.y) / 2 + cos * drop }).map(round)
          found.push({ said: [[said[ix], Number(c.fontWeight)]], at, anchor: "middle", size, turn, colors: { said: [color] } })
        }
        continue
      }
      const [from, to] = [leaf.getStartPositionOfChar(0), leaf.getEndPositionOfChar(said.length - 1)]
      const line = leaf.getExtentOfChar(0).y + up
      const run = { text: [said, Number(c.fontWeight)], from: from.x, to: to.x, line, size, color, anchor: c.textAnchor }
      const last = found.at(-1)
      if (last?.runs && Math.abs(last.runs[0].line - line) < 0.01) last.runs.push(run)
      else found.push({ runs: [run] })
    }
    const matrix = frame.multiply(text.getScreenCTM())
    const turn = round((((Math.atan2(matrix.b, matrix.a) * 180) / Math.PI) % 360 + 360) % 360)
    return found.map((it) => {
      if (!it.runs) return it
      const { from, line, size, anchor } = it.runs[0]
      const to = it.runs.at(-1).to
      const x = { start: from, middle: (from + to) / 2, end: to }[anchor]
      return {
        said: it.runs.map((run) => run.text), at: inSvg(text, { x, y: line }).map(round), anchor, size, turn,
        colors: { said: it.runs.map((run) => run.color) },
      }
    })
  }
  return marks
}

/** shadcn's colors, as the stylesheet has them. */
function readTokens() {
  const names = [...document.styleSheets].flatMap((sheet) => [...sheet.cssRules])
    .filter((rule) => rule.selectorText === ":root" && rule.style.getPropertyValue("--popover"))
    .flatMap((rule) => [...rule.style]).filter((name) => name.startsWith("--"))
  const probe = document.body.appendChild(document.createElement("i"))
  const tokens = {}
  for (const name of new Set(names)) {
    const value = getComputedStyle(document.documentElement).getPropertyValue(name)
    if (!CSS.supports("color", value)) continue
    probe.style.color = `color-mix(in srgb, ${value}, ${value})`
    const n = getComputedStyle(probe).color.match(/-?[\d.]+(e-?\d+)?/g).map(Number)
    const round = (x) => Math.round(x * 1000) / 1000
    tokens[name.slice(2)] = [...n.slice(0, 3).map((x) => round(Math.min(1, Math.max(0, x)))), round(n[3] ?? 1)]
  }
  probe.remove()
  return tokens
}

async function main() {
  const server = http.createServer((request, response) => {
    const url = decodeURIComponent(request.url.split("?")[0])
    fs.readFile(path.join(dist, url === "/" ? "index.html" : url), (error, body) => {
      response.writeHead(error ? 404 : 200, { "content-type": TYPES[path.extname(url)] ?? "text/html" })
      response.end(body)
    })
  }).listen(0)
  const home = `http://127.0.0.1:${server.address().port}`
  const browser = await chromium.launch()
  const context = await browser.newContext({ viewport: { width: 800, height: 600 }, deviceScaleFactor: 2 })
  fs.mkdirSync(pictures, { recursive: true })

  const first = await context.newPage()
  await first.goto(home)
  const names = await first.evaluate(() => window.caseNames)
  const tokens = { light: await first.evaluate(readTokens) }
  await first.goto(`${home}/?dark`)
  tokens.dark = await first.evaluate(readTokens)

  const files = {}
  for (const name of JSON.parse(fs.readFileSync(path.join(__dirname, "app/src/ui/files.json"), "utf8"))) {
    const file = `${name}.json`
    files[file] = crypto.createHash("sha256").update(fs.readFileSync(path.join(registry, file))).digest("hex")
  }
  const only = process.argv.slice(2)
  const asked = ([name]) => !only.length || only.some((start) => name.startsWith(start))
  const last = only.length ? JSON.parse(fs.readFileSync(path.join(__dirname, "nova.json"), "utf8")) : { cases: {}, files: {} }
  // The numbers that stay are of the files they were read from.
  const other = Object.keys(last.files).filter((file) => last.files[file] !== files[file])
  if (other.length) throw new Error(`${other.join(", ")} changed: measure all the cases`)
  const before = last.cases
  const cases = Object.fromEntries(Object.keys(names).map((name) => [name, before[name]]))
  const charts = Object.fromEntries(Object.keys(names).filter((name) => name.startsWith("chart/")).map((name) => [name, last.charts?.[name]]))
  const drawn = {}
  const jobs = Object.entries(names).filter(asked).flatMap(([name, act]) => ["dark", "light"].map((look) => ({ name, act, look })))
  for (const { name } of jobs) cases[name] = { dark: null, light: null }
  const worker = async () => {
    const page = await context.newPage()
    for (let job = jobs.shift(); job; job = jobs.shift()) {
      const { name, act, look } = job
      const chart = name.startsWith("chart/")
      // A chart is measured as it stands, and not on its way there.
      await page.emulateMedia({ reducedMotion: chart ? "reduce" : "no-preference" })
      await page.mouse.move(790, 590)
      await page.goto(`${home}/?case=${encodeURIComponent(name)}${look === "dark" ? "&dark" : ""}`)
      await page.evaluate(() => document.fonts.ready)
      const part = (of) => page.locator(`[data-part="${of}"]`)
      if (act?.open) await part(act.open).click({ button: "right" })
      if (act?.focus) await page.keyboard.press("Tab")
      if (act?.hover) await part(act.hover).hover()
      if (act?.at) {
        const { x, y } = await part("root").boundingBox()
        await page.mouse.move(x + act.at[0] - 1, y + act.at[1])
        await page.mouse.move(x + act.at[0], y + act.at[1])
      }
      if (act?.keys) {
        await page.keyboard.press("Tab")
        for (const key of act.keys) await page.keyboard.press(key)
      }
      // A submenu opens after a while under the pointer; everything else is over sooner.
      await page.waitForTimeout(act?.hover === "sub" ? 900 : 500)
      const { parts, clip } = await page.evaluate(read)
      if (!(clip.width > 0)) throw new Error(`${name} shows nothing: ${JSON.stringify(parts)}`)
      cases[name][look] = parts
      if (chart) (drawn[name] ??= {})[look] = await page.evaluate(readMarks)
      await page.screenshot({ path: path.join(pictures, `${name.replace("/", "-")}-${look}.png`), clip })
    }
  }
  await Promise.all(Array.from({ length: 6 }, worker))
  await browser.close()
  for (const [name, looks] of Object.entries(drawn)) {
    // What is drawn is the same in both, but for its colors.
    const shape = ({ colors, ...shape }) => JSON.stringify(shape)
    if (looks.dark.map(shape).join() !== looks.light.map(shape).join()) throw new Error(`${name} is not the same in dark and light`)
    charts[name] = looks.dark.map(({ colors, ...shape }, ix) => ({ ...shape, dark: colors, light: looks.light[ix].colors }))
  }
  server.close()

  const nova = { cli: "shadcn@4.23.1", preset: "b2BVC6P0i", style: "base-nova", rem: 14, files, tokens, cases, charts }
  fs.writeFileSync(path.join(__dirname, "nova.json"), written(nova, 4) + "\n")
  console.log(`${Object.keys(cases).length} cases, dark and light`)
}

main()
