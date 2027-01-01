// The landing page, V2. Everything is in the server's HTML: every switch is radio inputs and CSS,
// and the only scripts are two small islands.
import { Download } from "lucide-react";

import cursorDark from "@/brand/cursor-cube-dark.svg";
import cursorLight from "@/brand/cursor-cube-light.svg";
import claude from "@/brand/claude-spark.svg";
import openaiDark from "@/brand/openai-blossom-white.svg";
import openaiLight from "@/brand/openai-blossom-black.svg";
import { ORIGIN } from "@/lib/addresses";
import { INSTALL_ON_LINUX, macChecksum, UNQUARANTINE } from "@/lib/commands";
import { ACP_SOON, CARDS, LANGUAGE_FEATURES, NUMBERS, STATUS, strings, type Key } from "@/lib/content";
import { LANG_INFO, pagePath, type Lang } from "@/lib/langs";
import { ACCENTS, type Look } from "@/lib/look";
import { frameComparison, keystrokeTime, openTime, run } from "@/lib/numbers";
import { downloadButton, otherSystems, shownSystem, type System } from "@/lib/os";
import { releaseValues, versionOf, type Release } from "@/lib/release";
import { rich, type Context } from "@/lib/strings";
import { structuredData } from "@/lib/structured";
import { Languages, LookMemory } from "./look-memory";
import { CommandLine } from "./command-line";
import { ShareLink } from "./copy-button";
import { ChatDemo, ChatsDemo, GitDemo, ImportDemo, LanguageDemo, PaletteDemo, WorkDemo } from "./demos";
import { Cards, Dashes, Fig, Lead, Steps, Switch, Tile } from "./parts";
import { Badge } from "./ui/badge";
import { buttonVariants } from "./ui/button";
import { cardVariants } from "./ui/card";
import { KbdGroup } from "./ui/kbd";
import { HeroTasks, HeroWindow, LookWindow } from "./window";

export type LandingProps = {
  lang: Lang;
  system: System;
  look: Look;
  release: Release | null;
  /** The request's nonce: the policy refuses a script without it, the structured data included. */
  nonce: string | undefined;
};

