//! What every control does under the pointer, and what an avatar shows without its picture.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glint_kit::accordion::{Accordion, AccordionItem, AccordionTrigger};
use glint_kit::avatar::{Avatar, AvatarFallback, AvatarImage};
use glint_kit::button::Button;
use glint_kit::checkbox::Checkbox;
use glint_kit::context_menu::ContextMenuExt as _;
use glint_kit::item::{Item, ItemContent};
use glint_kit::link::Link;
use glint_kit::menu::PopupMenuItem;
use glint_kit::pagination::PaginationLink;
use glint_kit::radio_group::RadioGroupItem;
use glint_kit::resizable::{ResizablePanel, ResizablePanelGroup};
use glint_kit::slider::Slider;
use glint_kit::switch::{Switch, SwitchSize};
use glint_kit::toggle::Toggle;
use glint_kit::toggle_group::{ToggleGroup, ToggleGroupItem};
use gpui_kit::{
    AnyElement, FocusHandle, InteractiveElement as _, IntoElement as _, Modifiers, MouseButton,
    ParentElement as _, Styled as _, TestAppContext, div, px, relative,
};

use crate::shadcn::set_look;
use crate::support::show;

/// Whoever types goes on typing where they were: no button of the mouse gives a control the
/// keyboard, and the right one still opens the menu of the row the control is in.
#[gpui_kit::test]
fn a_press_leaves_the_keyboard_where_it_was(cx: &mut TestAppContext) {
    const NAMES: [&str; 13] = [
        "button",
        "toggle",
        "checkbox",
        "switch",
        "radio",
        "link",
        "accordion",
        "toggle group",
        "page",
        "item",
        "slider",
        "range",
        "split",
    ];
    fn control(name: &'static str) -> AnyElement {
        match name {
            "button" => Button::new(name).label("Words").into_any_element(),
            "toggle" => Toggle::new(name).child("Words").into_any_element(),
            "checkbox" => Checkbox::new(name).label("Words").into_any_element(),
            "switch" => Switch::new(name).label("Words").into_any_element(),
            "radio" => RadioGroupItem::new(name).label("Words").into_any_element(),
            "accordion" => Accordion::new(name)
                .child(AccordionItem::new("a").trigger(AccordionTrigger::new().child("Words")))
                .into_any_element(),
            "toggle group" => ToggleGroup::new(name)
                .child(ToggleGroupItem::new("a").child("Words"))
                .into_any_element(),
            "page" => PaginationLink::new(name).child("1").into_any_element(),
            "item" => Item::new()
                .on_click(name, |_, _, _| {})
                .child(ItemContent::new().child("Words"))
                .into_any_element(),
            "slider" => Slider::new(name)
                .w(px(100.))
                .default_value(50.)
                .into_any_element(),
            "range" => Slider::new(name)
                .w(px(100.))
                // Its end is under the pointer.
                .default_value((0., 50.))
                .into_any_element(),
            // The line between the two is under the pointer.
            "split" => ResizablePanelGroup::new(name)
                .w(px(101.))
                .h(px(20.))
                .panel(ResizablePanel::new())
                .panel(ResizablePanel::new())
                .into_any_element(),
            _ => Link::new(name).child("Words").into_any_element(),
        }
    }
    let focus: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let window = show(cx, {
        let focus = focus.clone();
        move |window, cx| {
            let handle = focus
                .borrow_mut()
                .get_or_insert_with(|| {
                    let handle = cx.focus_handle();
                    handle.focus(window, cx);
                    handle
                })
                .clone();
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(10.))
                .child(div().track_focus(&handle).size(px(20.)))
                .child(
                    div()
                        .id("row")
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(10.))
                        .children(NAMES.map(|name| {
                            div()
                                .debug_selector(move || name.into())
                                .child(control(name))
                        }))
                        .context_menu(|menu, _, _| menu.item(PopupMenuItem::new("Copy"))),
                )
                .into_any_element()
        }
    });
    let handle = focus.borrow().clone().expect("the page was drawn");
    for name in NAMES {
        let place = window.debug_bounds(name).expect(name).center();
        for button in [MouseButton::Left, MouseButton::Middle] {
            window.simulate_mouse_down(place, button, Modifiers::none());
            window.simulate_mouse_up(place, button, Modifiers::none());
            window.run_until_parked();
            assert!(
                window.update(|window, _| handle.is_focused(window)),
                "{name} took the keyboard at {button:?}"
            );
        }
        window.simulate_mouse_down(place, MouseButton::Right, Modifiers::none());
        window.simulate_mouse_up(place, MouseButton::Right, Modifiers::none());
        window.run_until_parked();
        assert!(
            window.debug_bounds("menu-content 0").is_some(),
            "{name} kept the menu of its row shut"
        );
        window.simulate_keystrokes("escape");
        assert!(
            window.update(|window, _| handle.is_focused(window)),
            "{name} has the keyboard after the menu"
        );
    }
}

