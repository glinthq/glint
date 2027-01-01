"use client";
// The picker and its look cookie belong only to the landing page. The
// server still renders every radio for visitors without JavaScript.
import { useEffect } from "react";

import languages from "@/content/languages.json";
import { send } from "@/lib/track";
import type { Lang } from "@/lib/langs";
import { ACCENTS, GRAYS, LOOKS, ROWS, STYLES, title, lookCookie, lookFromIds, pickOf, type Look } from "@/lib/look";
import { mirrorTasks } from "@/lib/task-choice";
import { landingMotion } from "@/lib/landing-motion";
import { ICONS } from "@/lib/icons";
import { cardVariants } from "./ui/card";

/** The languages the mockup sets apart in the cloud. */
const HOT = new Set(["Go", "Java", "JavaScript", "Python", "Rust", "TypeScript"]);

/** Render all names even without JavaScript. Only the entrance is optional. */
export function Languages() {
  return (
    <ul className="chips">
      {languages.highlighted.map((name) => (
        <li key={name} className={HOT.has(name) ? "hot" : undefined}>
          {name}
        </li>
      ))}
    </ul>
  );
}

export function LookMemory({ lang, look }: { lang: Lang; look: Look }) {
  // The same client island owns the optional effects on the landing page.
  useEffect(() => {
    const page = document.getElementById("hero-title")?.closest<HTMLElement>(".page");
    if (!page) return;
    const disconnect = mirrorTasks(page);
    // Scroll targets need their final sizes before the first jump.
    const cleanup = landingMotion();
    return () => {
      disconnect();
      cleanup?.();
    };
  }, []);

  useEffect(() => {
    const save = (event: Event) => {
      const input = event.target as HTMLInputElement | null;
      if (!input || input.type !== "radio" || !input.closest(".lk")) return;
      const checked = [...document.querySelectorAll<HTMLInputElement>(".lk input:checked")].map((i) => i.id);
      const look = lookFromIds(checked);
      document.cookie = lookCookie(look);
      const icon = document.querySelector<HTMLLinkElement>('link[rel="icon"][type="image/svg+xml"]');
      if (icon) icon.href = ICONS[look.accent];
      const pick = pickOf(input.id);
      if (pick) send("look", pick);
    };
    document.addEventListener("change", save);
    return () => document.removeEventListener("change", save);
  }, []);

  // `autoComplete` keeps a browser from putting back the picks of an earlier visit to the page:
  // the server has checked the ones the cookie names.
  const rowTitle = (row: (typeof ROWS)[number]) => lang === "ru"
    ? { look: "Тема", accent: "Акцент", gray: "Оттенки серого", style: "Стиль" }[row.key]
    : row.label;
  const label = (row: (typeof ROWS)[number], now: string) => (
    <p className="lk-l label">
      {`${rowTitle(row)} · `}<span className={`now ${now}`} />
    </p>
  );
  return (
    <div className={`lk ${cardVariants({ padding: "none" })}`}>
      <div className="lk-row">
        {label(ROWS[0], "now-ap")}
        <div className="aps" role="radiogroup" aria-label={rowTitle(ROWS[0])}>
          {LOOKS.map((name) => (
            <label key={name} className="apc">
              <input type="radio" autoComplete="off" name="ap" id={`ap-${name}`} defaultChecked={look.look === name} />
              {name === "system" ? (
                <span className="apv both ring" data-picture="">
                  <span className="apv lt">
                    <i />
                  </span>
                  <span className="apv dk">
                    <i />
                  </span>
                </span>
              ) : (
                <span className={`apv ${name === "light" ? "lt" : "dk"} ring`} data-picture="">
                  <i />
                </span>
              )}
              {lang === "ru" ? { system: "Системная", light: "Светлая", dark: "Тёмная" }[name] : title(name)}
            </label>
          ))}
        </div>
      </div>
      <div className="lk-row" role="radiogroup" aria-label={rowTitle(ROWS[1])}>
        {label(ROWS[1], "now-a")}
        <div className="dots-a">
          {ACCENTS.map((name) => (
            <label key={name} className={`dot sw-${name}`} title={title(name)} data-picture="">
              <input type="radio" autoComplete="off" name="acc" id={`a-${name}`} defaultChecked={look.accent === name} />
              <span className="vh">{title(name)}</span>
            </label>
          ))}
        </div>
      </div>
      <div className="lk-row" role="radiogroup" aria-label={rowTitle(ROWS[2])}>
        {label(ROWS[2], "now-g")}
        <div className="opts">
          {GRAYS.map((name) => (
            <label key={name} className="opt">
              <input type="radio" autoComplete="off" name="gray" id={`g-${name}`} defaultChecked={look.gray === name} />
              <i className={`gsw gsw-${name}`} />
              {title(name)}
            </label>
          ))}
        </div>
      </div>
      <div className="lk-row" role="radiogroup" aria-label={rowTitle(ROWS[3])}>
        {label(ROWS[3], "now-st")}
        <div className="opts">
          {STYLES.map((name) => (
            <label key={name} className="opt">
              <input type="radio" autoComplete="off" name="style" id={`st-${name}`} defaultChecked={look.style === name} />
              <i className={`shp shp-${name}`} />
              {title(name)}
            </label>
          ))}
        </div>
      </div>
    </div>
  );
}
