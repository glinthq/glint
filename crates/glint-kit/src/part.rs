//! What every part of a component is: an element that takes children, styles and handlers, and
//! draws itself with shadcn's classes under what it was given.

/// Makes `$name`, a struct with a `base` that is a `Div` or a `Stateful<Div>`, an element one can
/// style, listen to and fill. `part!($name, children)`: what it is filled with waits in its
/// `children`, for a part that puts them inside something or after something;
/// `part!($name, styled)`: it takes only children of one kind, by a method of its own.
macro_rules! part {
    ($name:ty) => {
        part!(@style $name);

        impl gpui_kit::ParentElement for $name {
            fn extend(&mut self, elements: impl IntoIterator<Item = gpui_kit::AnyElement>) {
                gpui_kit::ParentElement::extend(&mut self.base, elements);
            }
        }
    };
    ($name:ty, children) => {
        part!(@style $name);

        impl gpui_kit::ParentElement for $name {
            fn extend(&mut self, elements: impl IntoIterator<Item = gpui_kit::AnyElement>) {
                self.children.extend(elements.into_iter().map(Into::into));
            }
        }
    };
    ($name:ty, styled) => {
        part!(@style $name);
    };
    (@style $name:ty) => {
        impl gpui_kit::Styled for $name {
            fn style(&mut self) -> &mut gpui_kit::StyleRefinement {
                gpui_kit::Styled::style(&mut self.base)
            }
        }

        impl gpui_kit::InteractiveElement for $name {
            fn interactivity(&mut self) -> &mut gpui_kit::Interactivity {
                gpui_kit::InteractiveElement::interactivity(&mut self.base)
            }
        }
    };
}
pub(crate) use part;

/// Something to do in a window, kept by more than one element.
pub(crate) type Act = std::rc::Rc<dyn Fn(&mut gpui_kit::Window, &mut gpui_kit::App)>;

/// What a press does.
type Pressed = Box<dyn Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App)>;

/// What a part that can be a button does then, and the name GPUI knows it by.
pub(crate) struct Press {
    id: gpui_kit::ElementId,
    act: Pressed,
}

impl Press {
    pub(crate) fn new(
        id: impl Into<gpui_kit::ElementId>,
        act: impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            act: Box::new(act),
        }
    }

    /// `render={<button />}`: `element` as a button. ↵ and Space press it too, Tab comes to it, and
    /// a press leaves the keyboard where it is.
    pub(crate) fn on(self, element: gpui_kit::Div) -> gpui_kit::Stateful<gpui_kit::Div> {
        use gpui_kit::{InteractiveElement as _, StatefulInteractiveElement as _, Styled as _};
        element
            .id(self.id)
            .role(gpui_kit::Role::Button)
            .tab_index(0)
            .cursor_pointer()
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .on_click(self.act)
    }
}

/// `base` with the classes of `classes`, and over them what the caller styled it with.
pub(crate) fn dressed<E: gpui_kit::Styled>(mut base: E, classes: impl FnOnce(E) -> E) -> E {
    use gpui_kit::base::StyledExt as _;
    let own = std::mem::take(base.style());
    classes(base).refine_style(&own)
}

/// The corner an element was given by its caller, or `corner`: what is drawn around it follows it.
pub(crate) fn own_corner<E: gpui_kit::Styled>(
    element: &mut E,
    corner: gpui_kit::Pixels,
    window: &gpui_kit::Window,
) -> gpui_kit::Pixels {
    let own = element.style().corner_radii.top_left;
    own.map_or(corner, |own| own.to_pixels(window.rem_size()))
}

/// How long something takes to open by its height: `duration-200`, `animate-accordion-down`.
const FOLDS: std::time::Duration = std::time::Duration::from_millis(200);

/// `content` while it is open, and on its way there and back: it opens by its height.
pub(crate) fn folds(
    id: &gpui_kit::ElementId,
    open: bool,
    content: gpui_kit::AnyElement,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::App,
) -> Option<gpui_kit::AnyElement> {
    use gpui_kit::IntoElement as _;
    use gpui_kit::base::motion::{MotionReveal, Transition, transition};
    let to = if open { 1. } else { 0. };
    let shown = if crate::tokens::animates(cx) {
        transition(
            (id.clone(), "height"),
            to,
            Transition::new(FOLDS),
            window,
            cx,
        )
    } else {
        to
    };
    if !open && shown <= 0. {
        return None;
    }
    if shown >= 1. {
        return Some(content);
    }
    Some(MotionReveal::new((id.clone(), "content"), shown, content).into_any_element())
}

