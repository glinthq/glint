//! Matching tags: `SyntaxTree::tag_pair` finds the opening and closing tag names of the element
//! whose tag holds an offset, in HTML, XML, Vue, Svelte, the HTML of a PHP file and JSX.

use glint_syntax::{LanguageId as L, TagPair};

use crate::common::{marked, parse};

const JSX: [L; 3] = [L::JavaScript, L::JavaScriptReact, L::TypeScriptReact];

/// From every caret in the two tags, their marked names.
#[test]
fn tags_pair_in_every_markup_language() {
    for (languages, source) in [
        // From every part of the tags, but not from the text between them.
        (
            &[L::Html] as &[L],
            "<main>\nˇ<«dˇivˇ» clˇass=\"ˇa\"ˇ>some text</«dˇiv»ˇ>\n</main>\n",
        ),
        (&[L::Html], "<«mˇain»>\n<div>text</div>\nˇ</«mˇain»>\n"),
        // One name in itself pairs by the tree.
        (&[L::Html], "<div><«dˇiv»></«dˇiv»></div>"),
        (&[L::Html], "<«dˇiv»><div></div></«dˇiv»>"),
        (
            &[L::Xml],
            "<svg xmlns=\"http://www.w3.org/2000/svg\">\n  <«rˇect» ˇx=\"1\"></«rect»>\n</svg>\n",
        ),
        (
            &[L::Xml],
            "<svg>\n  <«svg:g» a=\"b\">text</«svˇg:g»>\n</svg>\n",
        ),
        (&[L::Xml], "<«sˇvg»>\n  <e/>\n</«svg»>\n"),
        (
            &[L::Vue],
            "<template>\n  <div>\n    <«sˇpan»>hi</«span»>\n  </div>\n</template>\n",
        ),
        // A directive's value is JavaScript inside the tag.
        (
            &[L::Vue],
            "<template>\n  <«div» :class=\"{ acˇtive }\">\n    hi\n  </«div»>\n</template>\n",
        ),
        (
            &[L::Vue],
            "<«teˇmplate»>\n  <i>hi</i>\n</«template»>\n<script>\nlet a = 1\n</script>\n",
        ),
        (
            &[L::Svelte],
            "<div>{#if x}<«sˇpan»>y</«span»>{/if}</div>\n<script>let x = 1;</script>\n",
        ),
        (
            &[L::Svelte],
            "<«div» class=\"a\">{#if x}<i>y</i>{/if}</«dˇiv»>\n",
        ),
        // The HTML around PHP code is one document.
        (
            &[L::Php],
            "<?php $title = 'Home'; ?>\n<ul class=\"menu\">\n  <«li»>One</«lˇi»>\n</ul>\n",
        ),
        (
            &[L::Php],
            "<«uˇl» class=\"<?= $c ?>\">\n<?php foreach ($items as $i): ?>\n  <li><?= $i \
             ?></li>\n<?php endforeach; ?>\n</«uˇl»>\n<p><?= $a ?></p>\n",
        ),
        (
            &[L::Php],
            "<ul class=\"<?= $c ?>\">\n<?php foreach ($items as $i): ?>\n  <«lˇi»><?= $i \
             ?></«lˇi»>\n<?php endforeach; ?>\n</ul>\n<p><?= $a ?></p>\n",
        ),
        (
            &JSX,
            "const a = (\n  <«Foo.Bˇar» x={ˇ1}>\n    <div>text</div>\n  </«Foo.Bar»>\n);\n",
        ),
        (&JSX, "const a = <Foo.Bar><«div»>text</«ˇdiv»></Foo.Bar>;\n"),
        (&JSX, "const a = <b><«svg:ˇrect»></«svg:rect»></b>;\n"),
        // In a fragment, which has no name.
        (&JSX, "const b = <><«sˇpan»>x</«span»></>;\n"),
    ] {
        let source = marked(source);
        let [open, close] = &source.ranges[..] else {
            panic!("two names: {}", source.text)
        };
        let want = TagPair {
            open: open.clone(),
            close: close.clone(),
        };
        for language in languages {
            let (rope, tree) = parse(*language, &source.text);
            for caret in &source.places {
                let got = tree.tag_pair(&rope, *caret);
                assert_eq!(got.as_ref(), Some(&want), "{language} at {caret}: {rope}");
            }
        }
    }
}

