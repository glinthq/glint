// One case at a time: `/?case=<name>&dark`. measure.cjs opens every case and reads it.
import { createRoot } from "react-dom/client"

import { cases } from "./cases"
import "./index.css"

const query = new URLSearchParams(location.search)
document.documentElement.classList.toggle("dark", query.has("dark"))
Object.assign(window, {
  caseNames: Object.fromEntries(Object.entries(cases).map(([name, { act }]) => [name, act ?? null])),
})
const shown = cases[query.get("case") ?? ""]
if (shown) createRoot(document.getElementById("root")!).render(shown.draw())
