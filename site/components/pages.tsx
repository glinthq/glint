// The site's other pages: /install/, /changelog/, /numbers/ and the 404 page.
import { DL } from "@/lib/addresses";
import { formatDate, type Entry } from "@/lib/changelog";
import { INSTALL_ON_LINUX, linuxChecksum, macChecksum, UNQUARANTINE, windowsChecksum } from "@/lib/commands";
import { LANGUAGES, NUMBERS, strings, type Key } from "@/lib/content";
import { ACCENTS, GRAYS, STYLES, title } from "@/lib/look";
import { LANG_INFO, type Lang } from "@/lib/langs";
import { median, run } from "@/lib/numbers";
import { downloadButton, shownSystem, SYSTEM_NAMES, type System } from "@/lib/os";
import { releaseValues, type Release, type SystemFile } from "@/lib/release";
import { rich, type Context } from "@/lib/strings";
import { CommandLine } from "./command-line";
import { ReleaseList } from "./copy-button";
import { Facts, PageHead, Steps, Sub } from "./parts";
import { Badge } from "./ui/badge";
import { buttonVariants } from "./ui/button";

type Shown = keyof typeof SYSTEM_NAMES;

function size(bytes: number, lang: Lang): string {
  const mb = Math.round(bytes / (1024 * 1024));
  return `${mb} ${LANG_INFO[lang].mb}`;
}

function FileFacts({ file, lang }: { file: SystemFile | null; lang: Lang }) {
  const s = strings(lang);
  if (!file) return null;
  return (
    <Facts of={[
      [s.dl_file, <code key="file" dir="ltr">{file.file}</code>],
      [s.dl_size, size(file.bytes, lang)],
      ["SHA-256", file.sha256 ? <code key="sha" dir="ltr">{file.sha256}</code> : null],
    ]} />
  );
}

/** "First launch": what the system asks the first time, in the landing page's words. */
function FirstLaunch({ system, lang, file, ctx }: {
  system: Shown;
  lang: Lang;
  file: SystemFile | null;
  ctx: Context;
}) {
  const s = strings(lang);
  const t = (key: Key) => rich(s[key], ctx);
  return (
    <div className="first">
      <h3 className="label" id={`first-${system}`}>{s.inst_first}</h3>
      {system === "mac" ? (
        <>
          <p>{t("install_intro")}</p>
          <Steps of={[t("install1"), t("install2"), t("install3")]} />
          <p>{t("install_terminal")}</p>
          <CommandLine of={UNQUARANTINE} lang={lang} />
          {file?.sha256 ? (
            <>
              <p>{t("install_checksum")}</p>
              <CommandLine of={macChecksum(file.file)} lang={lang} />
            </>
          ) : null}
        </>
      ) : system === "windows" ? (
        <>
          <p>{t("inst_win_why")}</p>
          <Steps of={[t("install_win1"), t("install_win2")]} />
          {file?.sha256 ? (
            <>
              <p>{t("inst_win_checksum")}</p>
              <CommandLine of={windowsChecksum(file.file)} lang={lang} />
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
  const ctx: Context = { lang, system, values: releaseValues(release) };
  const first = shownSystem(system);
  const order = [first, ...(["mac", "windows", "linux"] as const).filter((x) => x !== first)];
  const mins: Record<Shown, Key> = { mac: "min_mac", windows: "min_windows", linux: "min_linux" };
  return (
    <main className="wrap">
      <div className="inner">
        <PageHead title={s.inst_heading} lede={rich(s.inst_lede, ctx)} />
        <div className="dl">
          {order.map((key) => {
            const button = downloadButton(key, lang, "install", "install");
            const file = release?.[key] ?? null;
            return (
              <section key={key} className="dl-block" id={key} aria-labelledby={`dl-${key}`}>
                <Sub id={`dl-${key}`} a={SYSTEM_NAMES[key]} />
                <p>{rich(s[mins[key]], ctx)}</p>
                <FileFacts file={file} lang={lang} />
                {key === "linux" ? (
                  <>
                    <a className={buttonVariants()} href={`${DL}/download/linux?from=install`} rel="nofollow">
                      {s.dl_archive}
                    </a>
                    {file?.sha256 && (
                      <div className="first">
                        <p className="label">{s.dl_check}</p>
                        <p>{s.dl_compare}</p>
                        <CommandLine of={linuxChecksum(file.file)} lang={lang} />
                        <p>{s.dl_extract}</p>
                      </div>
                    )}
                    <p className="what">{s.install_linux_intro}</p>
                    <CommandLine of={INSTALL_ON_LINUX} lang={lang} />
                  </>
                ) : (
                  <>
                    <a className={buttonVariants()} href={button.href} rel="nofollow" aria-describedby={`warning-${key}`}>
                      {button.label}
                    </a>
                    <p className="note download-warning" id={`warning-${key}`}>{s[`dl_warn_${key}`]}</p>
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
          <PageHead title={s.notes_heading} lede={rich(s.notes_unavailable, ctx)} />
        </div>
      </main>
    );
  }
  return (
    <main className="wrap">
      <div className="inner">
        <PageHead title={s.notes_heading} lede={rich(s.notes_lede, ctx)} />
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
  const { machine } = NUMBERS;
  const timing = (id: string, heading: Key, text: Key, runs: number[], none?: Key) => {
    const mid = median(runs);
    return (
      <section className="measure" id={id} aria-labelledby={`h-${id}`}>
        <Sub id={`h-${id}`} a={s[heading]} />
        <p>{t(text)}</p>
        {mid === null && none ? (
          <p className="note">{t(none)}</p>
        ) : (
          <Facts of={[
            [s.numbers_median, mid === null ? "" : run(mid, lang)],
            [s.numbers_runs, runs.map((r) => run(r, lang)).join(" · ")],
            [s.numbers_command, <code key="command" dir="ltr">{NUMBERS.command}</code>],
            [s.numbers_machine, [machine.model, machine.chip, machine.memory, machine.os].join(", ")],
            [s.numbers_version, NUMBERS.glint],
            [s.numbers_date, formatDate(NUMBERS.date, lang)],
          ]} />
        )}
      </section>
    );
  };
  return (
    <main className="wrap">
      <div className="inner">
        <PageHead title={s.numbers_heading} lede={t("numbers_lede")} />
        <div className="measures">
          {timing("open-100-mb", "numbers_open", "numbers_open_text", NUMBERS.open_100_mb.runs_ms, "numbers_open_none")}
          {timing("keystroke", "numbers_keystroke", "numbers_keystroke_text", NUMBERS.keystroke.runs_ms)}
          <section className="measure" id="languages" aria-labelledby="h-languages">
            <Sub id="h-languages" a={s.numbers_languages} />
            <p>{t("numbers_languages_text")}</p>
            <ul className="chips">
              {LANGUAGES.highlighted.map((name) => (
                <li key={name}>{name}</li>
              ))}
            </ul>
          </section>
          <section className="measure" id="themes" aria-labelledby="h-themes">
            <Sub id="h-themes" a={s.numbers_themes} />
            <p>{t("numbers_themes_text")}</p>
            <Facts of={[
              [`${s.numbers_accents} (${ACCENTS.length})`, ACCENTS.map(title).join(", ")],
              [`${s.numbers_grays} (${GRAYS.length})`, GRAYS.map(title).join(", ")],
              [`${s.numbers_styles} (${STYLES.length})`, STYLES.map(title).join(", ")],
            ]} />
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
        <PageHead title={s.nf_heading} lede={rich(s.nf_text, ctx)} />
      </div>
    </main>
  );
}
