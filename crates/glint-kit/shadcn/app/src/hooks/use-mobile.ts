// The hook that shadcn's sidebar asks for: whether the page is narrower than `md:`.
import { useSyncExternalStore } from "react"

const narrow = matchMedia("(max-width: 767px)")

export function useIsMobile() {
  return useSyncExternalStore(
    (changed) => {
      narrow.addEventListener("change", changed)
      return () => narrow.removeEventListener("change", changed)
    },
    () => narrow.matches,
  )
}
