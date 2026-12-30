//! Smoke tests: every component renders in a headless window, in both themes,
//! including edge cases (empty labels, odd highlight ranges, many tabs). Plus
//! the clickable rows of `EmptyState`.

extern crate gpui_kit as gpui;

use std::cell::Cell;
use std::rc::Rc;

use glint_kit::dialog::{
    DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle,
};
use glint_theme::Theme;
use glint_ui::picker::{CodeLine, CodePreview, PickerOverlay};
use glint_ui::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Context, FocusHandle, HighlightStyle, IntoElement, ParentElement,
    Render, Styled, TestAppContext, Window, WindowBounds, WindowOptions, div, point, px, size,
};

struct Everything {
    focus: FocusHandle,
}

impl Render for Everything {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let odd_spans = vec![
            (
                std::ops::Range { start: 5, end: 3 },
                HighlightStyle::default(),
            ),
            (0..999, HighlightStyle::default()),
        ];
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                TitleBar::new()
                    .left(IconButton::new("a", IconName::PanelLeft).toggled(true))
                    .left(IconButton::panel_toggle("pl", PanelSide::Left, false))
                    .left(IconButton::panel_toggle("pb", PanelSide::Bottom, true))
                    .left(IconButton::panel_toggle("pr", PanelSide::Right, false))
                    .left(TitleBar::separator())
                    .center(WorkspaceTitle::new("glint").branch("main").sync("↑1"))
                    .center(WorkspaceTitle::new("").branch("").sync(""))
                    .right(
                        IconButton::new("b", IconName::Bell)
                            .indicator(true)
                            .disabled(true),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .child(
                        Island::new("i1")
                            .track_focus(&self.focus)
                            .w(px(240.))
                            .tabs((0..12usize).map(|ix| {
                                IslandTab::new(("tab", ix), format!("tab {ix}.rs"))
                                    .icon(FileIcon::for_path("x.rs"))
                                    .selected(ix == 0)
                                    .preview(ix == 1)
                                    .dirty(ix % 3 == 0)
                                    .closable(ix % 2 == 0)
                            }))
                            .on_add(|_, _, _| {})
                            .header_end(Chip::new("▲ 2").tone(Tone::Warning))
                            .child(TreeRow::header("root", ""))
                            .child(
                                TreeRow::dir("d", "src", 0)
                                    .expanded(true)
                                    .git(GitStatus::Modified),
                            )
                            .child(
                                TreeRow::file("f", "", 1)
                                    .git(GitStatus::Conflict)
                                    .selected(true),
                            )
                            .child(TreeRow::file("g", "a.unknown", 40).git(GitStatus::Ignored))
                            .child(
                                TreeRow::item("s", "fn", 1)
                                    .icon(KindBadge::new(SymbolKind::Function)),
                            ),
                    )
                    .child(
                        Island::new("i2")
                            .flex_1()
                            .focused(true)
                            .header(false)
                            .child(
                                EmptyState::new("Empty")
                                    .hint("Open", "cmd-o")
                                    .hint("", "")
                                    .action_hint("act", "", Some(" ".into()), |_, _, _| {})
                                    .action_hint("act2", "Unbound", None, |_, _, _| {}),
                            )
                            .child(SegmentedControl::new("seg", Vec::<&str>::new()).selected(5))
                            .child(SegmentedControl::new("seg2", ["a", "b"]).selected(7))
                            .child(KeyChord::new("cmd-shift-p cmd-k"))
                            .child(Kbd::keystroke(""))
                            .child(KindBadge::custom("R", gpui_kit::red()))
                            .child(FileIcon::folder(true))
                            .child(HighlightedLabel::new("ab→c", vec![2..3, 0..1, 9..12]))
                            .child(HighlightedLabel::from_char_indices("", &[0, 5]))
                            .child(CodePreview::new(
                                vec![
                                    CodeLine::plain(1, "fn main() {}"),
                                    CodeLine {
                                        number: 2,
                                        text: "bad spans".into(),
                                        spans: odd_spans,
                                    },
                                ],
                                Some(2),
                            )),
                    ),
            )
            .child(
                InfoBar::new()
                    .left(Breadcrumbs::from_path("").symbols(["", "→ 🦀"]))
                    .item(InfoItem::new("Rust").emphasized().dot(Tone::Success))
                    .item(InfoItem::new("LF").on_click("lf", |_, _, _| {})),
            )
            .child(PickerOverlay::new(div().child("popup")).on_dismiss(|_, _| {}))
    }
}

