"""content/languages.json and content/language-ids.json, from glint-syntax."""

import json
import re

from assets.common import REPO, SITE


def languages():
    """The languages glint-syntax recognizes (`LANGUAGES`, in the enum's order) and those
    `GrammarId::of` gives a grammar, by their display names."""
    src = REPO / "crates" / "glint-syntax" / "src"
    language = (src / "language.rs").read_text(encoding="utf-8")
    grammar = (src / "grammar.rs").read_text(encoding="utf-8")
    table = language[language.index("static LANGUAGES"):]
    names = dict(re.findall(r'id: L::(\w+),\s*name: "([^"]+)"', table))
    body = grammar[grammar.index("let id = match language {"):]
    body = body[: body.index("};")]
    highlighted = set()
    for patterns, value in re.findall(r"((?:\s*\|?\s*L::\w+)+)\s*=>\s*([^,\n]+)", body):
        if value.strip().startswith("Self::"):
            highlighted.update(re.findall(r"L::(\w+)", patterns))
    missing = highlighted - set(names)
    if missing:
        raise SystemExit(f"no name for {sorted(missing)}")
    return names, sorted((names[v] for v in highlighted), key=str.casefold)


def language_ids():
    """The name of each language by the id that a manifest writes (`LanguageId::as_str`)."""
    names, _ = languages()
    source = (REPO / "crates" / "glint-syntax" / "src" / "language.rs").read_text(encoding="utf-8")
    body = source[source.index("pub const fn as_str"):]
    return {name: names[variant] for variant, name in
            re.findall(r'Self::(\w+) => "([^"]+)"', body[: body.index("\n    }\n")])}


def write_languages():
    names, highlighted = languages()
    data = {"recognized": len(names), "highlighted": highlighted}
    (SITE / "content" / "language-ids.json").write_text(
        json.dumps(language_ids(), ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    (SITE / "content" / "languages.json").write_text(
        json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(f"content/languages.json: {len(names)} recognized, {len(highlighted)} highlighted")