/// Typing in the name at the caret changes no other tag.
#[test]
fn tags_without_a_pair() {
    for (languages, source) in [
        // The text of an element.
        (&[L::Html] as &[L], "<div>some ˇtext</div>\n"),
        (&[L::Xml], "<g>teˇxt</g>\n"),
        (&JSX, "const a = <div>teˇxt</div>;\n"),
        // One tag without the other.
        (
            &[L::Html],
            "<section>\n<dˇiv>unclosed\n<bˇr>\n<iˇmg src=\"x\">\n<Fˇoo />\n</section>\n",
        ),
        (&[L::Xml], "<svg><ˇe/></svg>\n"),
        (&JSX, "const a = <Fˇoo />;\nconst b = ˇ<ˇ>x</ˇ>;\n"),
        // A tag being typed is not paired with the end of the next one, or of the one around it,
        // as error recovery would.
        (&[L::Html], "<div>\n  <bˇ\n  <b>x</b>\n</div>\n"),
        (&[L::Html], "<p>Download: <pˇ</p>"),
        (&[L::Html], "<div><spˇan<span>a</span></div>"),
        (&[L::Xml], "<svg><gˇx<g></g></svg>"),
        (
            &[L::TypeScriptReact],
            "const a = <Box>\n  <Buttonˇ\n  <Button>a</Button>\n</Box>;\n",
        ),
        (&JSX, "const a = (\n  <Box>\n    <Button>ˇ\n  </Bˇox>\n);\n"),
        (&JSX, "const a = <dˇiv>x</span>;\n"),
        (&JSX, "const a = <é></ˇab>;\n"),
        // Raw and fenced HTML in Markdown.
        (
            &[L::Markdown],
            "# T\n\n<dˇetails>\n<sˇummary>x</summary>\n</details>\n\n```html\n<dˇiv>x</div>\n```\n",
        ),
        (&[L::Php], "<?php $tˇitle = 'Home'; ?>\n<p>x</p>\n"),
        // Generics.
        (
            &[L::TypeScriptReact],
            "const f = ˇ<ˇTˇ,>(x: T) => x;\nlet y: Arrayˇ<ˇstringˇ>ˇ = [];\nconst g = <ˇUˇ extends \
             object>(u: U) => u;\n",
        ),
    ] {
        let source = marked(source);
        for language in languages {
            let (rope, tree) = parse(*language, &source.text);
            for caret in &source.places {
                let got = tree.tag_pair(&rope, *caret);
                assert_eq!(got, None, "{language} at {caret}: {rope}");
            }
        }
    }
}

/// Finding the pair of 100 tags spread over a 10,000-line HTML file.
///
/// Budget (`cargo perf-test`): under 1 ms a tag, so under 100 ms an iteration.
#[glint_perf_macros::perf]
fn pair_lookup_is_fast() {
    let block = "<section class=\"row\">\n  <div id=\"item\" data-x=\"1\">\n    <span>text</span>\n    <a href=\"#\">link</a>\n  </div>\n</section>\n";
    let mut src = String::from("<!DOCTYPE html>\n<html>\n<body>\n");
    while src.lines().count() < 10_000 {
        src.push_str(block);
    }
    src.push_str("</body>\n</html>\n");
    let (rope, tree) = parse(L::Html, &src);
    let offsets: Vec<usize> = src.match_indices("<span").map(|(at, _)| at + 2).collect();
    assert!(offsets.len() > 1000);
    let step = offsets.len() / 100;
    for i in 0..100 {
        let offset = offsets[i * step];
        assert!(tree.tag_pair(&rope, offset).is_some(), "a pair at {offset}");
    }
}
