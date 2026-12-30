// Every page: the `.page` that carries the look, the menu, the page and the footer.
// Every page wears the look the cookie names; on the landing page its radios take over.
import { Menu as MenuIcon } from "lucide-react";
import type { Look } from "@/lib/look";
import { catalogName } from "@/lib/catalog";
import { strings } from "@/lib/content";
import { guide } from "@/lib/guide-texts";
import { CATALOG, guidesIn, langsOf } from "@/lib/guides";
import { LANGS } from "@/lib/langs";
import { downloadButton, pagePath, type Lang, type System, type Where } from "@/lib/os";
import { Footer, Menu } from "./copy-button";
import { buttonVariants } from "./ui/button";

// The action can precede or follow the platform. Keep the full localized
// name on the link even when the phone layout hides the qualifier.
const verbs: Record<Lang, [string, string]> = {
  en: ["Download", "Install"], ru: ["Скачать", "Установить"],
  zh: ["下载", "安装"], hi: ["डाउनलोड करें", "इंस्टॉल करें"],
  es: ["Descargar", "Instalar"], ar: ["تنزيل", "تثبيت"],
  fr: ["Télécharger", "Installer"], bn: ["ডাউনলোড করুন", "ইনস্টল করুন"],
  pt: ["Baixar", "Instalar"], id: ["Unduh", "Pasang"],
};

/** The page of the menu that this is, or an extension's, which is under the catalog. */
export type Current = "changelog" | "install" | "extensions" | "extension";

export function Shell(props: {
  lang: Lang;
  system: System;
  look: Look;
  where: Where;
  path: string;
  current?: Current;
  children: React.ReactNode;
}) {
  const { lang, system, look, where, path, current, children } = props;
  const s = strings(lang);
  const onHome = where === "landing";
  const button = downloadButton(system, lang, where, "menu");
  const verb = verbs[lang][system === "linux" ? 1 : 0];
  const warning = system === "mac" || system === "windows" ? s[`dl_warn_${system}`] : undefined;
  const languages = langsOf(path);
  const extensions = catalogName(lang);
  const guides = [
    ...guidesIn(lang).map((to) => [pagePath(lang, to), guide(to, lang).link]),
    ...(extensions ? [[pagePath(lang, CATALOG), extensions]] : []),
  ];
  // The look rides on .page itself on every page, so the first bytes of the HTML already wear it:
  // the landing page's radios come about 45 KB in, and a browser paints before that. Once a radio
  // of a row is there and checked, the CSS lets it decide.
  return (
    <div className="page" data-look={look.look} data-accent={look.accent} data-gray={look.gray} data-style={look.style}>
      <Menu icon={<MenuIcon size={20} aria-hidden />} lang={lang} path={path} languages={languages.length < LANGS.length ? languages : undefined} current={current} onHome={onHome}
        download={{ ...button, verb, className: buttonVariants() }} warning={warning} showWarning={where === "other"}
        labels={{ nav: s.nav_label, features: s.nav_features, extensions, notes: s.nav_notes, install: s.nav_install, language: s.lang_label }} />
      {children}
      <Footer lang={lang} install={s.nav_install} changelog={s.nav_changelog} numbers={s.nav_numbers} guides={guides.length ? guides : undefined}
        fine={`${s.footer_license} ${s.footer_trademarks} ${s.footer_font} ${s.copyright}`} />
    </div>
  );
}
