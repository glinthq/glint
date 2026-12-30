// The site's other pages: /install/, /changelog/, /numbers/ and the 404 page.
import { formatDate, type Entry } from "@/lib/changelog";
import { LANGUAGES, NUMBERS, strings, type Key } from "@/lib/content";
import { ACCENTS, GRAYS, STYLES, title } from "@/lib/look";
import { LANG_INFO } from "@/lib/langs";
import { median, run } from "@/lib/numbers";
import { DL, downloadButton, shownSystem, type Lang, type System } from "@/lib/os";
import type { Release, SystemFile } from "@/lib/release";
import { rich, type Context } from "@/lib/strings";
import { CopyButton, ReleaseList } from "./copy-button";
import { Badge } from "./ui/badge";
import { buttonVariants } from "./ui/button";

const NAMES = { mac: "macOS", windows: "Windows", linux: "Linux" } as const;

function size(bytes: number, lang: Lang): string {
  const mb = Math.round(bytes / (1024 * 1024));
  return `${mb} ${LANG_INFO[lang].mb}`;
}

function Head({ heading, lede }: { heading: React.ReactNode; lede: React.ReactNode }) {
  return (
    <div className="head">
      <h1 className="serif">{heading}</h1>
      <p>{lede}</p>
    </div>
  );
}

function FileFacts({ file, lang }: { file: SystemFile | null; lang: Lang }) {
  const s = strings(lang);
  if (!file) return null;
  return (
    <dl className="facts-list">
      <div>
        <dt>{s.dl_file}</dt>
        <dd>
          <code dir="ltr">{file.file}</code>
        </dd>
      </div>
      <div>
        <dt>{s.dl_size}</dt>
        <dd>{size(file.bytes, lang)}</dd>
      </div>
      {file.sha256 ? (
        <div>
          <dt>SHA-256</dt>
          <dd className="sha">{file.sha256}</dd>
        </div>
      ) : null}
    </dl>
  );
}

/** A command with its Copy button; `name` is its key in the stats. */
function Command({ text, name, lang }: { text: string; name: string; lang: Lang }) {
  const s = strings(lang);
  return (
    <div className="cmd" dir="ltr">
      <span>
        <i>$</i> {text}
      </span>
      <CopyButton text={text} label={s.copy} done={s.copied} command={name} />
    </div>
  );
}

/** "First launch": what the system asks the first time, in the landing page's words. */
function FirstLaunch({ system, lang, file, ctx }: {
  system: keyof typeof NAMES;
  lang: Lang;
  file: SystemFile | null;
  ctx: Context;
}) {
  const s = strings(lang);
  const t = (key: Key) => rich(s[key], ctx);
  return (
    <div className="steps">
      <h3 id={`first-${system}`}>{s.inst_first}</h3>
      {system === "mac" ? (
        <>
          <p>{t("install_intro")}</p>
          <ol>
            <li>{t("install1")}</li>
            <li>{t("install2")}</li>
            <li>{t("install3")}</li>
          </ol>
          <p>{t("install_terminal")}</p>
          <Command text="xattr -dr com.apple.quarantine /Applications/Glint.app" name="xattr" lang={lang} />
          {file?.sha256 ? (
            <>
              <p>{t("install_checksum")}</p>
              <Command text={`shasum -a 256 ~/Downloads/${file.file}`} name="shasum" lang={lang} />
            </>
          ) : null}
        </>
      ) : system === "windows" ? (
        <>
          <p>{t("inst_win_why")}</p>
          <ol>
            <li>{t("install_win1")}</li>
            <li>{t("install_win2")}</li>
          </ol>
          {file?.sha256 ? (
            <>
              <p>{t("inst_win_checksum")}</p>
              {/* Get-FileHash gives SHA-256 unless told otherwise. */}
              <Command text={`Get-FileHash $HOME\\Downloads\\${file.file}`} name="get-filehash" lang={lang} />
            </>
          ) : null}
        </>
      ) : (
        <p>{t("install_linux_after")}</p>
      )}
    </div>
  );
}

export function InstallPage({ lang, system, release }: { lang: Lang; system: System; release: Release | null }) {
  const s = strings(lang);
  const ctx: Context = {
    lang,
    system,
    values: {
      ...(release?.mac ? { dmg_name: release.mac.file } : {}),
      ...(release?.windows ? { windows_name: release.windows.file } : {}),
    },
  };
  const first = shownSystem(system);
  const order = [first, ...(["mac", "windows", "linux"] as const).filter((x) => x !== first)];
  const mins: Record<keyof typeof NAMES, Key> = { mac: "min_mac", windows: "min_windows", linux: "min_linux" };
  return (
    <main className="wrap">
      <div className="inner">
        <Head heading={s.inst_heading} lede={rich(s.inst_lede, ctx)} />
        <div className="dl">
          {order.map((key) => {
            const button = downloadButton(key, lang, "install", "install");
            const file = release?.[key] ?? null;
            return (
              <section key={key} className="dl-block" id={key} aria-labelledby={`dl-${key}`}>
                <h2 className="serif" id={`dl-${key}`}>
                  {NAMES[key]}
                </h2>
                <p className="min">{rich(s[mins[key]], ctx)}</p>
                {key === "linux" ? (
                  <>
                    <FileFacts file={file} lang={lang} />
                    <a className={buttonVariants()} href={`${DL}/download/linux?from=install`} rel="nofollow">
                      {s.dl_archive}
                    </a>
                    {file?.sha256 && (
                      <div className="verify">
                        <b>{s.dl_check}</b>
                        <p>{s.dl_compare}</p>
                        <code dir="ltr">sha256sum {file.file}</code>
                        <p>{s.dl_extract}</p>
                      </div>
                    )}
                    <p className="what">{s.install_linux_intro}</p>
                    <Command text="curl -fsSL https://tryglint.dev/install.sh | sh" name="linux-install" lang={lang} />
                  </>
                ) : (
                  <>
                    <FileFacts file={file} lang={lang} />
                    <p className="download-warning" id={`warning-${key}`}>{s[`dl_warn_${key}`]}</p>
                    <a className={buttonVariants()} href={button.href} rel="nofollow" aria-describedby={`warning-${key}`}>
                      {button.label}
                    </a>
                  </>
                )}
                <FirstLaunch system={key} lang={lang} file={file} ctx={ctx} />
              </section>
            );
          })}
        </div>
        <p className="next">{rich(s.install_after, ctx)}</p>
      </div>
    </main>
  );
}

