//! The small pieces as the kit draws them.

extern crate gpui_kit as gpui;

use glint_ui::{avatar, avatar_of, vertical_separator};
use gpui_kit::{
    AnyElement, AppContext as _, Bounds, Context, IntoElement, ParentElement, Render, Styled,
    TestAppContext, Window, WindowOptions, div, px,
};

struct Piece(fn() -> AnyElement);

impl Render for Piece {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child((self.0)())
    }
}

fn open(cx: &mut TestAppContext, piece: fn() -> AnyElement) -> gpui_kit::AnyWindowHandle {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_ui::init(cx);
    });
    let (window, _) = glint_ui::testing::open_window(cx, WindowOptions::default(), |_, cx| {
        cx.new(|_| Piece(piece))
    });
    cx.run_until_parked();
    window
}

/// How wide the letters of the piece's avatar are, read from a line drawn under them.
fn letters(cx: &mut TestAppContext, piece: fn() -> AnyElement) -> f32 {
    let window = open(cx, piece);
    cx.update_window(window, |_, window, _| {
        let lines = window.painted_underlines();
        assert_eq!(lines.len(), 1, "one line of letters");
        lines[0].bounds.size.width.0 / window.scale_factor()
    })
    .expect("the window is open")
}

/// Both letters are there in any script.
#[gpui_kit::test]
fn an_avatar_shows_both_letters(cx: &mut TestAppContext) {
    let latin = letters(cx, || avatar("Ada Lovelace").underline().into_any_element());
    let one = letters(cx, || avatar("A").underline().into_any_element());
    assert!(latin > one * 1.5, "{latin} is two letters, {one} is one");
    let cyrillic = letters(cx, || avatar("Иван Петров").underline().into_any_element());
    assert_eq!(cyrillic, latin);
    let own = letters(cx, || avatar_of("VS").underline().into_any_element());
    assert_eq!(own, latin);
}

/// In a row that takes its height from its parts the line is as tall as they are, in place.
#[gpui_kit::test]
fn a_vertical_line_is_as_tall_as_its_row(cx: &mut TestAppContext) {
    let window = open(cx, || {
        div()
            .flex()
            .w_full()
            .child(div().w(px(30.)).h(px(20.)))
            .child(vertical_separator())
            .child(div().w(px(30.)).h(px(20.)))
            .into_any_element()
    });
    let lines: Vec<Bounds<f32>> = cx
        .update_window(window, |_, window, _| {
            let scale = window.scale_factor();
            window
                .painted_quads()
                .iter()
                .map(|quad| quad.bounds.map(|side| side.0 / scale))
                .filter(|bounds| bounds.size.width == 1.)
                .collect()
        })
        .expect("the window is open");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!((lines[0].origin.x, lines[0].origin.y), (30., 0.));
    assert_eq!(lines[0].size.height, 20.);
}

/// A card's own padding gives way to what it is given, its title and buttons are around its
/// text, and its frame is in the color it asks in.
#[gpui_kit::test]
fn a_card_holds_its_title_text_and_buttons(cx: &mut TestAppContext) {
    use glint_ui::Card;
    use gpui_kit::InteractiveElement as _;
    fn part(name: &'static str) -> gpui_kit::Div {
        div().debug_selector(move || name.into()).size(px(20.))
    }
    let window = open(cx, || {
        div()
            .w(px(200.))
            .child(
                Card::new("card")
                    .debug_selector(|| "card".into())
                    .asks(gpui_kit::red())
                    .px(px(30.))
                    .title(part("mark"), part("title"))
                    .child(part("text"))
                    .actions([part("first").w(px(100.)), part("second").w(px(100.))]),
            )
            .into_any_element()
    });
    let mut visual = gpui_kit::VisualTestContext::from_window(window, cx);
    let mut at = |name: &'static str| -> Bounds<gpui_kit::Pixels> {
        visual
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("{name}"))
    };
    let (card, mark, title, text) = (at("card"), at("mark"), at("title"), at("text"));
    let (first, second) = (at("first"), at("second"));
    assert_eq!(card.size.width, px(200.), "as wide as its place");
    assert_eq!(mark.left() - card.left(), px(31.), "the given padding");
    assert!(mark.top() - card.top() >= px(11.), "and its own");
    assert_eq!(title.left() - mark.right(), px(8.));
    assert!(text.top() >= title.bottom() && first.top() >= text.bottom());
    assert!(second.top() >= first.bottom(), "buttons wrap");
    assert!(second.bottom() < card.bottom());
    cx.update_window(window, |_, window, _| {
        let scaled = card.scale(window.scale_factor());
        let asks = window.painted_quads().into_iter().any(|quad| {
            quad.bounds == scaled && quad.border_color == gpui_kit::red().opacity(0.45)
        });
        assert!(asks, "its border is in the color it asks in");
    })
    .expect("the window is open");
}
