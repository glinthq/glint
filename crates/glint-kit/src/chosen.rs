//! Which of a few things are chosen, by their values: the open parts of an accordion, the pressed
//! toggles of a group.

use std::rc::Rc;

use gpui_kit::{App, ElementId, Entity, SharedString, Window};

/// What is told which values are to be chosen.
pub(crate) type OnValueChange = Rc<dyn Fn(&[SharedString], &mut Window, &mut App)>;

/// What choosing a value does, or letting go of one that is chosen.
pub(crate) type Choose = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// What makes just these values the chosen ones.
pub(crate) type Settle = Rc<dyn Fn(Vec<SharedString>, &mut Window, &mut App)>;

/// What is chosen: its owner keeps it, or it does by itself.
#[derive(Default)]
pub(crate) struct Chosen {
    /// The owner's word.
    pub(crate) value: Option<Vec<SharedString>>,
    pub(crate) default_value: Vec<SharedString>,
    /// More than one may be chosen at a time.
    pub(crate) multiple: bool,
    pub(crate) on_change: Option<OnValueChange>,
}

impl Chosen {
    /// What is chosen now, and what a press on a value does.
    pub(crate) fn resolve(
        self,
        id: &ElementId,
        window: &mut Window,
        cx: &mut App,
    ) -> (Vec<SharedString>, Choose) {
        let (kept, multiple) = (self.value.clone(), self.multiple);
        let (chosen, now, settle) = self.settled(id, window, cx);
        let choose = move |value: &SharedString, window: &mut Window, cx: &mut App| {
            let now = kept.clone().unwrap_or_else(|| now.read(cx).clone());
            settle(pressed(now, value, multiple), window, cx);
        };
        (chosen, Rc::new(choose))
    }

    /// What is chosen now, what it keeps of that by itself, and what chooses other values.
    pub(crate) fn settled(
        self,
        id: &ElementId,
        window: &mut Window,
        cx: &mut App,
    ) -> (Vec<SharedString>, Entity<Vec<SharedString>>, Settle) {
        let first = self.default_value;
        let own = window.use_keyed_state((id.clone(), "value"), cx, move |_, _| first);
        let chosen = self.value.clone().unwrap_or_else(|| own.read(cx).clone());
        let (keeps, tell) = (self.value.is_none(), self.on_change);
        let kept = own.clone();
        let settle = move |next: Vec<SharedString>, window: &mut Window, cx: &mut App| {
            if keeps {
                let next = next.clone();
                kept.update(cx, |own, cx| {
                    *own = next;
                    cx.notify();
                });
            }
            if let Some(tell) = &tell {
                tell(&next, window, cx);
            }
        };
        (chosen, own, Rc::new(settle))
    }
}

/// What is chosen after a press on `value`: one that was chosen is let go, and where only one may
/// be, it takes the place of the other.
pub(crate) fn pressed(
    mut now: Vec<SharedString>,
    value: &SharedString,
    multiple: bool,
) -> Vec<SharedString> {
    let was = now.contains(value);
    now.retain(|other| multiple && other != value);
    if !was {
        now.push(value.clone());
    }
    now
}

/// `value`, `defaultValue`, `multiple` and `onValueChange` of what has a [`Chosen`] by the name of
/// `chosen`.
macro_rules! chooses {
    ($name:ty) => {
        impl $name {
            /// The values that are chosen: its owner keeps them.
            pub fn value(
                mut self,
                value: impl IntoIterator<Item = impl Into<gpui_kit::SharedString>>,
            ) -> Self {
                self.chosen.value = Some(value.into_iter().map(Into::into).collect());
                self
            }

            /// These are chosen at first, and it keeps by itself what is chosen after.
            pub fn default_value(
                mut self,
                value: impl IntoIterator<Item = impl Into<gpui_kit::SharedString>>,
            ) -> Self {
                self.chosen.default_value = value.into_iter().map(Into::into).collect();
                self
            }

            /// Many may be chosen at a time. Otherwise one takes the place of another.
            pub fn multiple(mut self, multiple: bool) -> Self {
                self.chosen.multiple = multiple;
                self
            }

            /// What is told which values are to be chosen.
            pub fn on_value_change(
                mut self,
                tell: impl Fn(&[gpui_kit::SharedString], &mut gpui_kit::Window, &mut gpui_kit::App)
                + 'static,
            ) -> Self {
                self.chosen.on_change = Some(std::rc::Rc::new(tell));
                self
            }
        }
    };
}
pub(crate) use chooses;
