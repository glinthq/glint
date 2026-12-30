//! `native-select`: a select that looks like the browser's own, for a short list of words.
//!
//! ```ignore
//! NativeSelect::new("status")
//!     .value(self.status.clone())
//!     .option(NativeSelectOption::new("todo", "To do"))
//!     .group(
//!         NativeSelectOptGroup::new("Closed")
//!             .option(NativeSelectOption::new("done", "Done")),
//!     )
//!     .on_change(cx.listener(|this, status: &SharedString, _, cx| this.set_status(status, cx)))
//! ```
//!
//! On the web the system opens its own list from it. No system lends its list to a window that
//! draws itself, so here it is the list of [`crate::select::Select`], with its keys.

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StyleRefinement, Styled, Window, div, px,
};

use crate::part::dressed;
use crate::select::{Select, SelectOption, SelectSize};
use crate::tokens::rem;

/// How high a native select is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NativeSelectSize {
    /// 24.5 px.
    Sm,
    /// 28 px, as a field is.
    #[default]
    Default,
}

/// One of the answers.
///
/// shadcn: `NativeSelectOption`.
pub struct NativeSelectOption {
    value: SharedString,
    label: SharedString,
    disabled: bool,
}

impl NativeSelectOption {
    /// An answer in words, and the value its owner knows it by.
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            disabled: false,
        }
    }

    /// It cannot be picked now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Answers that belong together, under a heading.
///
/// shadcn: `NativeSelectOptGroup`.
pub struct NativeSelectOptGroup {
    label: SharedString,
    disabled: bool,
    options: Vec<NativeSelectOption>,
}

impl NativeSelectOptGroup {
    /// A group without answers.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            disabled: false,
            options: Vec::new(),
        }
    }

    /// One more answer in it.
    pub fn option(mut self, option: NativeSelectOption) -> Self {
        self.options.push(option);
        self
    }

    /// None of its answers can be picked now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

enum Entry {
    Option(NativeSelectOption),
    Group(NativeSelectOptGroup),
}

type OnChange = Box<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// A select for a short list of words. It is as wide as the longest of them.
///
/// Styling it styles the button.
///
/// shadcn: `NativeSelect`.
#[derive(IntoElement)]
pub struct NativeSelect {
    select: Select,
    id: ElementId,
    size: NativeSelectSize,
    entries: Vec<Entry>,
    value: Option<SharedString>,
    default_value: Option<SharedString>,
    on_change: Option<OnChange>,
}

impl Styled for NativeSelect {
    fn style(&mut self) -> &mut StyleRefinement {
        self.select.style()
    }
}

impl NativeSelect {
    /// One without answers.
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            select: Select::new(id.clone()),
            id,
            size: NativeSelectSize::Default,
            entries: Vec::new(),
            value: None,
            default_value: None,
            on_change: None,
        }
    }

    /// One more answer.
    pub fn option(mut self, option: NativeSelectOption) -> Self {
        self.entries.push(Entry::Option(option));
        self
    }

    /// A few more answers, under a heading.
    pub fn group(mut self, group: NativeSelectOptGroup) -> Self {
        self.entries.push(Entry::Group(group));
        self
    }

    /// Which answer is picked at first: the first that can be, if nothing else is said, as in a
    /// browser. It keeps by itself what is picked after.
    pub fn default_value(mut self, value: impl Into<SharedString>) -> Self {
        self.default_value = Some(value.into());
        self
    }

    /// Which answer is picked: its owner keeps it.
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// How high it is.
    pub fn size(mut self, size: NativeSelectSize) -> Self {
        self.size = size;
        self
    }

    /// Nothing can be picked now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.select = self.select.disabled(disabled);
        self
    }

    /// What is picked was refused (`aria-invalid`).
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.select = self.select.invalid(invalid);
        self
    }

    /// What it is to pick, for assistive technology.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.select = self.select.accessibility_label(label);
        self
    }

    /// Told the value of the answer that was picked, when it is another one.
    pub fn on_change(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for NativeSelect {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let first = self.default_value;
        let own = window.use_keyed_state((self.id, "value"), cx, |_, _| first);
        let owned = self.value.is_some();
        let value = self.value.or_else(|| own.read(cx).clone());
        let mut select = self.select.size(match self.size {
            NativeSelectSize::Sm => SelectSize::Sm,
            NativeSelectSize::Default => SelectSize::Default,
        });
        let mut answers: Vec<NativeSelectOption> = Vec::new();
        let mut in_group = false;
        for entry in self.entries {
            match entry {
                Entry::Option(option) => {
                    // It does not belong under the heading before it.
                    if std::mem::take(&mut in_group) {
                        select = select.separator();
                    }
                    select = select.option(row(&option));
                    answers.push(option);
                }
                Entry::Group(group) => {
                    in_group = true;
                    select = select.heading(group.label);
                    for option in group.options {
                        let disabled = option.disabled || group.disabled;
                        let option = option.disabled(disabled);
                        select = select.option(row(&option));
                        answers.push(option);
                    }
                }
            }
        }
        let picked = match &value {
            Some(value) => answers.iter().position(|answer| answer.value == *value),
            None => answers.iter().position(|answer| !answer.disabled),
        };
        let words = picked.map_or_else(SharedString::default, |ix| answers[ix].label.clone());
        // `w-fit` of a browser's select: it is as wide as its longest answer whichever is picked, and
        // does not jump when another one is.
        let shown = div()
            .w_full()
            .min_w_0()
            .debug_selector(|| "native-select-words".into())
            .child(div().truncate().child(words))
            .children(answers.iter().map(|answer| {
                div()
                    .h(px(0.))
                    .overflow_hidden()
                    .child(answer.label.clone())
            }));
        let values: Vec<_> = answers.into_iter().map(|answer| answer.value).collect();
        let on_change = self.on_change;
        select = select.on_change(move |ix, window, cx| {
            let Some(value) = values.get(*ix) else {
                return;
            };
            if !owned {
                own.update(cx, |own, cx| {
                    *own = Some(value.clone());
                    cx.notify();
                });
            }
            if let Some(on_change) = &on_change {
                on_change(value, window, cx);
            }
        });
        // `py-1 pr-8 pl-2.5`, and the arrow is `absolute right-2.5 size-4`: from the border's
        // outer edge, 2.5 to it, 4 for it, and the rest of 8 between it and the words.
        dressed(select.selected(picked).value(shown), |select| {
            select.pe(rem(0.625) - px(1.), cx).gap(rem(0.375) + px(1.))
        })
    }
}

fn row(option: &NativeSelectOption) -> SelectOption {
    SelectOption::new(option.label.clone()).disabled(option.disabled)
}