#[gpui_kit::test]
fn every_component_draws_in_both_looks(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_ui::init(cx);
    });
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(1000.), px(700.)),
        })),
        ..Default::default()
    };
    let (window, view) = glint_ui::testing::open_window(cx, options, |_, cx| {
        cx.new(|cx| Everything {
            focus: cx.focus_handle(),
        })
    });
    for theme in [Theme::dark(), Theme::light()] {
        cx.update(|cx| glint_theme::set_theme(theme, cx));
        cx.update_window(window, |_, window, cx| {
            window.blur(cx);
            window.render_frame(cx);
            let handle = view.read(cx).focus.clone();
            window.focus(&handle, cx);
            window.render_frame(cx);
        })
        .expect("render");
    }
}

/// An empty state with action rows (clickable) next to a plain hint.
struct Hints {
    clicks: Rc<Cell<usize>>,
}

impl Render for Hints {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        EmptyState::new("Empty")
            .action_hint("run", "Run", Some("cmd-r".into()), move |_, _, _| {
                clicks.set(clicks.get() + 1)
            })
            .action_hint("unbound", "Unbound", None, |_, _, _| {})
            .hint("Plain", "cmd-p")
    }
}

#[gpui_kit::test]
fn empty_state_action_rows_are_buttons(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_ui::init(cx);
    });
    let clicks = Rc::new(Cell::new(0));
    let (window, _) = glint_ui::testing::open_window(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(0.), px(0.)),
                size: size(px(600.), px(400.)),
            })),
            ..Default::default()
        },
        |_, cx| {
            cx.new(|_| Hints {
                clicks: clicks.clone(),
            })
        },
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let run = window.find("run");
        assert_eq!(run.role(), Some(gpui_kit::Role::Button));
        assert_eq!(run.label(), Some("Run"));
        let keys = format_keystroke("cmd-r", glint_ui::platform(cx));
        assert_eq!(run.description(), Some(keys.as_str()), "the shortcut");
        let unbound = window.find("unbound");
        assert_eq!(unbound.description(), None, "no chips without a key");
        window.click("run", cx);
        window.click("unbound", cx);
        window.click("run", cx);
    })
    .expect("render");
    assert_eq!(clicks.get(), 2);
}

use gpui_kit::InteractiveElement as _;

/// An empty state whose picker (a 100px block) may have something below it.
struct WithBelow {
    below: Option<f32>,
}

impl Render for WithBelow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let state = EmptyState::new("Pick one")
            .description("Something to pick.")
            .content(div().debug_selector(|| "picked".into()).h(px(100.)));
        // Nothing below yet is an empty block: the rest keeps its place.
        let height = self.below.unwrap_or(0.);
        state.below(div().debug_selector(|| "below".into()).h(px(height)))
    }
}

/// What comes below an empty state takes the room under it and moves nothing:
/// the rest stays where it was (a little above the middle), and rises only
/// when what is below does not fit in the room under it.
#[gpui_kit::test]
fn what_comes_below_an_empty_state_moves_nothing(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_ui::init(cx);
    });
    let (view, cx) = cx.add_window_view(|_, _| WithBelow { below: None });
    cx.simulate_resize(size(px(600.), px(800.)));
    let picked = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds("picked").expect("the picker").origin
    };
    let alone = picked(cx);
    let set = |below: Option<f32>, cx: &mut gpui_kit::VisualTestContext| {
        view.update(cx, |view, cx| {
            view.below = below;
            cx.notify();
        });
        picked(cx)
    };
    assert_eq!(set(Some(150.), cx), alone, "a card that fits moves nothing");
    let below = cx.debug_bounds("below").expect("drawn");
    assert!(below.origin.y > alone.y + px(100.), "under the picker");
    let crowded = set(Some(600.), cx);
    assert!(crowded.y < alone.y, "too tall to fit: the rest rises");
    assert_eq!(set(None, cx), alone, "and comes back when it goes");
}

/// The same words and rows, in Glint's card or in nothing (the kit's dialog is opened over
/// the window).
struct Ask {
    card: bool,
}

const ASK_TITLE: &str = "Delete the branch?";
const ASK_DETAIL: &str = "It is not merged: its two commits are lost.";

fn mark(name: &'static str, height: f32) -> gpui_kit::Div {
    div()
        .debug_selector(move || name.into())
        .w_full()
        .h(px(height))
}

