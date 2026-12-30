"""Find the dependency cycles between the top-level modules of each crate.

A module depends on another when its code outside tests names it through `crate::` or through
enough `super::` to reach the crate's root. A name that `lib.rs` re-exports counts as the module
it comes from. Comments and string literals do not count. An item that `lib.rs` itself defines
belongs to no module, so a cycle through the crate's root is not seen.

Run it for a report; name crates to see the references that hold their cycles together:

    python3 infra/ci/module_cycles.py [crate ...]
"""

from collections import Counter, defaultdict
from pathlib import Path
import re
import sys

CRATES = Path(__file__).resolve().parents[2] / "crates"

# A quote inside a literal must not open another one, so all of them are matched together.
NOT_CODE = re.compile(
    r'//[^\n]*|/\*|b?r(?P<h>#+)".*?"(?P=h)|b?r"[^"]*"|b?"(?:\\.|[^"\\])*"'
    r"|b?'(?:\\[^\n]{1,9}?|[^'\\\n])'", re.S
)
BLOCK_MARKER = re.compile(r"/\*|\*/")
CFG = re.compile(r"#\[cfg(?=\()")
ATTRIBUTE = re.compile(r"\s*#\[")
FROM_ROOT = re.compile(r"\bcrate\s*::\s*|(?<![\w:])(?P<up>(?:super\s*::\s*)+)")
NAME = re.compile(r"\s*(?:r#)?(\w+)")
RE_EXPORT = re.compile(r"\buse\s+(?:crate::|self::)?(\w+)::([^;]+);")
RENAMED = re.compile(r"\buse\s+(?:crate::|self::)?(\w+)\s+as\s+(\w+)\s*;")
PUBLIC = re.compile(r"^pub(?:\([^)]*\))?\s+(?:(?:const|unsafe|async)\s+)*"
                    r"(?:fn|struct|enum|trait|type|const|static|mod|union)\s+(\w+)", re.M)
INLINE = re.compile(r"\bmod\s+\w+\s*(?=\{)")


def code(source):
    """`source` without its comments, literals and test-only items."""
    out, pos = [], 0
    while match := NOT_CODE.search(source, pos):
        out.append(source[pos:match.start()])
        pos = match.end()
        if match[0] == "/*":
            depth = 1
            while depth and (marker := BLOCK_MARKER.search(source, pos)):
                depth += 1 if marker[0] == "/*" else -1
                pos = marker.end()
            if depth:
                pos = len(source)
        out.append(" " if match[0].startswith("/") else '""')
    out.append(source[pos:])
    return without_tests("".join(out))


def closing(source, start):
    """The index after the bracket that closes the one at `start`."""
    depth = 0
    for i in range(start, len(source)):
        if source[i] in "([{":
            depth += 1
        elif source[i] in ")]}":
            depth -= 1
            if not depth:
                return i + 1
    return len(source)


def shipped(predicate):
    """Whether a `cfg` predicate that names `test` can hold outside tests. A feature next to
    `test` is one for tests (`test-support`); a system may be any."""
    predicate = predicate.strip()
    if match := re.match(r"(any|all|not)\s*\((.*)\)$", predicate, re.S):
        parts, depth, at = [], 0, 0
        for i, char in enumerate(match[2] + ","):
            depth += (char == "(") - (char == ")")
            if char == "," and not depth:
                parts.append(match[2][at:i])
                at = i + 1
        parts = [part for part in parts if part.strip()]
        if match[1] == "not":
            return True
        return (any if match[1] == "any" else all)(shipped(part) for part in parts)
    return predicate != "test" and not predicate.startswith("feature")