export function Landing({ lang, system, look, release, nonce }: LandingProps) {
  const s = strings(lang);
  const ru = lang === "ru";
  const version = versionOf(release);
  const ctx: Context = { lang, system, values: releaseValues(release) };
  const t = (key: Key) => rich(s[key], ctx);
  const button = downloadButton(system, lang, "landing", "hero");
  const unsigned = system === "mac" || system === "windows" ? system : undefined;
  const os = shownSystem(system);
  const home = ORIGIN + pagePath(lang, "/");
  const cards = (section: keyof typeof CARDS) => (
    <Cards of={CARDS[section].map((item) => ({ title: s[`${item}_title`], text: t(`${item}_text`) }))} />
  );

  return (
    <>
      <script type="application/ld+json" nonce={nonce}>{structuredData(lang, release)}</script>
      <main className="wrap">
        <section className="hero" aria-labelledby="hero-title">
          {version ? (
            <a className="chip" href={`${pagePath(lang, "/changelog/")}#v${version}`}>
              <i />
              {t("whats_new")}
            </a>
          ) : null}
          <h1 className="h1 serif" id="hero-title">
            {t("h1_line1")} <em>{t("h1_line2")}</em>
          </h1>
          <p className="lede">{t("lede")}</p>
          <div className="cta">
            <a className={buttonVariants()} href={button.href} aria-describedby={unsigned && "hero-warning"} rel={button.external ? "nofollow" : undefined}>
              <Download size={16} strokeWidth={2.2} aria-hidden />
              {button.label}
            </a>
            <a className={buttonVariants({ variant: "ghost" })} href="#install">
              {t("how_to_install")}
            </a>
          </div>
          {unsigned ? (
            <p className="download-warning" id="hero-warning">
              {`${s[`dl_warn_${unsigned}`]} · ${s.first_launch} `}<a href={pagePath(lang, `/install/#${unsigned}`)}>{s.first_launch_link}</a>
            </p>
          ) : null}
          {system === "other" ? (
            <p className="download-warning">
              {s.desktop_note + " "}
              <ShareLink url={home}>{s.send_link}</ShareLink>
            </p>
          ) : null}
          <p className="sys">
            <span>{s.systems_label + " "}</span>
            {otherSystems(system, lang, "landing").map((link, i) => (
              <span key={link.label}>
                {i ? " · " : ""}
                <a href={link.href} rel={link.external ? "nofollow" : undefined}>{link.label}</a>
                {link.external && ` (${link.label === "macOS" ? s.dl_warn_mac : s.dl_warn_windows})`}
              </span>
            ))}
            <span>{`${version ? ` · v${version}` : ""} · ${s.meta_systems}`}</span>
          </p>
        </section>

        <section className="stage" aria-label="Glint">
          <HeroTasks ru={ru} label={s.workspace_chat} />
          <HeroWindow ru={ru} system={system} label={s.window_label} />
          <Fig label={`${s.fig} 1`} className="center cap-wide">
            {t("fig1_wide")}
          </Fig>
          <Fig label={`${s.fig} 1`} className="center cap-narrow">
            {t("fig1_narrow")}
          </Fig>
        </section>

        <div className="inner">
          <div id="features">
            <section className="blk" id="work" aria-labelledby="b-work">
              <Lead id="b-work" a={t("work_lead")} b={t("work_lead2")} />
              <figure className="frame showcase">
                <WorkDemo ru={ru} system={system} s={s} />
              </figure>
              <Fig label={`${s.fig} 2`}>{t("work_caption")}</Fig>
              {cards("work")}
            </section>

            <section className="blk" id="agents-tour" aria-labelledby="b-workspace">
              <Lead id="b-workspace" a={t("workspace_lead")} b={t("workspace_lead2")} />
              <Switch name="agents" aria-labelledby="b-workspace"
                options={[["agents-file", s.workspace_file], ["agents-island", s.workspace_chat]]} />
              <figure className="frame showcase">
                <ChatsDemo ru={ru} system={system} s={s} />
              </figure>
              <Fig label={`${s.fig} 3`}>{t("workspace_caption")}</Fig>
              {cards("chats")}
            </section>

            <section className="blk" aria-labelledby="b-git">
              <Lead id="b-git" a={t("git_lead")} b={t("git_lead2")} />
              <Switch name="diff" aria-label={s.diff_switch}
                options={[["diff-inline", s.diff_inline], ["diff-side", s.diff_side]]} />
              <figure className="frame showcase">
                <GitDemo ru={ru} system={system} s={s} />
              </figure>
              <Fig label={`${s.fig} 4`}>{t("git_caption")}</Fig>
              {cards("review")}
            </section>

            <section className="blk" aria-labelledby="b-agent">
              <div className="agents2">
                <div className="sticky">
                  <Lead id="b-agent" a={t("agent_lead")} b={t("agent_lead2")} />
                  <div className={`picker ${cardVariants({ padding: "none" })}`}>
                    <div className="pk">
                      <Tile>
                        <img src={claude.src} width={22} height={22} alt="" />
                      </Tile>
                      <b>Claude Code</b>
                      <code dir="ltr">claude</code>
                    </div>
                    <div className="pk">
                      <Tile>
                        <img className="l-only" src={openaiLight.src} width={40} height={40} alt="" />
                        <img className="d-only" src={openaiDark.src} width={40} height={40} alt="" />
                      </Tile>
                      <b>OpenAI Codex</b>
                      <code dir="ltr">codex</code>
                    </div>
                    <div className="pk">
                      <Tile>
                        <img className="l-only" src={cursorLight.src} width={19} height={22} alt="" />
                        <img className="d-only" src={cursorDark.src} width={19} height={22} alt="" />
                      </Tile>
                      <b>Cursor · Grok Build</b>
                      <code dir="ltr">{os === "windows" ? "agent.exe" : "cursor-agent"}</code>
                    </div>
                    <div className="pk">
                      <span className="mk dash" aria-hidden="true">
                        +
                      </span>
                      <span>{s.f3_soon}</span>
                      {ACP_SOON ? <Badge>{s.soon}</Badge> : null}
                    </div>
                  </div>
                  <Dashes of={[t("f3_point1"), t("f3_point2"), t("f3_point3")]} />
                </div>
                <div className="agent-example">
                  <figure className="frame">
                    <ChatDemo ru={ru} system={system} s={s} />
                  </figure>
                  <Fig label={`${s.fig} 5`}>{t("agent_caption")}</Fig>
                </div>
              </div>
              {cards("agents")}
            </section>

            <section className="blk" aria-labelledby="b-lsp">
              <Lead id="b-lsp" a={t("lsp_lead")} b={t("lsp_lead2")} />
              <div className="lsp">
                <div className="vt" role="radiogroup" aria-label={s.lsp_switch}>
                  {LANGUAGE_FEATURES.map((key) => (
                    <label key={key}>
                      <input type="radio" name="lsp" id={`lsp-${key.replace("_", "-")}`} defaultChecked={key === "completion"} />
                      <b>{s[`lsp_${key}`]}</b>
                      <span>{s[`lsp_${key}_text`]}</span>
                    </label>
                  ))}
                </div>
                <div>
                  <figure className="frame">
                    <LanguageDemo ru={ru} system={system} s={s} />
                  </figure>
                  <Fig label={`${s.fig} 6`}>{t("lsp_caption")}</Fig>
                </div>
              </div>
            </section>

            <Numbers lang={lang} />

            <section className="blk near" aria-label={s.langs_label}>
              <p className="figl">
                <b>{s.langs_fig}</b>
                {s.langs_text}
              </p>
              <Languages />
            </section>

            <section className="blk" aria-labelledby="b-isl">
              <Lead id="b-isl" a={t("isl_lead")} b={t("isl_lead2")} />
              <Switch name="pop" aria-label={s.pop_switch} options={(
                [
                  ["all", "pop_all", "⌘P"],
                  ["actions", "pop_actions", "⇧⌘P"],
                  ["search", "pop_search", "⇧⌘F"],
                ] as const
              ).map(([id, key, chord]) => [`pop-${id}`, <>{s[key]} <KbdGroup chord={chord} system={system} /></>])} />
              <figure className="frame showcase">
                <PaletteDemo ru={ru} system={system} s={s} />
              </figure>
              <Fig label={`${s.fig} 7`}>
                {t("popup_caption")} {t(os === "mac" ? "isl_keys_mac" : "isl_keys_other")}
              </Fig>
            </section>

            <section className="blk twocol" aria-labelledby="b-keys">
              <div>
                <Lead id="b-keys" a={t("keys_lead")} b={t("keys_lead2")} />
                <Steps of={[
                  t("keys_step1"),
                  <>
                    {t("keys_step2")}
                    <span className="src">
                      <span>VS Code</span>
                      <span>Cursor</span>
                      <span>Zed</span>
                      <span>{s.keys_jetbrains}</span>
                      <span>Sublime Text</span>
                    </span>
                  </>,
                  t("keys_step3"),
                ]} />
              </div>
              <div className="sticky">
                <figure className="frame">
                  <ImportDemo ru={ru} system={system} s={s} />
                </figure>
                <Fig label={`${s.fig} 8`}>{t("keys_caption")}</Fig>
              </div>
            </section>

            <MakeItYours lang={lang} system={system} look={look} ctx={ctx} />
          </div>
        </div>
      </main>

      <StatusAndInstall lang={lang} system={system} release={release} ctx={ctx} />
    </>
  );
}