export function ChangelogPage({ lang, system, notes }: { lang: Lang; system: System; notes: Entry[] | null }) {
  const s = strings(lang);
  const ctx: Context = { lang, system, values: {} };
  if (!notes) {
    return (
      <main className="wrap">
        <div className="inner">
          <Head heading={s.notes_heading} lede={rich(s.notes_unavailable, ctx)} />
        </div>
      </main>
    );
  }
  return (
    <main className="wrap">
      <div className="inner">
        <Head heading={s.notes_heading} lede={rich(s.notes_lede, ctx)} />
        <div className="cols">
          <nav className="rail" aria-label={s.notes_versions}>
            {notes.map((entry) => (
              <a key={entry.version} href={`#v${entry.version}`}>
                <b>{entry.version}</b>
                <span>{formatDate(entry.date, lang, true)}</span>
              </a>
            ))}
          </nav>
          <ReleaseList notes={notes.map(entry => ({ ...entry, date: formatDate(entry.date, lang) }))}
            system={system} latest={<Badge className="latest">{s.notes_latest}</Badge>} />
        </div>
      </div>
    </main>
  );
}

export function NumbersPage({ lang, system }: { lang: Lang; system: System }) {
  const s = strings(lang);
  const ctx: Context = {
    lang,
    system,
    values: { recognized: String(LANGUAGES.recognized), highlighted: String(LANGUAGES.highlighted.length) },
  };
  const t = (key: Key) => rich(s[key], ctx);
  const timing = (id: string, heading: Key, text: Key, runs: number[], none?: Key) => {
    const mid = median(runs);
    return (
      <section className="measure" id={id} aria-labelledby={`h-${id}`}>
        <h2 className="serif" id={`h-${id}`}>
          {s[heading]}
        </h2>
        <p>{t(text)}</p>
        {mid === null && none ? (
          <p className="none">{t(none)}</p>
        ) : (
          <dl className="facts-list">
            <div>
              <dt>{s.numbers_median}</dt>
              <dd>{mid === null ? "" : run(mid, lang)}</dd>
            </div>
            <div>
              <dt>{s.numbers_runs}</dt>
              <dd>{runs.map((r) => run(r, lang)).join(" · ")}</dd>
            </div>
            <div>
              <dt>{s.numbers_command}</dt>
              <dd>
                <code dir="ltr">{NUMBERS.command}</code>
              </dd>
            </div>
            <div>
              <dt>{s.numbers_machine}</dt>
              <dd>
                {NUMBERS.machine.model}, {NUMBERS.machine.chip}, {NUMBERS.machine.memory}, {NUMBERS.machine.os}
              </dd>
            </div>
            <div>
              <dt>{s.numbers_version}</dt>
              <dd>{NUMBERS.glint}</dd>
            </div>
            <div>
              <dt>{s.numbers_date}</dt>
              <dd>{formatDate(NUMBERS.date, lang)}</dd>
            </div>
          </dl>
        )}
      </section>
    );
  };
  return (
    <main className="wrap">
      <div className="inner">
        <Head heading={s.numbers_heading} lede={t("numbers_lede")} />
        <div className="measures">
          {timing("open-100-mb", "numbers_open", "numbers_open_text", NUMBERS.open_100_mb.runs_ms, "numbers_open_none")}
          {timing("keystroke", "numbers_keystroke", "numbers_keystroke_text", NUMBERS.keystroke.runs_ms)}
          <section className="measure" id="languages" aria-labelledby="h-languages">
            <h2 className="serif" id="h-languages">
              {s.numbers_languages}
            </h2>
            <p>{t("numbers_languages_text")}</p>
            <ul className="chips">
              {LANGUAGES.highlighted.map((name) => (
                <li key={name}>{name}</li>
              ))}
            </ul>
          </section>
          <section className="measure" id="themes" aria-labelledby="h-themes">
            <h2 className="serif" id="h-themes">
              {s.numbers_themes}
            </h2>
            <p>{t("numbers_themes_text")}</p>
            <dl className="facts-list">
              <div>
                <dt>
                  {s.numbers_accents} ({ACCENTS.length})
                </dt>
                <dd>{ACCENTS.map(title).join(", ")}</dd>
              </div>
              <div>
                <dt>
                  {s.numbers_grays} ({GRAYS.length})
                </dt>
                <dd>{GRAYS.map(title).join(", ")}</dd>
              </div>
              <div>
                <dt>
                  {s.numbers_styles} ({STYLES.length})
                </dt>
                <dd>{STYLES.map(title).join(", ")}</dd>
              </div>
            </dl>
          </section>
        </div>
      </div>
    </main>
  );
}

export function NotFoundPage({ lang }: { lang: Lang }) {
  const s = strings(lang);
  const ctx: Context = { lang, system: "mac", values: {} };
  return (
    <main className="wrap">
      <div className="inner">
        <Head heading={s.nf_heading} lede={rich(s.nf_text, ctx)} />
      </div>
    </main>
  );
}
