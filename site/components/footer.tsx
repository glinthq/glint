// The footer every page shares: the wordmark, the mail link, the other pages, the repository and
// the fine print.
import { REPOSITORY } from "@/lib/addresses";
import { pagePath, type Lang } from "@/lib/langs";
import { useEffect } from "react";

// The one piece of raw HTML on the site: Cloudflare would swap a bare address for a script the CSP
// blocks, and React cannot write the comments that stop it.
const MAIL =
  '<!--email_off--><a href="mailto:hello@tryglint.dev">hello@tryglint.dev</a><!--/email_off-->';

export function Footer({ lang, install, changelog, numbers, guides, fine }: {
  lang: Lang;
  install: string;
  changelog: string;
  numbers: string;
  /** The guides and the catalog of this language: address and name. Left out where there are none. */
  guides?: string[][];
  fine: string;
}) {
  // Keep the mesh out of the initial download. The logo supplies its
  // outline if the footer is reached before the chunk arrives.
  useEffect(() => {
    const gem = document.querySelector<HTMLElement>(".foot .crystal");
    if (!gem) return;
    let active = true;
    let cleanup: (() => void) | undefined;
    const near = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) return;
      near.disconnect();
      void import("@/lib/crystal").then(({ mountCrystal }) => {
        if (active) cleanup = mountCrystal(gem);
      }, () => {});
    }, { rootMargin: "400px" });
    near.observe(gem);
    return () => {
      active = false;
      near.disconnect();
      cleanup?.();
    };
  }, []);

  return (
    <div className="wrap">
      <footer className="foot">
        <div className="signature" dir="ltr" aria-hidden="true" data-picture="">
          <div className="bigword">glint</div>
          <div className="crystal">
            <svg viewBox="2896 -842 726 1134" focusable="false">
              <use href="#glint-cut" />
            </svg>
          </div>
        </div>
        <div className="foot-row">
          <span dangerouslySetInnerHTML={{ __html: MAIL }} />
          <a href={pagePath(lang, "/install/")}>{install}</a>
          <a href={pagePath(lang, "/changelog/")}>{changelog}</a>
          <a href={pagePath(lang, "/numbers/")}>{numbers}</a>
          {guides?.map(([href, name]) => (
            <a key={href} href={href}>
              {name}
            </a>
          ))}
          <a href={REPOSITORY}>GitHub</a>
        </div>
        <p className="fine">
          {fine}
        </p>
      </footer>
    </div>
  );
}
