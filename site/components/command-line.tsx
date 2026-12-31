// A command as the pages show it, with its Copy button.
import type { Command } from "@/lib/commands";
import { strings } from "@/lib/content";
import type { Lang } from "@/lib/langs";
import { CopyButton } from "./copy-button";

export function CommandLine({ of, lang }: { of: Command; lang: Lang }) {
  const s = strings(lang);
  return (
    <div className="cmd" dir="ltr">
      <span>
        <i>$</i>{` ${of.text}`}
      </span>
      <CopyButton text={of.text} label={s.copy} done={s.copied} command={of.name} />
    </div>
  );
}