/// shadcn's letters stand in until the picture is there, and when it never comes.
#[gpui_kit::test]
fn an_avatar_without_its_picture_shows_the_letters(cx: &mut TestAppContext) {
    let window = show(cx, |_, _| {
        div()
            .flex()
            .child(
                Avatar::new()
                    .image(AvatarImage::new(|_: &mut _, _: &mut _| {
                        Some(Err(gpui_kit::ImageCacheError::Asset(
                            "no such picture".into(),
                        )))
                    }))
                    .fallback(
                        AvatarFallback::new()
                            .debug_selector(|| "letters".into())
                            .child("AB"),
                    ),
            )
            .into_any_element()
    });
    let letters = window.debug_bounds("letters").expect("the letters");
    assert_eq!(letters.size.width, px(28.), "as large as the avatar");
}

/// A switch's thumb stands as far from the end of the track when it is on as from its start when it
/// is off, and as far from the top and the bottom: in every size, at every zoom, on a screen of any
/// density, and wherever the switch falls between the pixels of the screen.
#[gpui_kit::test]
fn a_switchs_thumb_reaches_both_ends(cx: &mut TestAppContext) {
    const SWITCHES: [(&str, SwitchSize, bool); 4] = [
        ("off", SwitchSize::Default, false),
        ("on", SwitchSize::Default, true),
        ("small-off", SwitchSize::Sm, false),
        ("small-on", SwitchSize::Sm, true),
    ];
    const SIDE: f32 = 200.;
    // How far the switches are moved, as a share of the box: GPUI puts a length in px on a whole
    // pixel of the screen, and leaves a share between two, as it does the middle of a row.
    let aside = Rc::new(Cell::new(0.));
    let shown = aside.clone();
    let window = show(cx, move |_, _| {
        let switches = div()
            .pt(relative(shown.get()))
            .pl(relative(shown.get()))
            .children(SWITCHES.map(|(name, size, on)| {
                Switch::new(name)
                    .debug_selector(|| name.into())
                    .size(size)
                    .checked(on)
            }));
        div().size(px(SIDE)).child(switches).into_any_element()
    });
    window.update(|_, cx| set_look("light", cx));
    // The smallest zoom, those around 100%, the densities of Windows' screens, the same on a Mac's,
    // and the largest zoom.
    for scale in [
        0.233, 0.694, 0.833, 1., 1.2, 1.25, 1.44, 1.5, 1.728, 1.75, 2., 2.4, 2.88, 4.3, 8.6,
    ] {
        window.simulate_scale_factor_change(scale);
        // In pixels of the screen.
        for by in [0., 0.25, 0.5, 0.75] {
            aside.set(by / (SIDE * scale));
            window.update(|window, _| window.refresh());
            window.run_until_parked();
            for (name, _, on) in SWITCHES {
                let place = window.debug_bounds(name).expect("the switch is drawn");
                let mut fills: Vec<_> = window.update(|window, _| {
                    let near = place.scale(scale).dilate(gpui_kit::ScaledPixels::from(1.));
                    window
                        .painted_quads()
                        .iter()
                        .filter(|quad| quad.background.as_solid().is_some_and(|ink| ink.a > 0.))
                        .map(|quad| quad.bounds)
                        .filter(|bounds| bounds.is_contained_within(&near))
                        .collect()
                });
                // A round one is painted in strips, and each of them says the whole.
                fills.dedup();
                let [track, thumb] = fills[..] else {
                    panic!("{name} is a track and a thumb, not {fills:?}");
                };
                let start = thumb.left() - track.left();
                let end = track.right() - thumb.right();
                let gaps = [
                    if on { end } else { start },
                    thumb.top() - track.top(),
                    track.bottom() - thumb.bottom(),
                ];
                let line = gpui_kit::ScaledPixels::from((scale - 0.5).ceil().max(1.));
                assert_eq!(
                    (gaps, thumb.size.width),
                    ([line; 3], thumb.size.height),
                    "{name} at {scale}, {by} of a pixel aside: the thumb is at {thumb:?} of {track:?}"
                );
            }
        }
    }
}