/// Which side a layer slides in from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum From {
    /// `slide-in-from-top-2`
    Above,
    /// `slide-in-from-bottom-2`
    Below,
    /// `slide-in-from-left-2`
    Left,
    /// `slide-in-from-right-2`
    Right,
    /// It only fades in: a dialog.
    Nowhere,
}

/// `animate-in fade-in-0 slide-in-from-*-2` for a layer that has just opened. It does
/// not grow as shadcn's does: GPUI scales nothing but an SVG. `from` is asked at every frame: a
/// layer learns only as it is laid out on which side it fits.
pub(crate) fn comes_in<E>(
    surface: E,
    id: impl Into<gpui_kit::ElementId>,
    from: impl Fn() -> From + 'static,
    shadow: Vec<gpui_kit::BoxShadow>,
    takes: std::time::Duration,
    cx: &gpui_kit::App,
) -> gpui_kit::AnyElement
where
    E: gpui_kit::Styled + gpui_kit::IntoElement + 'static,
{
    use crate::tokens;
    use gpui_kit::{AnimationExt as _, IntoElement as _};
    if !tokens::animates(cx) {
        return surface.into_any_element();
    }
    let motion = gpui_kit::Animation::new(takes).with_easing(gpui_kit::ease_out_quint());
    surface
        .with_animation(id, motion, move |surface, shown| {
            let away = tokens::SLIDE * (1. - shown);
            // The fill does not hide the shadow under it until it is opaque.
            let ink = shown * shown * shown;
            let mut shadow = shadow.clone();
            for layer in &mut shadow {
                layer.color = layer.color.opacity(ink);
            }
            match from() {
                From::Above => surface.top(-away),
                From::Below => surface.top(away),
                From::Left => surface.left(-away),
                From::Right => surface.left(away),
                From::Nowhere => surface,
            }
            .opacity(shown)
            .shadow(shadow)
        })
        .into_any_element()
}

/// What stands beside a control.
#[derive(Clone, Default)]
pub(crate) struct Words {
    pub(crate) label: Option<gpui_kit::SharedString>,
    pub(crate) description: Option<gpui_kit::SharedString>,
}

/// A control and the words beside it, in the element that takes the press: shadcn's
/// `<Field orientation="horizontal">` with a `<FieldLabel>`. Without words the element is as big
/// as the control, which is `height` high.
pub(crate) fn with_label<E>(
    row: E,
    control: gpui_kit::Div,
    height: gpui_kit::Pixels,
    words: Words,
    disabled: bool,
    cx: &gpui_kit::App,
) -> E
where
    E: gpui_kit::Styled + gpui_kit::ParentElement + gpui_kit::InteractiveElement,
{
    use crate::tokens::{TEXT_SM, colors, rem};
    use gpui_kit::prelude::FluentBuilder as _;
    use gpui_kit::{ParentElement as _, Styled as _};
    // `leading-snug`
    let line = TEXT_SM.0 * 1.375;
    // A press leaves the keyboard where it is, as a button's does.
    let row = row.on_any_mouse_down(|_, window, _| window.prevent_default());
    let Some(label) = words.label else {
        return dressed(row, |row| row.flex().flex_none()).child(control);
    };
    dressed(row, |row| {
        // The control stands at the middle of the first line, however many there are.
        row.flex().min_w_0().items_start().gap(rem(0.5))
    })
    .child(control.mt(((line - height) / 2.).max(gpui_kit::px(0.))))
    .child(
        // `flex w-fit gap-2 text-sm leading-snug font-medium select-none`
        gpui_kit::div()
            .min_w_0()
            .mt(((height - line) / 2.).max(gpui_kit::px(0.)))
            .text_size(TEXT_SM.0)
            .line_height(line)
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .when(disabled, |words| words.opacity(0.5))
            .child(label)
            // `<FieldContent>`: `gap-0.5`; `<FieldDescription>`: `text-left text-sm leading-normal
            // font-normal text-muted-foreground`
            .children(words.description.map(|description| {
                gpui_kit::div()
                    .mt(rem(0.125))
                    .line_height(TEXT_SM.0 * 1.5)
                    .font_weight(gpui_kit::FontWeight::NORMAL)
                    .text_color(colors(cx).muted_foreground)
                    .child(description)
            })),
    )
}
