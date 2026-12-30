"""Keep each crate's remaining String errors visible until it reaches zero."""

import json
from pathlib import Path
import re
import unittest

HERE = Path(__file__).resolve().parent
CRATES = HERE.parents[1] / "crates"
BASELINE = HERE / "string_errors.json"

# Skip comments and literals before looking for the outer error argument.
TOKENS = re.compile(
    r'//[^\n]*|/\*|(?:br|r)(#*)".*?"\1|"(?:\\.|[^"\\])*"|'
    r"'(?:\\.|[^'\\])'|->|\w+|[^\s]", re.S
)


BLOCK_MARKER = re.compile(r"/\*|\*/")


def code_tokens(source):
    pos = 0
    while match := TOKENS.search(source, pos):
        pos = match.end()
        if match[0] == "/*":
            # Rust nests block comments. Quotes and // inside them are plain text.
            depth = 1
            for marker in BLOCK_MARKER.finditer(source, pos):
                depth += 1 if marker[0] == "/*" else -1
                if not depth:
                    pos = marker.end()
                    break
            else:
                return
        elif not match[0].startswith("//"):
            yield match[0]


def count(source):
    if "Result" not in source:
        return 0
    tokens = list(code_tokens(source))
    total = 0
    for i, token in enumerate(tokens):
        if token != "Result":
            continue
        start = i + 1
        if tokens[start:start+2] == [":", ":"]:
            start += 2
        if tokens[start:start+1] != ["<"]:
            continue
        depth = 0
        for j in range(start + 1, len(tokens)):
            t = tokens[j]
            if not depth and t == ",":
                end = j + 1
                while tokens[end:end+1] not in ([">"], [","], []):
                    end += 1
                argument = "".join(tokens[j+1:end])
                total += argument in ("String", "std::string::String", "::std::string::String",
                                      "alloc::string::String", "::alloc::string::String")
                break
            if t in ("<", "(", "[", "{"):
                depth += 1
            elif t in (">", ")", "]", "}"):
                if not depth:
                    break
                depth -= 1
    return total


def counts():
    return {src.parent.name: sum(count(p.read_text(encoding="utf8"))
                                 for p in src.rglob("*.rs"))
            for src in sorted(CRATES.glob("*/src"))}


class StringErrors(unittest.TestCase):
    def test_string_errors_only_go_down(self):
        limits = json.loads(BASELINE.read_text())
        for crate, actual in counts().items():
            with self.subTest(crate=crate):
                self.assertEqual(actual, limits.get(crate, 0),
                                 "Use a typed error or lower the recorded count")

    def test_what_counts_as_a_string_error(self):
        for source, errors in [
            ("fn a() -> Result<(), String> {}", 1),
            ("let _ = f.collect::<Result<_, String>>();", 1),
            ("type A = Result<HashMap<K, V>,\n    std::string::String,>;", 1),
            ("type A = Result<Vec<(u8, String)>, Vec<String>>;", 0),
            ("type A = Result<String>;", 0),
            ("fn a() -> Result<(), Error> { b(c, String::new()) }", 0),
            ("Result<(), /* outer /* inner */ still a comment */ String>", 1),
            ("/* Outer /* inner */ Result<(), String> */", 0),
            ("// Result<(), String>", 0),
            ('let s = r#""Result<(), String>"#;', 0),
        ]:
            with self.subTest(source=source):
                self.assertEqual(count(source), errors)


if __name__ == "__main__":
    unittest.main()
