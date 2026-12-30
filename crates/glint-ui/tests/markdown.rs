//! Markdown that somebody else wrote: drawing it asks the network for nothing, and each picture it
//! names is a link.

extern crate gpui_kit as gpui;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use glint_platform::crash;
use glint_platform::seeds::{self, Rng};
use glint_ui::TOOLTIP_MAX_WIDTH;
use glint_ui::markdown::{self, Growing, Opens, for_view, links_by_name};
use gpui_kit::base::TextView;
use gpui_kit::base::text::{CaretAffinity, TextViewState};
use gpui_kit::http_client::{FakeHttpClient, Response};
use gpui_kit::{
    AppContext as _, Bounds, Context, Entity, Image, ImageFormat, InteractiveElement as _,
    IntoElement, Modifiers, MouseButton, ParentElement, Pixels, Point, Render, SharedString,
    Styled, TestAppContext, VisualTestContext, Window, div, point, px, size,
};

const LINE: Pixels = px(20.);

/// Addresses, in the order they were met.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn add(&self, address: &str) {
        self.0.lock().expect("the log").push(address.to_string());
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().expect("the log"))
    }
}

/// Text views, one under the other, `width` wide, their text in lines of [`LINE`].
struct Page {
    views: Box<dyn Fn() -> Vec<TextView>>,
    width: Pixels,
    /// Where each link drawn goes, when that is asked.
    links: Option<Log>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let views = (self.views)().into_iter().map(|view| {
            let Some(links) = self.links.clone() else {
                return view;
            };
            view.link(move |link, _| {
                links.add(&link.url);
                Some(link.clone())
            })
        });
        div()
            .m(px(40.))
            .w(self.width)
            .text_size(px(12.))
            .line_height(LINE)
            .child(div().debug_selector(|| "text".into()).children(views))
    }
}

/// A page that was drawn until nothing more was asked for.
struct Drawn<'a> {
    cx: &'a mut VisualTestContext,
    /// The addresses the app was asked to fetch.
    asked: Vec<String>,
    /// Where each link goes, in the order of the text.
    links: Vec<String>,
}

impl Drawn<'_> {
    fn text(&mut self) -> Bounds<Pixels> {
        self.cx.debug_bounds("text").expect("the text")
    }

    /// A point on the text's first word.
    fn start(&mut self) -> Point<Pixels> {
        self.text().origin + point(px(4.), LINE / 2.)
    }

    /// Lets a few frames pass, for what comes with the pointer.
    fn frames(&mut self) {
        for _ in 0..3 {
            self.cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
            });
            self.cx.run_until_parked();
        }
    }

    /// Puts the pointer at `place` and leaves it there for so many milliseconds.
    fn rest(&mut self, place: Point<Pixels>, milliseconds: u64) {
        self.cx.simulate_mouse_move(place, None, Modifiers::none());
        self.frames();
        let time = Duration::from_millis(milliseconds);
        self.cx.executor().advance_clock(time);
        self.frames();
    }

    /// A point on the first of `words` in the text `state` holds.
    fn on(&mut self, state: &Entity<TextViewState>, words: &str) -> Point<Pixels> {
        let caret = self.cx.update(|_, cx| {
            let state = state.read(cx);
            let at = state.rendered_text().source().find(words)?;
            state.bounds_for_source_offset(at, CaretAffinity::Downstream)
        });
        caret.expect(words).center() + point(px(2.), px(0.))
    }
}

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_ui::init(cx);
    });
}

/// Draws what `view` makes on a page of its own, and lists its links.
fn draw(
    cx: &mut TestAppContext,
    width: Pixels,
    view: impl Fn() -> TextView + 'static,
) -> Drawn<'_> {
    let links = Log::default();
    let mut drawn = draw_page(cx, width, move || vec![view()], Some(links.clone()));
    drawn.links = links.take();
    drawn.links.dedup();
    drawn
}

/// Draws what `views` makes on a page of its own, their links as they have them.
fn draw_page(
    cx: &mut TestAppContext,
    width: Pixels,
    views: impl Fn() -> Vec<TextView> + 'static,
    links: Option<Log>,
) -> Drawn<'_> {
    let asked = Log::default();
    let log = asked.clone();
    let client = FakeHttpClient::create(move |request| {
        log.add(&request.uri().to_string());
        let missing = Response::builder().status(404).body(Default::default());
        std::future::ready(missing.map_err(Into::into))
    });
    cx.update(|cx| cx.set_http_client(client));
    let page = Page {
        views: Box::new(views),
        width,
        links: links.clone(),
    };
    let (_, cx) = cx.add_window_view(move |_, _| page);
    cx.simulate_resize(size(px(900.), px(3000.)));
    for _ in 0..4 {
        cx.run_until_parked();
        // Of the last frame only.
        links.as_ref().map(Log::take);
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    Drawn {
        asked: asked.take(),
        links: Vec::new(),
        cx,
    }
}

/// Draws `text` as Glint draws what others wrote.
fn draw_view<'a>(cx: &'a mut TestAppContext, text: &str, opens: Opens) -> Drawn<'a> {
    let text = SharedString::from(text.to_string());
    draw(cx, px(700.), move || {
        markdown::view("page", text.clone(), opens)
    })
}

/// The state of a view that shows `text` as it is.
fn state(cx: &mut TestAppContext, text: &str) -> Entity<TextViewState> {
    cx.new(|cx| TextViewState::markdown(text, cx).hit_testable(true))
}

/// Draws what `state` holds as Glint draws what others wrote.
fn draw_state<'a>(
    cx: &'a mut TestAppContext,
    state: &Entity<TextViewState>,
    width: Pixels,
) -> Drawn<'a> {
    let state = state.clone();
    draw(cx, width, move || markdown::view_of(&state))
}

/// Every way Markdown and its HTML have to name a picture on the web.
const EVERY_WAY: &str = r#"A picture ![inline](https://pictures.example/inline.png) in a line.

