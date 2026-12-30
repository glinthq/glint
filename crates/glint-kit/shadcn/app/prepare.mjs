// Unpacks ../registry into src/ui, as `npx shadcn add` writes the files into a project: the
// components' own paths, and Lucide's icons where the registry leaves the choice open. And takes
// the interface's font from the repository.
import fs from "node:fs"
import path from "node:path"

const here = import.meta.dirname
const registry = path.join(here, "../registry")
const out = path.join(here, "src/ui")
fs.mkdirSync(out, { recursive: true })

// The components that the pages use, and what they use themselves.
const wanted = [
  "dropdown-menu",
  "context-menu",
  "command",
  "tabs",
  "button",
  "dialog",
  "alert-dialog",
  "toast",
  "tooltip",
  "popover",
  "hover-card",
  "button-group",
  "checkbox",
  "switch",
  "radio-group",
  "toggle",
  "badge",
  "avatar",
  "separator",
  "progress",
  "spinner",
  "empty",
  "alert",
  "card",
  "kbd",
  "input",
  "textarea",
  "input-group",
  "label",
  "field",
  "select",
  "message",
  "bubble",
  "attachment",
  "marker",
  "collapsible",
  "trace",
  "code-block",
  "questionnaire",
  "message-scroller",
  "table",
  "breadcrumb",
  "scroll-area",
  "accordion",
  "aspect-ratio",
  "input-otp",
  "item",
  "native-select",
  "pagination",
  "resizable",
  "skeleton",
  "slider",
  "toggle-group",
  "combobox",
  "drawer",
  "menubar",
  "navigation-menu",
  "sheet",
  "sidebar",
  "sonner",
  "calendar",
  "carousel",
  "chart",
]
const done = new Set()

function icons(source) {
  const names = new Set()
  const text = source.replace(/<IconPlaceholder([\s\S]*?)\/>/g, (_, props) => {
    const name = props.match(/lucide="(\w+)"/)[1]
    names.add(name)
    const rest = props.replace(/\s*(lucide|tabler|hugeicons|phosphor|remixicon)="[^"]*"/g, "")
    return `<${name}${rest}/>`
  })
  const named = `import { ${[...names].join(", ")} } from "lucide-react"`
  return text.replace(/import \{ IconPlaceholder \} from "[^"]+"/, named)
}

function unpack(name) {
  if (done.has(name)) return
  done.add(name)
  const { files } = JSON.parse(fs.readFileSync(path.join(registry, `${name}.json`), "utf8"))
  for (const file of files) {
    const uses = [...file.content.matchAll(/@\/registry\/base-nova\/ui\/([\w-]+)/g)]
    const text = icons(file.content).replaceAll("@/registry/base-nova/ui/", "@/ui/")
      .replaceAll("@/registry/base-nova/hooks/", "@/hooks/")
    fs.writeFileSync(path.join(out, path.basename(file.path)), text)
    for (const [, used] of uses) unpack(used)
  }
}
wanted.forEach(unpack)
// Which registry files the pages stand on: measure.cjs writes their SHA-256 down.
fs.writeFileSync(path.join(out, "files.json"), JSON.stringify([...done].sort()))

const fonts = path.join(here, "public/fonts")
fs.mkdirSync(fonts, { recursive: true })
for (const weight of ["Regular", "Medium", "SemiBold", "Bold"]) {
  const file = `JetBrainsMono-${weight}.ttf`
  fs.copyFileSync(path.join(here, "../../../../assets/fonts", file), path.join(fonts, file))
}
