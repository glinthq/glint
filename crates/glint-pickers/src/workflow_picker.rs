//! ⇧⌘P "GitHub: Run Workflow…": the project's workflows that can be started by hand (their file has
//! `workflow_dispatch`), each by its name with its path muted, the open file's first. Confirming
//! opens the Run workflow form for it.

use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use glint_ui::{HighlightedLabel, IconName, icon};
use gpui_kit::{
    AnyElement, App, Context, DismissEvent, IntoElement, SharedString, Task, Window, div, px,
};

use glint_base::github::RunRequest;

/// What opens the form of the picked workflow, in the window that opened the picker.
pub type OpenRunForm = std::rc::Rc<dyn Fn(RunRequest, &mut Window, &mut App)>;

/// The [`PickerDelegate`] of "GitHub: Run Workflow…".
pub struct WorkflowPicker {
    open: OpenRunForm,
    requests: Vec<RunRequest>,
    rows: Vec<usize>,
    selected: usize,
}

impl WorkflowPicker {
    /// A picker of `requests`, in the order given, the form of a picked one opened by `open`.
    pub fn new(open: OpenRunForm, requests: Vec<RunRequest>) -> Self {
        let mut picker = Self {
            open,
            requests,
            rows: Vec::new(),
            selected: 0,
        };
        picker.rebuild("");
        picker
    }

    /// The rows as drawn: each workflow's name and path (tests).
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|&ix| {
                let request = &self.requests[ix];
                format!("{} {}", request.name, request.workflow.path)
            })
            .collect()
    }

    fn rebuild(&mut self, query: &str) {
        let query = query.trim().to_lowercase();
        self.rows = self
            .requests
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                query.is_empty()
                    || r.name.to_lowercase().contains(&query)
                    || r.workflow.path.to_lowercase().contains(&query)
            })
            .map(|(ix, _)| ix)
            .collect();
        self.selected = 0;
    }
}

impl PickerDelegate for WorkflowPicker {
    fn placeholder(&self) -> SharedString {
        "Workflow to run".into()
    }

    fn match_count(&self) -> usize {
        self.rows.len()
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(&mut self, ix: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        self.selected = ix;
    }

    fn update_matches(
        &mut self,
        query: &str,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        self.rebuild(query);
        Task::ready(())
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx);
        let Some(request) = self.rows.get(ix).and_then(|&i| self.requests.get(i)) else {
            return div().into_any_element();
        };
        PickerRow::new(HighlightedLabel::new(request.name.clone(), Vec::new()))
            .leading(icon(IconName::Workflow, px(14.), t.text.primary))
            .selected(selected)
            .trailing_text(request.workflow.path.clone())
            .into_any_element()
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(request) = self
            .rows
            .get(self.selected)
            .and_then(|&ix| self.requests.get(ix))
            .cloned()
        else {
            return;
        };
        cx.emit(DismissEvent);
        let open = self.open.clone();
        window.defer(cx, move |window, cx| open(request, window, cx));
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        vec![KeyHint::new("enter", "open the form")]
    }

    fn empty_text(&self) -> SharedString {
        "No workflow matches".into()
    }
}
