//! The loading spinner turns (the owner, 2026-12-17, saw that none did). That no file draws the
//! loader's glyph still is a rule of `owner_rules.rs`.

extern crate gpui_kit as gpui;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use glint_theme::Theme;
use gpui_kit::{
    Context, IntoElement, ParentElement as _, Render, TestAppContext, TimedTransformation,
    Transformation, Window, div, px,
};

/// A view with a spinner, and how many times it was drawn.
struct One(Rc<Cell<usize>>);

impl Render for One {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0.set(self.0.get() + 1);
        let t = glint_theme::theme(cx).clone();
        div().child(glint_ui::spinner(px(13.), t.text.faint, cx))
    }
}

/// It turns once a second as long as it is drawn, and stands still with Glint's animations off or
/// the system's motion reduced. GPUI turns it in the picture that is already drawn (its
/// `test_rotation_advances_without_rerendering`): the view around it, a whole chat or the window's
/// tabs, is not drawn again with every frame.
#[gpui_kit::test]
fn the_spinner_turns_unless_animations_are_off(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_ui::init(cx);
    });
    let drawn = Rc::new(Cell::new(0));
    let (_, cx) = cx.add_window_view(|_, _| One(drawn.clone()));
    for (animations, reduced, turns) in [
        (true, false, true),
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        let case = format!("animations {animations}, the system's motion reduced {reduced}");
        cx.update(|_, cx| {
            let mut theme = Theme::dark();
            theme.motion.animations = animations;
            glint_theme::set_theme(theme, cx);
            cx.set_reduce_motion(reduced);
            let a_second = Duration::from_secs(1);
            let turn = TimedTransformation::rotation(a_second, Transformation::default());
            let moves = glint_kit::spinner::turn(cx);
            assert_eq!(moves, turns.then(|| turn.with_max_fps(60.)), "{case}");
        });
        cx.run_until_parked();
        let before = drawn.get();
        assert!(before > 0, "{case}");
        for _ in 0..3 {
            cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
        assert_eq!(drawn.get(), before, "{case}: no frame draws the view again");
    }
}