![alone](https://pictures.example/alone.png)

![not safe](http://pictures.example/plain-http.png)

## A heading ![heading](https://pictures.example/heading.png)

- an item ![item](https://pictures.example/item.png)

| a table |
| --- |
| ![cell](https://pictures.example/cell.png) |

> a quote ![quote](https://pictures.example/quote.png)

**bold ![bold](https://pictures.example/bold.png)**

By name: ![named][full], ![collapsed][] and ![shortcut]

A tag <img src="https://pictures.example/tag.png" alt="tag"> in a line.

<p align="center"><img src="https://pictures.example/block.png" alt="block"></p>

<img src="https://pictures.example/sized.png" alt="sized" width="40" height="40">

<picture><source srcset="https://pictures.example/dark.png"><img src='https://pictures.example/light.png'></picture>

[full]: https://pictures.example/full.png
[collapsed]: https://pictures.example/collapsed.png
[shortcut]: https://pictures.example/shortcut.png
"#;

/// The end of each address in [`EVERY_WAY`], in the order of the text.
const WAYS: [&str; 15] = [
    "inline",
    "alone",
    "plain-http",
    "heading",
    "item",
    "cell",
    "quote",
    "bold",
    "full",
    "collapsed",
    "shortcut",
    "tag",
    "block",
    "sized",
    "light",
];

/// The address in [`EVERY_WAY`] that ends in `way`.
fn address(way: &str) -> String {
    let scheme = if way == "plain-http" { "http" } else { "https" };
    format!("{scheme}://pictures.example/{way}.png")
}

/// Glint's views ask for no picture, not even one whose text still has them, and in a text made for
/// them each is a link to where it is. The kit's own view asks for every one, so a request would be
/// seen here.
#[gpui_kit::test]
fn a_picture_is_a_link_and_is_not_fetched(cx: &mut TestAppContext) {
    setup(cx);
    for opens in [Opens::Web, Opens::WebAndFiles] {
        let drawn = draw_view(cx, EVERY_WAY, opens);
        assert_eq!(drawn.asked, Vec::<String>::new(), "{opens:?}");
        assert_eq!(drawn.links, WAYS.map(address), "{opens:?}");
    }
    let state = state(cx, EVERY_WAY);
    let mut left = draw_state(cx, &state, px(700.));
    assert_eq!(left.asked, Vec::<String>::new());
    assert_eq!(left.links, Vec::<String>::new());
    assert!(left.text().size.height > LINE * 15., "it was drawn");

    #[expect(clippy::disallowed_methods, reason = "what Glint does not draw with")]
    let kits = draw(cx, px(700.), || TextView::markdown("page", EVERY_WAY));
    for way in WAYS {
        assert!(kits.asked.contains(&address(way)), "{way}");
    }
}

/// A click opens the picture, with the left button or the middle one, and nothing opens before it.
#[gpui_kit::test]
fn a_click_opens_the_picture(cx: &mut TestAppContext) {
    setup(cx);
    let mut drawn = draw_view(
        cx,
        "![the plan](https://pictures.example/plan.png) is new.",
        Opens::Web,
    );
    let plan = drawn.start();
    assert_eq!(drawn.cx.opened_url(), None);
    drawn.cx.simulate_click(plan, Modifiers::none());
    assert_eq!(
        drawn.cx.opened_url().as_deref(),
        Some("https://pictures.example/plan.png")
    );

    let text = "The old one: ![before](http://pictures.example/old.png).";
    let state = state(cx, &for_view(text, Opens::Web));
    let mut drawn = draw_state(cx, &state, px(700.));
    let old = drawn.on(&state, "before");
    for click in [
        VisualTestContext::simulate_mouse_down,
        VisualTestContext::simulate_mouse_up,
    ] {
        click(drawn.cx, old, MouseButton::Middle, Modifiers::none());
    }
    assert_eq!(
        drawn.cx.opened_url().as_deref(),
        Some("http://pictures.example/old.png")
    );
}

/// A picture among a link's words (a badge) is words of that link. A link by name goes where its
/// name says, as the kit's view alone would not have it, and one that goes nowhere is words.
#[gpui_kit::test]
fn a_badge_and_a_link_by_name_go_where_the_text_says(cx: &mut TestAppContext) {
    setup(cx);
    let run: &[&str] = &["https://ci.example/run"];
    let docs: &[&str] = &[
        "https://docs.example/d",
        "https://docs.example/docs",
        "https://docs.example/the",
    ];
    #[rustfmt::skip]
    let cases = [
        ("[![build](https://badges.example/build.png)](https://ci.example/run)", run),
        ("[![build](https://badges.example/build.png)][ci]\n\n[ci]: https://ci.example/run", run),
        ("[![build][badge]](https://ci.example/run)\n\n[badge]: https://badges.example/build.png", run),
        ("[The build ![build](https://badges.example/build.png) of main](https://ci.example/run)", run),
        ("[<img src=\"https://badges.example/build.png\" alt=\"build\">](https://ci.example/run)", run),
        ("Its <a href=\"https://ci.example/run\"><img src=\"https://badges.example/build.png\"></a>.", run),
        ("<p><a href=\"https://ci.example/run\"><img src=\"https://badges.example/build.png\"></a></p>", run),
        ("[docs][d], [docs] and [_the_ docs][]\n\n\
          > [d]: https://docs.example/d\n\n\
          [docs]: https://docs.example/docs\n[*the* docs]: https://docs.example/no\n\
          [_the_ docs]: https://docs.example/the \"The docs\"", docs),
    ];
    for (text, links) in cases {
        let drawn = draw_view(cx, text, Opens::Web);
        assert_eq!(drawn.asked, Vec::<String>::new(), "{text}");
        assert_eq!(drawn.links, links, "{text}");
    }
    for text in ["[docs]()", "[docs](<>)", "<a href=\"\">docs</a> are here"] {
        let given = SharedString::from(text);
        let view = move || vec![markdown::view("page", given.clone(), Opens::Web)];
        let mut drawn = draw_page(cx, px(700.), view, None);
        let docs = drawn.start();
        drawn.cx.simulate_click(docs, Modifiers::none());
        assert_eq!(drawn.cx.opened_url(), None, "{text}");
    }
}

/// For a view with a rule of its own for pictures, links by name get their addresses and nothing
/// else changes, not even a line.
#[test]
fn links_by_name_alone_get_their_addresses() {
    let text = "[It][n], [n][], [n] and [![a][n]\n*b*][the\n  name]: ![a][n], \
                ![b](https://pictures.example/b.png) <img src=\"https://pictures.example/c.png\">\n\n\
                [n]: https://docs.example/n\n[The name]: /name\n";
    assert_eq!(
        links_by_name(text),
        "[It](<https://docs.example/n>), [n](<https://docs.example/n>), \
         [n](<https://docs.example/n>) and [![a][n]\n*b*](</name>\n): ![a][n], \
         ![b](https://pictures.example/b.png) <img src=\"https://pictures.example/c.png\">\n\n\
         [n]: https://docs.example/n\n[The name]: /name\n"
    );
    for (text, linked) in [
        // The name is on two lines where it gets its address too.
        (
            "See [a \\[b\\] c].\n\n1. [a \\[b\\]\n   c]: /name",
            "See [a \\[b\\] c](</name>).\n\n1. [a \\[b\\]\n   c]: /name",
        ),
        // A browser passes over a tab and a line break in an address.
        (
            "[a]\n\n[a]: /n&Tab;a&#10;me",
            "[a](</name>)\n\n[a]: /n&Tab;a&#10;me",
        ),
    ] {
        assert_eq!(links_by_name(text), linked);
    }
    for text in ["[n]\n: /name", "\\[n]: /name [n]", "a [n]: /name"] {
        assert_eq!(links_by_name(text), text);
    }
}

/// A picture of a few points.
const DOT: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"/>";

/// 40 by 40, written into the text, as the CSS server writes its browser-support icons.
const WRITTEN_IN: &str = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI0MCIgaGVpZ2h0PSI0MCI+PHJlY3Qgd2lkdGg9IjQwIiBoZWlnaHQ9IjQwIi8+PC9zdmc+";

/// A picture written into the text itself asks nobody for anything, so it is drawn.
#[gpui_kit::test]
fn a_picture_written_into_the_text_is_drawn(cx: &mut TestAppContext) {
    setup(cx);
    for text in [
        format!("![dot]({WRITTEN_IN})"),
        format!("A dot <img src=\"{WRITTEN_IN}\" alt=\"dot\"> in a line"),
        format!("<p><img src=\"{WRITTEN_IN}\" alt=\"dot\"></p>"),
    ] {
        let mut drawn = draw_view(cx, &text, Opens::Web);
        let shown = drawn.text();
        assert!(shown.size.height >= px(40.), "{text}: {shown:?}");
        assert_eq!(drawn.asked, Vec::<String>::new(), "{text}");
        assert_eq!(drawn.links, Vec::<String>::new(), "{text}");
    }
    // One that cannot be read is not there, and is not asked for either.
    let mut broken = draw_view(cx, "![dot](data:image/png;base64,AAAA)", Opens::Web);
    assert!(broken.text().size.height < px(40.));
    assert_eq!(broken.asked, Vec::<String>::new());
}

/// Resting on a link shows where it goes, whatever the text calls it, and a click opens what it
/// showed. How an address is shown is a table in `markdown.rs` itself.
#[gpui_kit::test]
fn resting_on_a_link_shows_its_address(cx: &mut TestAppContext) {
    setup(cx);
    // The links as the view has them: `draw` would put a rule of its own on them.
    let text = "[https://bank.example](https:&Tab;//other&#10;.example/docs)";
    let view = move || vec![markdown::view("page", text, Opens::Web)];
    let mut drawn = draw_page(cx, px(700.), view, None);
    let shown = "link-address-https://other.example/docs";
    // A pointer that passes over a link shows nothing, the second time too.
    let (link, nowhere) = (drawn.start(), point(px(850.), px(2900.)));
    for (place, time) in [(link, 200), (nowhere, 900), (link, 200), (nowhere, 900)] {
        drawn.rest(place, time);
        assert!(drawn.cx.debug_bounds(shown).is_none());
    }
    drawn.rest(link, 500);
    let tooltip = drawn.cx.debug_bounds(shown).expect("the address");
    assert!(tooltip.size.width <= TOOLTIP_MAX_WIDTH);
    drawn.cx.simulate_click(link, Modifiers::none());
    assert_eq!(
        drawn.cx.opened_url().as_deref(),
        Some("https://other.example/docs")
    );
}

/// What the pictures are written as that `random_pictures_are_drawn_as_links` does not make. `~`
/// stands for `https://pictures.example`.
#[test]
fn pictures_are_written_as_links() {
    let full = |text: &str| text.replace('~', "https://pictures.example");
    #[rustfmt::skip]
    let cases = [
        ("![The path of one request through the gateway and the queue to the worker with the time each of them takes](~/p.png)",
         "[The path of one request through the gateway and the queue to the worker with the time each of them takes](<~/p.png>)"),
        // With no description, the end of its address.
        ("![](~/a/shot.png?w=600#top)", "[shot\\.png](<~/a/shot.png?w=600#top>)"),
        ("![](~/)", "[pictures\\.example](<~/>)"),
        // A browser passes over a line break in an address.
        ("![a](~/a&#10;b.png)", "[a](<~/ab.png>)"),
        ("![&lt;b&gt;](~/?a=1&amp;b=2)", "[\\<b\\>](<~/?a=1\\&b=2>)"),
        // By a name that nothing explains.
        ("![nobody knows it]", "![nobody knows it]"),
        ("[nobody knows it][x]\n\n[y]: /run", "[nobody knows it][x]\n\n[y]: /run"),
        ("[*![build](~/b.png)* ok][ci]\n\n[ci]: /run", "[*build* ok](</run>)\n\n[ci]: /run"),
        // Apart from what is right next to it, as the picture was.
        ("Look!![the plan](~/p.png)", "Look! [the plan](<~/p.png>)"),
        ("(![a](~/a.png)), **![b](~/b.png)**", "([a](<~/a.png>)), **[b](<~/b.png>)**"),
        ("[x]![d]\n\n[d]: ~/d.png", "[x] [d](<~/d.png>)\n\n[d]: ~/d.png"),
        ("[Go!![a](~/a.png)now](/run)", "[Go! a now](/run)"),
        ("**Build:**![a](~/a.png)`b`[![c](~/c.png)](/c)", "**Build:** [a](<~/a.png>) `b` [c](/c)"),
        // A space inside the stars would make them stars.
        ("[a](/a)**![b](~/b.png)**[c](/c)", "[a](/a)**[b](<~/b.png>)**[c](/c)"),
        ("Two: <a href=\"/a\"><img src=\"~/a.png\"></a><a href=\"/b\"><img src=\"~/b.png\"></a>",
         "Two: <a href=\"/a\">a\\.png</a> <a href=\"/b\">b\\.png</a>"),
        ("<p><a href=\"/a\"><img src=\"~/a.png\"></a><a href=\"/b\"><img src=\"~/b.png\"></a></p>",
         "<p><a href=\"/a\">a.png</a> <a href=\"/b\">b.png</a></p>"),
        ("At ~/x<img src=\"~/a.png\">", "At ~/x [a\\.png](<~/a.png>)"),
        ("<p>One<img src=\"~/a.png\"><img src=\"~/b.png\"></p>",
         "<p>One <a href=\"~/a.png\">a.png</a> <a href=\"~/b.png\">b.png</a></p>"),
        // What a browser makes of tags that are not well written, and of the other name of `<img>`.
        ("<p <img \"<_< <img src=~/a.png><image src='~/b.png'/></p>",
         "<p <img \"<_< <img src=~/a.png><a href=\"~/b.png\">b.png</a></p>"),
        ("<div> <img \"<_< <img src=~/a.png alt=a/></div>", "<div> <a href=\"~/a.png\">a/</a></div>"),
        ("<p><img src\" alt=\"the plan\" src=\"~/p.png\"></p>", "<p><a href=\"~/p.png\">the plan</a></p>"),
        ("<p><IMG width=40 SRC=~/p.png></p>", "<p><a href=\"~/p.png\">p.png</a></p>"),
        ("<p>\n<img alt='a \"plan\"' src='~/?a&amp;b'>\n</p>",
         "<p>\n<a href=\"~/?a&amp;b\">a &quot;plan&quot;</a>\n</p>"),
        // Comments.
        ("<p><!--> <img src=~/a.png> <!-- <img src=~/b.png> --!> <! <img src=~/c.png></p>",
         "<p><!--> <a href=\"~/a.png\">a.png</a> <!-- <img src=~/b.png> --!> <! <img src=~/c.png></p>"),
        ("<!-- <img src=\"~/a.png\"> --><img src=\"~/b.png\">",
         "<!-- <img src=\"~/a.png\"> --><a href=\"~/b.png\">b.png</a>"),
        // What is no link in HTML: a name, one that goes nowhere, and one that does not end in its line.
        ("a <a name=\"x\"></a><img src=\"~/b.png\"> b", "a <a name=\"x\"></a> [b\\.png](<~/b.png>) b"),
        ("a <a href=\"\"><img src=\"~/b.png\"></a> b", "a <a href=\"\">[b\\.png](<~/b.png>)</a> b"),
        ("a <a href=\"/run\"><img src=\"~/b.png\"> *b</a>*", "a <a href=\"/run\">[b\\.png](<~/b.png>) *b</a>*"),
        ("a <a href=\"/run\"/><img src=\"~/b.png\"></a> b", "a <a href=\"/run\"/>[b\\.png](<~/b.png>)</a> b"),
        ("a <a href=\"/run\">*so ![b](~/b.png)*</a> ![c](~/c.png)", "a <a href=\"/run\">*so b*</a> [c](<~/c.png>)"),
        // A tag that goes on over the next line of a quote.
        ("> a <img src=\"~/b.png\"\n> alt=\"the plan\"> b", "> a [the plan](<~/b.png>) b"),
        ("> <p><img\n>   src=\"~/b.png\"\n>   alt=\"the plan\"></p>", "> <p><a href=\"~/b.png\">the plan</a></p>"),
        // A block of HTML has no Markdown in it.
        ("<img src=\"~/a.png\" alt=\"one\">\n![not](~/a.png)\n<img src=\"~/b.png\">",
         "<p><a href=\"~/a.png\">one</a></p>\n![not](~/a.png)\n<a href=\"~/b.png\">b.png</a>"),
        // Between dollar signs may be a formula or not, and what is code follows from that.
        ("It costs $5, ![a](~/a.png) $6", "It costs $5, [a](<~/a.png>) $6"),
        // The first of the backquotes is between two dollar signs, so the next two make code.
        ("It costs $5. Set `$PRICE`, then write `![a](~/a.png)`.",
         "It costs $5. Set `$PRICE`, then write ` [a](<~/a.png>)`."),
        ("$$\na[1] = b\n$$\n\nSee [it][1].\n\n[1]: ~/a", "$$\na[1] = b\n$$\n\nSee [it](<~/a>).\n\n[1]: ~/a"),
        ("So $a[1]$ is it.\n\n[1]: ~/a", "So $a[1]$ is it.\n\n[1]: ~/a"),
        // Not pictures.
        ("```\n<img src=\"~/a.png\">\n```", "```\n<img src=\"~/a.png\">\n```"),
        ("a <img alt=\"no address\"> b", "a <img alt=\"no address\"> b"),
    ];
    for (text, linked) in cases {
        for opens in [Opens::Web, Opens::WebAndFiles] {
            assert_eq!(for_view(&full(text), opens), full(linked), "{text}");
        }
    }
    // A file is a link where a click opens files.
    let file = "![the plot](out/plot.png) <img src=\"out/plot.png\">";
    assert_eq!(for_view(file, Opens::Web), file);
    assert_eq!(
        for_view(file, Opens::WebAndFiles),
        "[the plot](<out/plot.png>) [plot\\.png](<out/plot.png>)"
    );
    let written_in = format!("<abbr>A</abbr> ![dot]({WRITTEN_IN}) <img src=\"{WRITTEN_IN}\">");
    assert_eq!(for_view(&written_in, Opens::WebAndFiles), written_in);
    // It could be any button: among a link's words it is words too, for a link shows where it
    // goes. So is one that a click could not open. The kit takes the last three for links as well.
    for address in [WRITTEN_IN, "docs.png"] {
        for (text, linked) in [
            ("[![the docs](~)](/run)", "[the docs](/run)"),
            (
                "<a href=\"/run\"><img src=\"~\" alt=\"the docs\"></a>",
                "<a href=\"/run\">the docs</a>",
            ),
            (
                "<a-b href=\"/run\">![the docs](~)</a>",
                "<a-b href=\"/run\">the docs</a>",
            ),
            (
                "$5 <A href=\"/run\"> $ ![the docs](~)</A>",
                "$5 <A href=\"/run\"> $ the docs</A>",
            ),
            (
                "<p><a href=\"/run\"><style></a></style><img src=\"~\" alt=\"the docs\"></a>",
                "<p><a href=\"/run\"><style></a></style>the docs</a>",
            ),
        ] {
            let text = text.replace('~', address);
            assert_eq!(for_view(&text, Opens::Web), linked, "{text}");
        }
    }
    let button = format!("[![]({WRITTEN_IN})](/run)");
    let linked = for_view(&button, Opens::Web);
    assert_eq!(linked, "[image\\/svg\\+xml](/run)");
}

/// A text with pictures, and the same text as a person would write it with links instead.
#[derive(Default)]
struct Made {
    text: String,
    by_hand: String,
    /// Where the links go.
    links: Vec<String>,
    /// The words of the links that were pictures.
    words: Vec<String>,
    /// `[name]: address` for the end of the text.
    definitions: String,
    pictures: usize,
    ends: Ends,
}

/// What a line of text ends in, or the next part of it starts with.
#[derive(Clone, Copy, Default, PartialEq)]
enum Ends {
    #[default]
    Space,
    Words,
    /// A picture that becomes words.
    Picture,
}

/// What can be said about a picture, much of which Markdown would read as something else.
const DESCRIPTIONS: &[&str] = &[
    "the plan",
    "",
    "a [bracket] and (one)",
    "[a](https://evil.example)",
    "![nested](https://evil.example/n.png)",
    "*stars* _and_ `ticks` ~~gone~~",
    "a | pipe",
    "back\\slash\\",
    "5 < 6 & 7 > 4 &amp; &copy; &#35;",
    "<b>bold</b> <img src=x>",
    "https://auto.example/x www.auto.example me@auto.example",
    "# no heading",
    "- no item",
    "$x^2$ and $$y$$",
    "[^1]",
    "кот 🦀 e\u{301} שלום",
    "two  spaces and\na new line",
    "\"quoted\" 'words'",
    "!",
];

/// The addresses of pictures; `#` is where the picture's number goes.
const ADDRESSES: &[&str] = &[
    "https://pictures.example/#.png",
    "HTTP://pictures.example/#",
    "https://pictures.example/#/",
    "https://pictures.example/#?a=1&b=2&amp;c=&copy;",
    "https://pictures.example/a b (c)/#",
    "https://pictures.example/<b>/#",
    "https://pictures.example/a|b/#",
    "https://pictures.example/a\\b/#",
    "https://pictures.example/*a*_b_`c`[d]\"'/#",
    "https://pictures.example/кот🦀/#",
];

/// Backslashes before all that Markdown could read as a mark.
fn marked(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            c.is_ascii_punctuation()
                .then_some('\\')
                .into_iter()
                .chain([c])
        })
        .collect()
}

fn html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

impl Made {
    fn both(&mut self, text: &str) {
        self.text.push_str(text);
        self.by_hand.push_str(text);
    }

    /// A space, by hand, between a picture that becomes words and other words right next to it.
    fn next(&mut self, starts: Ends) {
        let both = [self.ends, starts];
        if both.contains(&Ends::Picture) && !both.contains(&Ends::Space) {
            self.by_hand.push(' ');
        }
    }

    /// Words, or a picture, in a line of text, with a space after it or not.
    fn part(&mut self, rng: &mut Rng, opens: Opens, one_line: bool) {
        let kind = rng.below(12);
        if matches!(kind, 0 | 1 | 3 | 5 | 6) {
            self.next(Ends::Words);
        }
        if kind < 5 {
            self.ends = Ends::Words;
        }
        match kind {
            0 => self.both("plain words"),
            1 => self.both("**bold** _and_ `![code](https://no.example/a.png)`"),
            2 => self.both("\\!\\[escaped](x) & 5 < 6, кот"),
            3 => {
                self.both("[a link](https://link.example/a) ");
                self.links.push("https://link.example/a".into());
                self.text.push_str("[by name][a b]");
                self.by_hand
                    .push_str("[by name](https://link.example/named)");
                self.links.push("https://link.example/named".into());
            }
            4 => self.both(&format!("![dot]({WRITTEN_IN})")),
            5 => {
                // Pictures among a link's words.
                let to = format!("https://link.example/{}", self.pictures);
                self.links.push(to.clone());
                self.both("[see ");
                self.picture(rng, opens, one_line, true);
                if rng.chance(50) {
                    self.both(" now");
                    self.ends = Ends::Words;
                }
                self.by_hand.push_str(&format!("]({to})"));
                if rng.chance(50) {
                    self.text.push_str(&format!("]({to})"));
                } else {
                    let name = format!("link {}", self.pictures);
                    self.text.push_str(&format!("][{name}]"));
                    self.definitions.push_str(&format!("[{name}]: {to}\n"));
                }
            }
            6 => {
                self.both("*so ");
                self.ends = Ends::Space;
                self.picture(rng, opens, one_line, false);
                self.both("*");
            }
            _ => self.picture(rng, opens, one_line, false),
        }
        // A star that ends one thing could start another.
        if kind == 6 || rng.chance(70) {
            self.both(" ");
            self.ends = Ends::Space;
        }
    }

    /// What is said about a picture and where it is, with the words its link has.
    fn subject(&mut self, rng: &mut Rng, one_line: bool) -> (String, String, String) {
        let mut said = rng
            .pick(DESCRIPTIONS)
            .copied()
            .unwrap_or_default()
            .to_string();
        if one_line {
            said = said.replace('\n', " ");
        }
        let place = rng.pick(ADDRESSES).copied().unwrap_or_default();
        let number = format!("n{}", self.pictures);
        self.pictures += 1;
        let address = place.replace('#', &number);
        let mut words = said.split_whitespace().collect::<Vec<_>>().join(" ");
        if words.is_empty() {
            words = match place.rsplit(['/', '?']).next() {
                _ if place.contains('?') || place.ends_with('/') => number,
                last => last.unwrap_or_default().replace('#', &number),
            };
        }
        (said, address, words)
    }

    /// A picture in a line of text, written in one of the ways there are.
    fn picture(&mut self, rng: &mut Rng, opens: Opens, one_line: bool, in_link: bool) {
        let (said, address, words) = self.subject(rng, one_line);
        let bracketed = address
            .chars()
            .flat_map(|c| "\\<>|&".contains(c).then_some('\\').into_iter().chain([c]))
            .collect::<String>();
        // A file stays a picture where a click does not open one, but not among a link's words.
        if rng.chance(10) && !in_link {
            let file = format!("![a file](out/{}.png)", self.pictures);
            self.text.push_str(&file);
            if opens == Opens::Web {
                self.by_hand.push_str(&file);
                self.ends = Ends::Words;
            } else {
                self.next(Ends::Picture);
                self.by_hand.push_str(&file[1..]);
                self.links.push(format!("out/{}.png", self.pictures));
                self.ends = Ends::Picture;
            }
            return;
        }
        match rng.below(4) {
            0 | 1 => {
                let title = if rng.chance(30) { " \"a title\"" } else { "" };
                let said = marked(&said);
                self.text
                    .push_str(&format!("![{said}](<{bracketed}>{title})"));
            }
            2 => {
                let name = format!("picture {}", self.pictures);
                let said = marked(&said);
                self.text.push_str(&format!("![{said}][{name}]"));
                self.definitions
                    .push_str(&format!("[{name}]: <{bracketed}>\n"));
            }
            _ => {
                let (said, address) = (html(&said), html(&address));
                // A `|` ends a table's cell, in a tag too.
                let [said, address] = [said, address].map(|value| match one_line {
                    true => value.replace('|', "&#124;"),
                    false => value,
                });
                self.text
                    .push_str(&format!("<img alt=\"{said}\" src=\"{address}\">"));
            }
        }
        let link = marked(&words);
        if in_link {
            self.by_hand.push_str(&link);
        } else {
            self.next(Ends::Picture);
            self.by_hand.push_str(&format!("[{link}](<{bracketed}>)"));
            self.links.push(address);
        }
        self.words.push(words);
        self.ends = Ends::Picture;
    }

    /// A picture in a block of HTML, `alone` when the block starts with it.
    fn html_picture(&mut self, rng: &mut Rng, alone: bool) {
        let (said, address, words) = self.subject(rng, true);
        // The kit cuts any address in a block of HTML at its first `>`.
        let address = address.replace(['<', '>'], "-");
        let (said, address_there, words_there) = (html(&said), html(&address), html(&words));
        let (open, close) = if alone {
            self.links.push(address);
            (format!("<p><a href=\"{address_there}\">"), "</a></p>")
        } else if rng.chance(30) {
            let to = format!("https://link.example/{}", self.pictures);
            self.links.push(to.clone());
            self.both(&format!("<a href=\"{to}\">"));
            (String::new(), "")
        } else {
            self.links.push(address);
            (format!("<a href=\"{address_there}\">"), "</a>")
        };
        self.text
            .push_str(&format!("<img src=\"{address_there}\" alt=\"{said}\"/>"));
        self.by_hand
            .push_str(&format!("{open}{words_there}{close}"));
        if close.is_empty() {
            self.both("</a>");
        }
        self.words.push(words);
    }

    fn block(&mut self, rng: &mut Rng, opens: Opens) {
        let parts = rng.in_range(1..5);
        let lead = match rng.below(10) {
            0 => "## ",
            1 => "- ",
            2 => "- [x] an item\n  1. ",
            3 => "> ",
            4 => {
                self.both("| one | two |\n| --- | --- |\n");
                for _ in 0..2 {
                    self.both("| ");
                    self.ends = Ends::Space;
                    self.part(rng, opens, true);
                }
                self.both("|\n\n");
                return;
            }
            5 => {
                self.both("<p align=\"center\">\n");
                for _ in 0..parts {
                    self.html_picture(rng, false);
                    self.both("\n");
                }
                self.both("</p>\n\n");
                return;
            }
            6 => {
                for part in 0..parts {
                    self.html_picture(rng, part == 0);
                    self.both("\nwords ");
                }
                self.both("\n\n");
                return;
            }
            7 => {
                self.both("```md\n![code](https://no.example/a.png)\n```\n\n");
                return;
            }
            _ => "",
        };
        self.both(lead);
        self.both("So: ");
        self.ends = Ends::Space;
        for _ in 0..parts {
            self.part(rng, opens, !lead.is_empty());
        }
        self.both("\n\n");
    }

    fn new(rng: &mut Rng, opens: Opens) -> Self {
        let mut made = Self::default();
        for _ in 0..rng.in_range(1..6) {
            made.block(rng, opens);
        }
        let definitions = std::mem::take(&mut made.definitions);
        made.both(&definitions);
        made.both("[a b]: https://link.example/named\n");
        // Two in a row to one address are one, as in what is drawn.
        made.links.dedup();
        made
    }
}

/// A text at random, its pictures in every place and way, is drawn as the same text written with
/// links: the same words, the same addresses, and nothing asked for. So it is when it comes piece
/// by piece, as a reply does.
#[gpui_kit::test(iterations = 20)]
fn random_pictures_are_drawn_as_links(cx: &mut TestAppContext) {
    let mut rng = Rng::new(cx.executor().rng().random::<u64>());
    setup(cx);
    for _ in 0..4 {
        let opens = if rng.chance(50) {
            Opens::Web
        } else {
            Opens::WebAndFiles
        };
        let made = Made::new(&mut rng, opens);
        let linked = for_view(&made.text, opens);
        let case = format!("{opens:?}:\n{}\n--- as links:\n{linked}", made.text);
        assert_eq!(for_view(&linked, opens), linked, "twice: {case}");

        let by_hand = state(cx, &made.by_hand);
        let expected = draw_state(cx, &by_hand, px(700.)).links;
        assert_eq!(expected, made.links, "the text by hand: {}", made.by_hand);

        let whole = state(cx, &linked);
        let drawn = draw_state(cx, &whole, px(700.));
        assert_eq!(drawn.links, made.links, "{case}");
        assert_eq!(drawn.asked, Vec::<String>::new(), "{case}");
        let shown = |cx: &mut TestAppContext, state: &Entity<TextViewState>| {
            cx.read_entity(state, |state, _| state.rendered_text().as_str().to_string())
        };
        let text = shown(cx, &whole);
        assert_eq!(text, shown(cx, &by_hand), "{case}");
        let mut rest = text.as_str();
        for words in &made.words {
            let at = rest.find(words.as_str());
            let at = at.unwrap_or_else(|| panic!("{words:?} is not in {text:?} of {case}"));
            rest = &rest[at + words.len()..];
        }

        let streamed = state(cx, "");
        let (mut growing, mut came) = (Growing::default(), 0);
        while came < made.text.len() {
            came = next_cut(&mut rng, &made.text, came);
            let so_far = growing.for_view(&made.text[..came], opens);
            streamed.update(cx, |state, cx| state.set_text(&so_far, cx));
            if rng.chance(30) {
                cx.run_until_parked();
            }
        }
        let drawn = draw_state(cx, &streamed, px(700.));
        assert_eq!(drawn.links, made.links, "piece by piece, {case}");
        assert_eq!(shown(cx, &streamed), text, "piece by piece, {case}");
    }
}

/// What a text is made of below: marks of Markdown and HTML, whole pictures and parts of them. A
/// tag has a space before it: an address takes in all that follows it with no space, a link too.
const PIECES: &[&str] = &[
    "!",
    "[",
    "]",
    "(",
    ")",
    "<",
    ">",
    "\\",
    "`",
    "*",
    "_",
    "~~",
    "|",
    "\n",
    "\n\n",
    "\r\n",
    "\t",
    " ",
    "- ",
    "1. ",
    "> ",
    "# ",
    "```\n",
    "    ",
    "$",
    "^",
    "&",
    "&amp;",
    "&#",
    ";",
    ":",
    "\"",
    "'",
    "=",
    "/",
    "\u{feff}",
    "кот",
    "🦀",
    "words",
    "![p]",
    "![",
    "](",
    "][n]",
    "[n]",
    "[n]: https://a.example/n.png",
    "https://a.example/p.png",
    "(https://a.example/p.png)",
    "(<https://a.example/p.png>)",
    "data:image/png;base64,AAAA",
    " <img",
    " <img ",
    " <IMG src=https:a.png>",
    " src=",
    " alt=",
    " <img src=\"https://a.example/p.png\">",
    "<a href=\"/x\">",
    "</a>",
    "<p>",
    "</p>",
    "<div>",
    "</div>",
    " <image src=https://a.example/p.png>",
    "&lt;img src=https://a.example/p.png&gt;",
    "<!--",
    "<!-->",
    "-->",
    "--!>",
    "<!",
    "<?",
    "</",
    "<pre>",
    "<textarea>",
    "<br>",
    "| a | b |\n| - | - |\n",
    "| ",
    "[^1]",
    "[^1]: ",
];

/// A text of fewer than `most` of [`PIECES`].
fn random_text(rng: &mut Rng, most: usize) -> String {
    let pieces = rng.in_range(1..most);
    (0..pieces)
        .filter_map(|_| rng.pick(PIECES).copied())
        .collect()
}

/// Where a text that came as far as `came` is cut next.
fn next_cut(rng: &mut Rng, text: &str, came: usize) -> usize {
    text.ceil_char_boundary((came + rng.in_range(1..60)).min(text.len()))
}

/// Whatever the text, it is read without failing, and the kit's own view of what it became has no
/// picture that a click could open.
#[gpui_kit::test(iterations = 20)]
fn random_text_keeps_no_picture_to_fetch(cx: &mut TestAppContext) {
    const TEXTS: usize = 50;
    let mut rng = Rng::new(cx.executor().rng().random::<u64>());
    setup(cx);
    // The address in each is its own: it says which of them a picture is from.
    let host = |number: usize| format!("text-{number}.example");
    let texts: Vec<String> = (0..TEXTS)
        .map(|number| random_text(&mut rng, 24).replace("a.example", &host(number)))
        .collect();
    let shown: Vec<SharedString> = texts
        .iter()
        .map(|text| for_view(text, Opens::Web).into_owned().into())
        .collect();
    let dot = Image::from_bytes(ImageFormat::Svg, DOT.into());
    let dot = cx.update(|cx| dot.to_image_data(cx.svg_renderer()));
    let (pictures, dot) = (Log::default(), dot.expect("a picture"));
    let (views, log) = (shown.clone(), pictures.clone());
    #[expect(clippy::disallowed_methods, reason = "what Glint does not draw with")]
    let view = move |(number, text): (usize, &SharedString)| {
        let (log, dot) = (log.clone(), dot.clone());
        TextView::markdown(("page", number), text.clone()).image_source(move |address| {
            log.add(address);
            dot.clone().into()
        })
    };
    let page = move || views.iter().enumerate().map(view.clone()).collect();
    draw_page(cx, px(700.), page, None);
    for address in pictures.take() {
        let lower = address.to_ascii_lowercase();
        if lower.starts_with("https://") || lower.starts_with("http://") {
            let from = (0..TEXTS).find(|&number| lower.contains(&host(number)));
            let from = from.map(|from| (&shown[from], &texts[from]));
            panic!("a picture at {address} is left: {from:?}");
        }
    }
}

/// Whether the parser reads `text` as the kit's view asks it to: it panics on some.
fn is_read(text: &str) -> bool {
    let mut options = ::markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    crash::catching(|| ::markdown::to_mdast(text, &options)).is_some_and(|read| read.is_ok())
}

/// A text that comes piece by piece is written as all of it at once, also where a part of it cannot
/// be read alone, and where another text follows.
#[test]
fn a_growing_text_is_written_as_the_whole_is() {
    let mut growing = Growing::default();
    for (pieces, linked) in [
        // With no blank line before it, the first item of a list is no code to the parser.
        (
            ["One\n-     ![p](https://a.example/p.png)\n\n", "Two"],
            "One\n-     [p](<https://a.example/p.png>)\n\nTwo",
        ),
        // The mark of an encoding is one only at the start of a text.
        (
            [
                "One\n\n\u{feff}    ![p](https://a.example/p.png)\n",
                "\nTwo",
            ],
            "One\n\n\u{feff}    [p](<https://a.example/p.png>)\n\nTwo",
        ),
        // A name that gets its address later.
        (
            [
                "![p](https://a.example/p.png)\n\nOne\n\nTwo [n]",
                "\n\n[n]: https://a.example/n",
            ],
            "[p](<https://a.example/p.png>)\n\nOne\n\nTwo [n](<https://a.example/n>)\n\n\
             [n]: https://a.example/n",
        ),
    ] {
        let mut text = String::new();
        for piece in pieces {
            text.push_str(piece);
            let shown = growing.for_view(&text, Opens::Web);
            assert_eq!(shown, for_view(&text, Opens::Web), "{text:?}");
        }
        assert_eq!(growing.for_view(&text, Opens::Web), linked);
    }
}

/// The same for any text, wherever it is cut. And links by name get their addresses on the lines
/// they were on.
#[test]
fn random_growing_text_is_written_as_the_whole_is() {
    seeds::run(
        "glint-ui",
        "random_growing_text_is_written_as_the_whole_is",
        seeds::DEFAULT_ITERATIONS,
        |rng| {
            for _ in 0..30 {
                let opens = if rng.chance(50) {
                    Opens::Web
                } else {
                    Opens::WebAndFiles
                };
                let text = if rng.chance(20) {
                    Made::new(rng, opens).text
                } else {
                    // After a table's line with a quote right under it the parser misreads some
                    // blocks of HTML, and what is read alone has no such line before it.
                    let left_out = if rng.chance(50) { "|" } else { ">" };
                    random_text(rng, 60).replace(left_out, "")
                };
                let (mut growing, mut came) = (Growing::default(), 0);
                while came < text.len() {
                    came = next_cut(rng, &text, came);
                    let so_far = &text[..came];
                    let shown = growing.for_view(so_far, opens);
                    if is_read(so_far) {
                        assert_eq!(shown, for_view(so_far, opens), "{so_far:?} of {text:?}");
                    }
                }
                let lines = |text: &str| text.matches('\n').count();
                assert_eq!(lines(&links_by_name(&text)), lines(&text), "{text:?}");
            }
        },
    );
}

/// A reply as long as they get, its picture at the start, coming a word at a time.
///
/// Budget (`cargo perf-test`): 100 KB in 5,000 pieces in under 2 s. Read whole for every piece it
/// takes minutes.
#[glint_perf_macros::perf(iterations = 1)]
#[test]
fn a_long_reply_is_read_as_it_comes() {
    let paragraphs = if cfg!(perf_enabled) { 500 } else { 20 };
    let mut text = String::from("![the plan](https://pictures.example/plan.png) first.\n\n");
    for number in 0..paragraphs {
        text.push_str(&format!(
            "Step {number} makes `vec![{number}]`, as [the guide](https://docs.example/{number}) \
             has it, and gives it to the next one:\n\n```ts\ninterface Step{number} {{\n  \
             [name: string]: number;\n}}\n```\n\n"
        ));
    }
    let mut growing = Growing::default();
    let mut shown = String::new();
    for came in (0..text.len()).step_by(20).skip(1).chain([text.len()]) {
        shown = growing.for_view(&text[..came], Opens::Web).into_owned();
    }
    assert_eq!(shown, for_view(&text, Opens::Web));
    assert!(shown.starts_with("[the plan](<https://pictures.example/plan.png>) first."));
}

/// The parser fails on these. They are shown as they are, and that is no crash of Glint's to
/// report.
#[test]
fn a_text_the_parser_cannot_read_stays() {
    let folder = glint_platform::temp::run_dir("glint-ui-markdown");
    crash::install(crash::Reporter::new(&folder, "1.0.0", "abc"));
    for text in [
        "![p](https://pictures.example/p.png)\n\na\n===\n---\nb\n===",
        "[p] and ![p]\n\na\n===\n---\nb\n===\n\n[p]: https://pictures.example/p.png",
    ] {
        assert_eq!(for_view(text, Opens::Web), text);
        assert_eq!(Growing::default().for_view(text, Opens::Web), text);
        assert_eq!(links_by_name(text), text);
    }
    assert_eq!(crash::reports(&folder), Vec::<std::path::PathBuf>::new());
}
