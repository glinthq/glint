//! Glint's components that are the kit's with something of their own draw as the kit draws.

extern crate gpui_kit as gpui;

use glint_kit::badge::Badge;
use glint_kit::kbd::Kbd;
use glint_ui::{Chip, Tone};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, px, size,
};

/// Lays what `0` makes out as rows of (selector, element), each in a box that shrinks to it.
struct Rows(fn() -> Vec<(&'static str, AnyElement)>);

impl Render for Rows {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let row = |(name, element): (&'static str, AnyElement)| {
            let row = div().flex().items_start().child(element);
            row.debug_selector(move || name.into())
        };
        div()
            .flex()
            .flex_col()
            .items_start()
            .children((self.0)().into_iter().map(row))
    }
}

/// Draws `rows` once.
fn draw(
    rows: fn() -> Vec<(&'static str, AnyElement)>,
    cx: &mut TestAppContext,
) -> &mut VisualTestContext {
    init(cx);
    let (_, cx) = cx.add_window_view(|_, _| Rows(rows));
    cx.simulate_resize(size(px(800.), px(600.)));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx
}

fn init(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_ui::init(cx);
    });
}

/// Each beside the kit's component it stands for.
#[gpui_kit::test]
fn a_chip_and_a_key_are_the_size_of_the_kits(cx: &mut TestAppContext) {
    let rows = || {
        vec![
            (
                "the kit's badge",
                Badge::new().child("▲ 2").into_any_element(),
            ),
            (
                "a chip",
                Chip::new("▲ 2").tone(Tone::Warning).into_any_element(),
            ),
            ("the kit's key", Kbd::new().child("A").into_any_element()),
            ("a key", glint_ui::Kbd::new("a").into_any_element()),
        ]
    };
    let cx = draw(rows, cx);
    for (kits, ours) in [("the kit's badge", "a chip"), ("the kit's key", "a key")] {
        let mut size = |name| cx.debug_bounds(name).unwrap().size;
        assert_eq!(size(ours), size(kits), "{ours}");
    }
}

/// A search field with a toggle chip in it.
struct FieldWithChip {
    field: gpui_kit::FocusHandle,
    clicks: std::rc::Rc<std::cell::Cell<usize>>,
}

impl Render for FieldWithChip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        div()
            .track_focus(&self.field)
            .flex()
            .items_start()
            .p(px(20.))
            .child(
                div().debug_selector(|| "chip".into()).child(
                    glint_ui::picker::ToggleChip::new("case", "Aa", false)
                        .on_click(move |_, _, _| clicks.set(clicks.get() + 1)),
                ),
            )
    }
}

/// Clicking a chip in a search field switches it and leaves the focus in the field, so the typing
/// goes on there.
#[gpui_kit::test]
fn a_toggle_chip_click_keeps_the_fields_focus(cx: &mut TestAppContext) {
    init(cx);
    let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
    let (view, cx) = cx.add_window_view(|_, cx| FieldWithChip {
        field: cx.focus_handle(),
        clicks: clicks.clone(),
    });
    cx.simulate_resize(size(px(400.), px(200.)));
    let field = view.read_with(cx, |view, _| view.field.clone());
    cx.update(|window, cx| window.focus(&field, cx));
    cx.run_until_parked();
    let chip = cx.debug_bounds("chip").expect("drawn");
    cx.simulate_click(chip.center(), gpui_kit::Modifiers::none());
    assert_eq!(clicks.get(), 1, "the click switched it");
    cx.update(|window, _| assert!(field.is_focused(window), "the field keeps the focus"));
}

/// A deep path in a narrow window: the breadcrumbs are cut, the items on the right stay
/// whole inside the bar.
#[gpui_kit::test]
fn a_long_trail_leaves_the_info_bars_items_whole(cx: &mut TestAppContext) {
    let bar = || {
        let path = "crates/glint-editor/src/editor/element/paint/carets/blink.rs";
        let trail = glint_ui::Breadcrumbs::from_path(path);
        let bar = glint_ui::InfoBar::new()
            .left(trail.symbols(["impl EditorElement", "fn paint_carets"]))
            .item(div().child("42:9"))
            .item(
                div()
                    .debug_selector(|| "item".into())
                    .child("rust-analyzer"),
            );
        vec![("bar", div().w(px(400.)).child(bar).into_any_element())]
    };
    let cx = draw(bar, cx);
    let (bar, item) = (
        cx.debug_bounds("bar").unwrap(),
        cx.debug_bounds("item").unwrap(),
    );
    assert!(item.size.width > px(0.), "the item is drawn");
    assert!(
        item.origin.x >= bar.origin.x && item.right() <= bar.right(),
        "the last item {item:?} lies inside the bar {bar:?}"
    );
}
