//! The loading spinner turns (the owner, 2026-12-17, saw that none did). That no file draws the
//! loader's glyph still is a rule of `owner_rules.rs`.

extern crate gpui_kit as gpui;

use glint_theme::Theme;
use gpui_kit::{Context, IntoElement, ParentElement as _, Render, TestAppContext, Window, div, px};

struct One;

impl Render for One {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        div().child(glint_ui::spinner(px(13.), t.text.faint, cx))
    }
}

/// It asks for the next frame as long as it is drawn, and for none with Glint's animations off or
/// the system's motion reduced.
#[gpui_kit::test]
fn the_spinner_turns_unless_animations_are_off(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_ui::init(cx);
    });
    let (_, cx) = cx.add_window_view(|_, _| One);
    for (animations, reduced, turns) in [
        (true, false, true),
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        cx.update(|window, cx| {
            let mut theme = Theme::dark();
            theme.motion.animations = animations;
            glint_theme::set_theme(theme, cx);
            cx.set_reduce_motion(reduced);
            // What the frames before asked for.
            window.simulate_next_frame(cx);
        });
        let frames = [0; 3].map(|_| {
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                window.simulate_next_frame(cx) > 0
            })
        });
        assert_eq!(
            frames, [turns; 3],
            "animations {animations}, the system's motion reduced {reduced}"
        );
    }
}
