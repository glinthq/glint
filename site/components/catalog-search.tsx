"use client";
// The catalog's search and its categories, shadcn's Input Group and Toggle Group. The server has
// drawn every extension, so this only hides what was not asked for. Without a script the sheet
// leaves these controls out.
import { useEffect, useRef, useState } from "react";

export function CatalogSearch({ icon, labels, categories, children }: {
  icon: React.ReactNode;
  labels: { search: string; categories: string; found: string };
  /** The id, the name and the number of each category. The first is all of them. */
  categories: [string, string, number][];
  children: React.ReactNode;
}) {
  const field = useRef<HTMLInputElement>(null);
  const lists = useRef<HTMLDivElement>(null);
  const [category, setCategory] = useState(categories[0][0]);
  const [found, setFound] = useState<number | null>(null);

  function show(chosen: string) {
    const root = lists.current!;
    // As the server's `searchable` writes what is looked in.
    const words = field.current!.value.toLowerCase().replaceAll("ё", "е").split(/\s+/).filter(Boolean);
    let all = 0;
    for (const group of root.querySelectorAll<HTMLElement>("[data-group]")) {
      let left = 0;
      for (const item of group.querySelectorAll<HTMLElement>("[data-find]")) {
        const fits = words.every((word) => item.dataset.find!.includes(word));
        item.hidden = !fits;
        if (fits) left++;
      }
      // What is searched is searched among all the themes. The rest wait for "Show all" again.
      group.toggleAttribute("data-searched", words.length > 0);
      group.hidden = !left || (chosen !== categories[0][0] && chosen !== group.dataset.group);
      if (!group.hidden) all += left;
    }
    root.querySelector<HTMLElement>("[data-empty]")!.hidden = all > 0;
    return all;
  }

  // Coming back, a browser can have kept what was typed.
  useEffect(() => {
    if (field.current!.value) show(category);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <>
      <div className="x-find">
        <label data-slot="input-group">
          {icon}
          <input ref={field} type="search" aria-label={labels.search} placeholder={labels.search} autoComplete="off"
            spellCheck={false} enterKeyHint="search" onInput={() => setFound(show(category))} />
        </label>
        <div className="x-cats" data-slot="toggle-group" role="group" aria-label={labels.categories}>
          {categories.map(([id, name, count]) => (
            <button key={id} type="button" data-slot="toggle-group-item" aria-pressed={id === category} onClick={() => {
              setCategory(id);
              setFound(show(id));
            }}>
              {name} <span>{count}</span>
            </button>
          ))}
        </div>
        <p className="vh" aria-live="polite">{found === null ? "" : `${labels.found} ${found}`}</p>
      </div>
      <div ref={lists} onClick={(event) => {
        const button = event.target instanceof Element ? event.target.closest("[data-more]") : null;
        const group = button?.closest<HTMLElement>("[data-group]");
        if (!group) return;
        // The button goes, so the keyboard stands on the first of what came.
        const next = [...group.querySelectorAll<HTMLElement>("[data-find]")].find((item) => !item.checkVisibility());
        group.dataset.all = "";
        next?.focus({ preventScroll: true });
      }}>
        {children}
      </div>
    </>
  );
}
