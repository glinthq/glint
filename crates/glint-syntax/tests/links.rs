//! Links in code: `SyntaxTree::links` finds the spans of a text that may name a file or a web
//! address — module specifiers, CSS and HTML references, Markdown links — and `web_addresses` finds
//! `http(s)://` addresses in any text. Whether a path names a file is the resolver's business
//! (glint-lsp), not these spans'.

use std::ops::Range;

use glint_syntax::{LanguageId as L, LinkKind as K, LinkSpan, Rope, web_addresses};

use crate::common::{Marked, marked, parse};

/// Each link is marked, without its quotes: of the row's kind, a web address where it reads
/// `http`. Nothing else is a link.
#[test]
fn each_language_names_its_links() {
    for (language, kind, source) in [
        (
            L::TypeScript,
            K::Module,
            r#"import x from "«./a»";
import "«./b»";
import type { T } from '«./c»';
export * from "«./d»";
export { y } from "«./e»";
const z = import("«./f»");
const w = require("«./g»");
import q = require("«./h»");
import { h } from "«https://esm.sh/preact»";
const s = "./not-a-link";
const name = "./x";
const v = import(name);
const t = require(`./${name}`);
const o = from("hello");
"#,
        ),
        (
            L::JavaScript,
            K::Module,
            r#"import x from "«./a»";
export * from "«./d»";
const z = import("«./f»");
const w = require("«./g»");
const s = "./not-a-link";
require(a, "./two-arguments");
"#,
        ),
        (
            L::TypeScriptReact,
            K::Module,
            "import { A } from \"«@/ui/a»\";\nexport const B = () => <A src=\"./not\" />;\n",
        ),
        (
            L::JavaScriptReact,
            K::Module,
            "import A from \"«./A.jsx»\";\nconst b = <A />;\n",
        ),
        (
            L::Vue,
            K::Module,
            "<template><img :src=\"x\"></template>\n<script setup lang=\"ts\">\nimport A from \
             \"«./A.vue»\";\nimport { b } from \"«@/lib/b»\";\n</script>\n",
        ),
        (
            L::Svelte,
            K::Module,
            "<script>\nimport A from \"«./A.svelte»\";\n</script>\n<A />\n",
        ),
        (
            L::Html,
            K::Module,
            "<script type=\"module\">import a from \"«./m.js»\";</script>\n",
        ),
        (
            L::Css,
            K::Css,
            r#"@import "«a.css»";
@import url(«b.css»);
@import url("«c.css»") screen;
.x { background: url("«img/x.png»"); mask: url(«m.svg»); }
.y { background: url(data:image/png;base64,AAAA); fill: url(#grad); }
"#,
        ),
        (
            L::Scss,
            K::Css,
            "@use \"«parts»\";\n@forward \"«fw»\";\n@import \"«old»\";\n.a { b: url(«x.png»); }\n",
        ),
        (
            L::Less,
            K::Css,
            "@import (reference) \"«a»\";\n@import \"«b.less»\";\n.a { b: url(\"«x.png»\"); }\n",
        ),
        (L::Html, K::Css, "<style>@import \"«s.css»\";</style>\n"),
        (
            L::Html,
            K::Html,
            r##"<link href="«a.css»" rel="stylesheet">
<script src="«/src/main.ts»"></script>
<img src=«x.png» SRC2="no">
<a HREF="«docs/b.html»">b</a>
<a href="#top">t</a>
<a href="mailto:a@b.c">m</a>
<a href="javascript:void(0)">j</a>
<a title="./no.html">n</a>
"##,
        ),
        (
            L::Vue,
            K::Html,
            "<template>\n<img :src=\"logo\" src=\"«./a.png»\">\n</template>\n",
        ),
        (
            L::Svelte,
            K::Html,
            "<img src={logo} alt=\"a\">\n<img src=\"«./b.png»\">\n",
        ),
        // Code in Markdown is an example.
        (
            L::Markdown,
            K::Markdown,
            r#"# Title

See [a](«./a.md»), ![i](«img/x.png» "title") and <«https://example.com/x»>.

[id]: «./b.md»

An anchor [here](«#title»).

Code `import a from "./c"` stays code.

```ts
import d from "./d";
```
"#,
        ),
        // Raw HTML is the document's, in a fence it is an example.
        (
            L::Markdown,
            K::Html,
            "```html\n<img src=\"./a.png\">\n```\n\n<img src=\"«./b.png»\">\n",
        ),
        (
            L::Rust,
            K::Web,
            "// See «https://x.dev/a». And («https://x.dev/a_(b)») too, not ftp://x.dev/f.\n",
        ),
        (
            L::Json,
            K::Web,
            "{ \"$schema\": \"«http://json.example/schema.json»\", \"a\": \"«https://b.dev/x?y=1#z»\" }\n",
        ),
        // Without a grammar.
        (
            L::Ignore,
            K::Web,
            "# Docs at «https://tryglint.dev/docs», and a quote '«https://q.dev/x»'.\n",
        ),
    ] {
        let Marked { text, ranges, .. } = marked(source);
        let link = |range: &Range<usize>| {
            let target = text[range.clone()].to_owned();
            let web = target.starts_with("http");
            LinkSpan {
                range: range.clone(),
                target,
                kind: if web { K::Web } else { kind },
            }
        };
        let want: Vec<LinkSpan> = ranges.iter().map(link).collect();
        let got = if language.has_grammar() {
            let (rope, tree) = parse(language, &text);
            tree.links(&rope, 0..text.len())
        } else {
            web_addresses(&Rope::from_str(&text), 0..text.len())
        };
        assert_eq!(got, want, "{language}");
    }
}

/// The editor asks for the lines in sight. A look back from them may begin inside a character of
/// more than one byte (a Russian comment above an import), as may the range itself.
#[test]
fn links_of_a_range() {
    let long = format!("// {}\nimport a from \"./a\";\n", "я".repeat(600));
    for (before, line) in [
        ("import a from \"./a\";\n", "import b from \"«./b»\";"),
        (long.as_str(), "import { n } from \"«./nope»\";"),
    ] {
        let line = marked(line);
        let text = format!("{before}{}\n", line.text);
        let (rope, tree) = parse(L::TypeScript, &text);
        let start = before.len();
        let got = tree.links(&rope, start..start + line.text.len());
        let got: Vec<Range<usize>> = got.into_iter().map(|link| link.range).collect();
        let want = start + line.ranges[0].start..start + line.ranges[0].end;
        assert_eq!(got, std::slice::from_ref(&want), "{}", line.text);
    }
    let text = marked("яяяяя«https://x.dev/a»");
    let got = web_addresses(&Rope::from_str(&text.text), 1..text.text.len());
    let got: Vec<Range<usize>> = got.into_iter().map(|link| link.range).collect();
    assert_eq!(got, text.ranges);
}
