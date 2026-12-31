// The floating menu every page shares: the logo, Features, Extensions where the language has them,
// Release notes, Install (the install page), GitHub, the language list and the download button the
// server labels for the visitor's system.
import { useEffect } from "react";
import { REPOSITORY } from "@/lib/addresses";
import { send } from "@/lib/track";
import { LANG_INFO, LANGS, type Lang, pagePath } from "@/lib/langs";
import { Logo } from "./logo";

/** The page of the menu that this is, or an extension's, which is under the catalog. */
export type Current = "changelog" | "install" | "extensions" | "extension";

/** The localized menu is server rendered. Only its labels and link targets
 * cross the client boundary, so the SVG and repeated links travel once. */
export function Menu({ icon, lang, path, languages = LANGS, current, onHome, download, warning, showWarning, labels }: {
  icon: React.ReactNode;
  lang: Lang;
  path: string;
  /** The languages the page has, when it is not in all of them. */
  languages?: readonly Lang[];
  current?: Current;
  onHome: boolean;
  download: { href: string; label: string; external: boolean; verb: string; className: string };
  warning?: string;
  showWarning: boolean;
  labels: { nav: string; features: string; extensions?: string; notes: string; install: string; language: string };
}) {
  useEffect(() => {
    // Not data-umami-event on the link: Umami's tracker would hold the navigation for it.
    const language = (event: MouseEvent) => {
      const link = event.target instanceof Element ? event.target.closest(".lang a[hreflang]") : null;
      if (link instanceof HTMLAnchorElement) send("language", { to: link.hreflang.split("-")[0] });
    };
    // Fragments never reach the server. Keep deep links when the visitor
    // changes language, including a platform chosen on the install page.
    const syncSection = () => {
      for (const link of document.querySelectorAll<HTMLAnchorElement>(".lang a")) link.hash = location.hash;
    };
    syncSection();
    window.addEventListener("hashchange", syncSection);
    const list = () => document.querySelector<HTMLDetailsElement>(".nav details[open]");
    const away = (event: MouseEvent) => {
      const open = list();
      if (open && event.target instanceof Element &&
          (!open.contains(event.target) || event.target.closest("a"))) open.open = false;
    };
    const escape = (event: KeyboardEvent) => {
      const open = list();
      if (event.key !== "Escape" || !open) return;
      open.open = false;
      open.querySelector("summary")?.focus();
    };
    // Back brings a page to life as the visitor left it. When they have picked another look
    // elsewhere since it was drawn, which only the site's cookie tells, the page is asked for
    // again and wears it. A pick of its own is saved on the document, before the window hears it.
    let worn = document.cookie;
    const pick = () => { worn = document.cookie; };
    const comeBack = (event: PageTransitionEvent) => {
      if (event.persisted && document.cookie !== worn) location.reload();
    };
    window.addEventListener("change", pick);
    window.addEventListener("pageshow", comeBack);
    document.addEventListener("click", language);
    document.addEventListener("click", away);
    document.addEventListener("keydown", escape);
    return () => {
      window.removeEventListener("hashchange", syncSection);
      window.removeEventListener("change", pick);
      window.removeEventListener("pageshow", comeBack);
      document.removeEventListener("click", language);
      document.removeEventListener("click", away);
      document.removeEventListener("keydown", escape);
    };
  }, []);

  const home = pagePath(lang, "/");
  const { verb } = download;
  const [before, after] = download.label.split(verb);
  const links = (
    <>
      <a className="l" href={onHome ? "#features" : `${home}#features`}>
        {labels.features}
      </a>
      {labels.extensions && (
        <a className="l" href={pagePath(lang, "/extensions/")}
          aria-current={current === "extensions" ? "page" : current === "extension" ? "true" : undefined}>
          {labels.extensions}
        </a>
      )}
      <a className="l" href={pagePath(lang, "/changelog/")} aria-current={current === "changelog" ? "page" : undefined}>
        {labels.notes}
      </a>
      <a className="l" href={pagePath(lang, "/install/")} aria-current={current === "install" ? "page" : undefined}>
        {labels.install}
      </a>
      <a className="l" href={REPOSITORY}>GitHub</a>
    </>
  );
  return (
    <nav className="nav" aria-label={labels.nav}>
      <div className="navpill">
        <a className="logo" href={home} aria-label="Glint">
          <Logo />
        </a>
        {links}
        {/* Each name in its own language, marked so that a reader voices it and a browser picks
            its script's font. A language without this page leads to its home page. */}
        <details name="navigation" className="lang">
          <summary>
            <span className="vh">{labels.language}: </span>
            {lang.toUpperCase()}
          </summary>
          <ul aria-label={labels.language}>
            {LANGS.map((l) => (
              <li key={l}>
                <a href={pagePath(l, languages.includes(l) ? path : "/")} hrefLang={LANG_INFO[l].tag} lang={LANG_INFO[l].tag} aria-current={l === lang ? "page" : undefined}>
                  {LANG_INFO[l].name}
                </a>
              </li>
            ))}
          </ul>
        </details>
        <a className={download.className} href={download.href} rel={download.external ? "nofollow" : undefined}
          aria-label={download.label} title={warning} aria-describedby={warning ? "menu-warning" : undefined}>
          <span>
            {before && <span className="platform">{before}</span>}
            {verb}
            {after && <span className="platform">{after}</span>}
          </span>
        </a>
        {warning && <span className={showWarning ? "nav-warning" : "vh"} id="menu-warning">{warning}</span>}
      </div>
      <details className="sections" name="navigation">
        <summary aria-label={labels.nav}>{icon}</summary>
        <div>{links}</div>
      </details>
    </nav>
  );
}