function Numbers({ lang }: { lang: Lang }) {
  const s = strings(lang);
  const open = openTime(NUMBERS.open_100_mb, lang);
  const key = keystrokeTime(NUMBERS.keystroke, lang);
  const numbers = pagePath(lang, "/numbers/");
  const clock = frameComparison(NUMBERS, lang, s);
  return (
    <section className="blk" aria-label={s.stats_label}>
      {clock && key ? (
        <a
          className="num pace"
          aria-label={`${key} ${clock.machine} ${clock.text} ${s.stats_how}`}
          href={`${numbers}#keystroke`}
          data-ms={clock.ms}
          data-interval={clock.interval}
          data-metric={run(clock.ms, lang)}
          data-frame={`120 ${LANG_INFO[lang].hz} · ${run(clock.interval, lang)}`}
        >
          <figure>
            <div className="serif" aria-hidden="true">
              <em>{key}</em>
            </div>
            <figcaption className="figl">
              <b>{clock.machine}</b>
              {` ${clock.text} `}<u>{s.stats_how}</u>
            </figcaption>
          </figure>
        </a>
      ) : null}
      <div className="nums">
        {open ? (
          <a className="num" href={`${numbers}#open-100-mb`}>
            <b>{open}</b>
            <span>{s.stat1_text}</span>
            <small>{s.stats_how}</small>
          </a>
        ) : null}
        <a className="num" href={`${numbers}#languages`}>
          <b>{s.stat3_value}</b>
          <span>{s.stat3_text}</span>
          <small>{s.stats_counted}</small>
        </a>
        <a className="num" href="#look">
          <b>{s.stat4_value}</b>
          <span>{s.stat4_text}</span>
          <span className="dotstrip" aria-hidden="true">
            {ACCENTS.map((a) => (
              <i key={a} className={`sw-${a}`} />
            ))}
          </span>
          <small>{s.stats_which}</small>
        </a>
      </div>
    </section>
  );
}