impl Render for Ask {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let button = mark("button", 32.).w(px(80.));
        let row = mark("row", 40.);
        if self.card {
            return div().size_full().child(
                DialogCard::new("ask", px(440.))
                    .title(ASK_TITLE)
                    .description(ASK_DETAIL)
                    .on_close(|_, _, _| {})
                    .child(row)
                    .button(button),
            );
        }
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                DialogContent::new()
                    .debug_selector(|| "ask".into())
                    .w(px(440.))
                    .max_w(px(440.))
                    .child(
                        DialogHeader::new()
                            .child(DialogTitle::new().child(ASK_TITLE))
                            .child(DialogDescription::new().child(ASK_DETAIL)),
                    )
                    .child(row)
                    .child(DialogFooter::new().child(button)),
            )
    }
}

/// What one of the two dialogs looks like: where its row, its button and its × stand inside it,
/// and how its card is painted.
fn dialog_look(cx: &mut TestAppContext, theme: Theme, card: bool) -> [String; 5] {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_theme::set_theme(theme, cx);
        glint_ui::init(cx);
    });
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|_| Ask { card });
        gpui_kit::base::Root::new(view, window, cx)
    });
    cx.simulate_resize(size(px(800.), px(600.)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let surface = cx.debug_bounds("ask").expect("the card");
    let inside = |bounds: Bounds<gpui_kit::Pixels>| {
        format!("{:?} {:?}", bounds.origin - surface.origin, bounds.size)
    };
    let row = inside(cx.debug_bounds("row").expect("the row"));
    let button = inside(cx.debug_bounds("button").expect("the button"));
    let cross = inside(cx.debug_bounds("dialog-close").expect("the ×"));
    let painted = cx.update(|window, _| {
        let scaled = surface.scale(window.scale_factor());
        let quad = window
            .painted_quads()
            .into_iter()
            .find(|quad| quad.bounds == scaled)
            .expect("the card is painted");
        format!(
            "{:?} {:?} {:?} {:?}",
            quad.background, quad.border_color, quad.corner_radii, quad.border_widths
        )
    });
    [format!("{:?}", surface.size), row, button, cross, painted]
}

/// A dialog card has the size, the padding, the background, the border and the radius of the kit's
/// own dialog with the same content.
#[gpui_kit::test]
fn a_dialog_card_is_the_kits(cx: &mut TestAppContext) {
    for mut theme in [Theme::dark(), Theme::light()] {
        // As it stands, and not as it comes.
        theme.motion.animations = false;
        let kit = dialog_look(cx, theme.clone(), false);
        let card = dialog_look(cx, theme, true);
        assert_eq!(card, kit);
    }
}

/// A row of a tree or a list is as high with a small button of the kit in it as without one. The
/// row has no height of its own here, only the least one, so a control that is too high shows.
#[gpui_kit::test]
fn a_row_keeps_its_height_with_a_button(cx: &mut TestAppContext) {
    use glint_kit::badge::Badge;
    use glint_kit::button::{Button, ButtonSize};
    use glint_kit::checkbox::Checkbox;
    use glint_kit::switch::Switch;

    const ROWS: [&str; 9] = [
        "bare", "words", "outline", "icon", "named", "tag", "count", "box", "switch",
    ];
    struct Rows;
    impl Render for Rows {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let t = glint_theme::theme(cx).clone();
            div()
                .flex()
                .flex_col()
                .items_start()
                .children(ROWS.map(|name| {
                    let row = div()
                        .debug_selector(move || name.into())
                        .flex()
                        .items_center()
                        .min_h(t.metrics.row_height)
                        .text_size(t.font.ui_size)
                        .child("src/main.rs");
                    match name {
                        "words" => row.child(Button::new(name).ghost().xsmall().label("Stage")),
                        "outline" => row.child(Button::new(name).outline().xsmall().label("Stage")),
                        "icon" => row.child(
                            Button::new(name)
                                .ghost()
                                .size(ButtonSize::IconXs)
                                .icon(IconName::Plus),
                        ),
                        "named" => row.child(IconButton::new(name, IconName::Plus)),
                        "tag" => row.child(Badge::new().child("new")),
                        "count" => row.child(glint_ui::count_tag(12)),
                        "box" => row.child(Checkbox::new(name)),
                        "switch" => row.child(Switch::new(name).small()),
                        _ => row,
                    }
                }))
        }
    }
    for theme in [Theme::dark(), Theme::light()] {
        cx.update(|cx| {
            gpui_kit::init(cx);
            glint_theme::set_theme(theme, cx);
            glint_ui::init(cx);
        });
        let (_, cx) = cx.add_window_view(|_, _| Rows);
        cx.simulate_resize(size(px(400.), px(600.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        for row in ROWS {
            let height = cx.debug_bounds(row).expect("drawn").size.height;
            assert_eq!(height, px(24.), "the row with {row:?}");
        }
    }
}