def without_tests(source):
    out, pos, at = [], 0, 0
    while match := CFG.search(source, at):
        end = closing(source, match.end())
        predicate = source[match.end() + 1:end - 1]
        at = end
        if not re.search(r"\btest\b", predicate) or shipped(predicate):
            continue
        out.append(source[pos:match.start()])
        pos = closing(source, match.start() + 1)
        while attribute := ATTRIBUTE.match(source, pos):
            pos = closing(source, attribute.end() - 1)
        # The item ends at its `;`, at the end of its body, or, for a field, a variant or a
        # match arm, at the comma after it or at the bracket that closes what it is in.
        while pos < len(source):
            char = source[pos]
            if char in ")]}":
                break
            if char in "([{":
                pos = closing(source, pos)
                if char == "{" and not re.match(r"\s*(?:::|;)", source[pos:pos + 40]):
                    break
                continue
            pos += 1
            if char in ";,":
                break
        at = pos
    out.append(source[pos:])
    return "".join(out)


def heads(source, start):
    """The first names of the path or the `{…}` group at `start`."""
    if source[start:start + 1] != "{":
        match = NAME.match(source, start)
        return [match[1]] if match else []
    names, at = [], start + 1
    depth = 0
    for i in range(start, closing(source, start)):
        char = source[i]
        if char in "([{":
            depth += 1
        elif char in ")]}":
            depth -= 1
        if (char == "," and depth == 1) or not depth:
            if match := NAME.match(source, at):
                names.append(match[1])
            at = i + 1
    return names


def is_test_file(path):
    return path.stem in ("tests", "test") or path.stem.endswith("_tests") or "tests" in path.parts


def graph(src):
    """The top-level modules of the crate in `src`, and what each one refers to, counted."""
    files = []
    for path in sorted(src.rglob("*.rs")):
        relative = path.relative_to(src)
        if relative.parts[0] in ("bin", "lib.rs", "main.rs") or is_test_file(relative):
            continue
        files.append((relative, code(path.read_text(encoding="utf8"))))
    modules = {relative.parts[0].removesuffix(".rs") for relative, _ in files}
    exported = {}
    lib = src / "lib.rs"
    if lib.exists():
        root = code(lib.read_text(encoding="utf8"))
        for module, names in RE_EXPORT.findall(root):
            if module in modules:
                exported.update((name, module) for name in re.findall(r"\w+", names))
                if "*" in names:
                    exported.update((name, module) for relative, source in files
                                    if relative.parts[0].removesuffix(".rs") == module
                                    for name in PUBLIC.findall(source))
        exported.update((name, module) for module, name in RENAMED.findall(root)
                        if module in modules)
    uses = defaultdict(Counter)
    for relative, source in files:
        module = relative.parts[0].removesuffix(".rs")
        depth = len(relative.parts) - (relative.name == "mod.rs")
        inline = [(m.start(), closing(source, m.end())) for m in INLINE.finditer(source)]
        for match in FROM_ROOT.finditer(source):
            inside = sum(start < match.start() < end for start, end in inline)
            if match["up"] and match["up"].count("super") != depth + inside:
                continue
            for name in heads(source, match.end()):
                target = name if name in modules else exported.get(name)
                if target and target != module:
                    uses[module][target] += 1
    return modules, uses


def cycles(modules, uses):
    """The groups of modules that all reach each other, the largest first."""
    reach = {}
    for module in modules:
        seen, todo = set(), [module]
        while todo:
            for target in uses.get(todo.pop(), ()):
                if target not in seen:
                    seen.add(target)
                    todo.append(target)
        reach[module] = seen
    groups = {tuple(sorted(other for other in reach[module] if module in reach[other]))
              for module in modules if module in reach[module]}
    return sorted((list(group) for group in groups), key=lambda group: (-len(group), group))


def crates():
    return [src.parent.name for src in sorted(CRATES.glob("*/src"))]


def main(names):
    for crate in names or crates():
        modules, uses = graph(CRATES / crate / "src")
        found = cycles(modules, uses)
        print(f"{crate}: {len(modules)} modules, cycles of {[len(group) for group in found]}")
        if names:
            for group in found:
                for module in group:
                    inside = {to: n for to, n in uses[module].items() if to in group}
                    print(f"  {module} -> " + ", ".join(f"{to} ({n})"
                                                       for to, n in sorted(inside.items())))


if __name__ == "__main__":
    main(sys.argv[1:])
