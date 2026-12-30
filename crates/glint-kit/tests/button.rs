//! `button`: long words give way to the icon after them.

use glint_kit::button::Button;
use gpui_kit::assets::IconName;
use gpui_kit::{
    InteractiveElement as _, IntoElement as _, ParentElement as _, Rgba, Styled as _,
    TestAppContext, div, px,
};

use crate::support::show;

#[gpui_kit::test]
fn long_words_leave_the_chevron_in(cx: &mut TestAppContext) {
    let window = show(cx, |_, cx| {
        div()
            .flex()
            .w(px(300.))
            .text_color(glint_kit::tokens::colors(cx).foreground)
            .child(
                Button::new("choice")
                    .outline()
                    .w_full()
                    .debug_selector(|| "choice".into())
                    .label("a-branch-with-a-name-that-is-much-longer-than-the-form-".repeat(3))
                    .dropdown_caret(true),
            )
            .into_any_element()
    });
    let color = window.update(|_, cx| glint_kit::tokens::colors(cx).foreground);
    let icon = format!(
        "icon {} #{:08x}",
        IconName::ChevronDown.path(),
        u32::from(Rgba::from(color))
    );
    let button = window.debug_bounds("choice").expect("the button");
    let chevron = window.debug_bounds(icon.leak()).expect("the chevron");
    assert_eq!(button.size.width, px(300.));
    assert!(
        chevron.right() < button.right() && chevron.left() > button.center().x,
        "{chevron:?} in {button:?}"
    );
}