function MakeItYours({ lang, system, look, ctx }: { lang: Lang; system: System; look: Look; ctx: Context }) {
  const s = strings(lang);
  const t = (key: Key) => rich(s[key], ctx);
  return (
    <section className="blk" id="look" aria-labelledby="b-look">
      <Lead id="b-look" a={t("look_lead")} b={t("look_lead2")} />
      <div className="look">
        <LookMemory lang={lang} look={look} />
        <div>
          <LookWindow ru={lang === "ru"} system={system} label={s.look_window} />
          <Fig label={`${s.fig} 9`}>{t("look_caption")}</Fig>
        </div>
      </div>
    </section>
  );
}

function StatusAndInstall({ lang, system, release, ctx }: { lang: Lang; system: System; release: Release | null; ctx: Context }) {
  const s = strings(lang);
  const t = (key: Key) => rich(s[key], ctx);
  const os = shownSystem(system);
  const next = LANG_INFO[lang].dir === "rtl" ? " ←" : " →";
  const def = (key: "mac" | "windows" | "linux") => (os === key ? "def" : "");
  const dmg = release?.mac ?? null;
  return (
    <section className="band" aria-labelledby="b-status">
      <div className="wrap">
        <div className="inner band-in">
          <Lead id="b-status" a={t("status_lead")} b={t("status_lead2")} />
          <div className="spec">
            {STATUS.map(([name, text, kind, state]) => (
              <div key={name} className="cell">
                <b>{s[name]}</b>
                <span>{t(text)}</span>
                <span className={`state ${kind}`}>
                  {`${kind === "no" ? "○" : "●"} ${s[state]}`}
                </span>
              </div>
            ))}
          </div>

          <div className="inst" id="install">
            <Lead id="install-title" a={t("install_lead")} b={t("install_lead2")} />
            <div className="osbox">
              <nav className="seg ostabs" aria-label={s.install_tabs}>
                <a className={`t-mac ${def("mac")}`} href="#install-mac">
                  macOS
                </a>
                <a className={`t-windows ${def("windows")}`} href="#install-windows">
                  Windows
                </a>
                <a className={`t-linux ${def("linux")}`} href="#install-linux">
                  Linux
                </a>
              </nav>
              <div className={`ospanel ${def("mac")}`} id="install-mac">
                <div className="twocol">
                  <div>
                    <p><a href={pagePath(lang, "/install/#mac")}>{downloadButton("mac", lang, "install", "install").label + next}</a></p>
                    <p>{t("install_intro")}</p>
                    <Steps of={[t("install1"), t("install2"), t("install3")]} />
                  </div>
                  {/* On a phone these lines stay on the install page: there is no Terminal to paste them into. */}
                  <div className="shell">
                    <p>{t("install_terminal")}</p>
                    <CommandLine of={UNQUARANTINE} lang={lang} />
                    {dmg?.sha256 ? (
                      <>
                        <p>{t("install_checksum")}</p>
                        <CommandLine of={macChecksum(dmg.file)} lang={lang} />
                        <p className="hash">{dmg.sha256}</p>
                      </>
                    ) : null}
                  </div>
                </div>
              </div>
              <div className={`ospanel ${def("windows")}`} id="install-windows">
                <p><a href={pagePath(lang, "/install/#windows")}>{downloadButton("windows", lang, "install", "install").label + next}</a></p>
                <p>{t("install_win_intro")}</p>
                <Steps of={[t("install_win1"), t("install_win2")]} />
              </div>
              <div className={`ospanel ${def("linux")}`} id="install-linux">
                <p><a href={pagePath(lang, "/install/#linux")}>{s.dl_archive + (release?.linux?.sha256 ? " · SHA-256" : "") + next}</a></p>
                <p>{t("install_linux_intro")}</p>
                <CommandLine of={INSTALL_ON_LINUX} lang={lang} />
                <p>{t("install_linux_after")}</p>
              </div>
              <p className="note after">{t("install_after")}</p>
              <p className="more">
                <a href={pagePath(lang, "/install/")}>{t("install_more")}</a>
              </p>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}

