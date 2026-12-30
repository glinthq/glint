//! `table`: rows of cells under a head.
//!
//! ```ignore
//! Table::new("runs")
//!     .accessibility_label("Runs")
//!     .header(TableHeader::new("header").row(
//!         TableRow::new("titles", 1)
//!             .child(TableHead::new(1).w(px(180.)).child("Run"))
//!             .child(TableHead::new(2).child("State")),
//!     ))
//!     .body(TableBody::new("body").row(
//!         TableRow::new("first", 2)
//!             .child(TableCell::new(1).w(px(180.)).child("main"))
//!             .child(TableCell::new(2).child("Done")),
//!     ))
//! ```
//!
//! GPUI lays out no tables: a column is as wide as each of its cells is told to be, and the cells
//! that are told nothing share the rest of the row.

use gpui_kit::base::{
    InteractiveElementExt as _, Table as BaseTable, TableBody as BaseBody,
    TableCaption as BaseCaption, TableCell as BaseCell, TableHead as BaseHead,
    TableHeader as BaseHeader, TableRow as BaseRow,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px, transparent_black,
};

use crate::part::{dressed, part};
use crate::scroll_area::thumbs;
use crate::tokens::{TEXT_SM, colors, rem};

/// The line under a row. `border-collapse` of the browser counts it into the cells over it: they
/// are as high with it as without.
const LINE: Pixels = px(1.);

/// Rows of cells, as wide as there is room. What is wider scrolls to the side.
///
/// shadcn: `Table`.
#[derive(IntoElement)]
pub struct Table {
    base: BaseTable,
    id: ElementId,
    caption: Option<TableCaption>,
    header: Option<TableHeader>,
    body: Option<TableBody>,
    footer: Option<TableFooter>,
}
part!(Table, styled);

impl Table {
    /// A table without rows.
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: BaseTable::new((id.clone(), "table")),
            id,
            caption: None,
            header: None,
            body: None,
            footer: None,
        }
    }

    /// The name assistive technology reads.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }

    /// What the table is about, under it.
    pub fn caption(mut self, caption: TableCaption) -> Self {
        self.caption = Some(caption);
        self
    }

    /// The names of its columns.
    pub fn header(mut self, header: TableHeader) -> Self {
        self.header = Some(header);
        self
    }

    /// Its rows.
    pub fn body(mut self, body: TableBody) -> Self {
        self.body = Some(body);
        self
    }

    /// What its rows come to.
    pub fn footer(mut self, footer: TableFooter) -> Self {
        self.footer = Some(footer);
        self
    }
}

impl RenderOnce for Table {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let scroll = window
            .use_keyed_state((id.clone(), "scroll"), cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let bar = thumbs((id.clone(), "bar"), &scroll, false, true);
        let rows = div()
            .id(id)
            .w_full()
            .overflow_x_scroll()
            .track_scroll(&scroll)
            // A wheel that turns down is for the page under it.
            .lock_scroll_axis()
            .child(
                // `w-full caption-bottom text-sm`
                dressed(self.base, |base| {
                    base.flex()
                        .flex_col()
                        .w_full()
                        .text_size(TEXT_SM.0)
                        .line_height(TEXT_SM.1)
                })
                .children(self.header)
                .children(self.body)
                .children(self.footer)
                .children(self.caption),
            );
        // `relative w-full overflow-x-auto`
        div().relative().w_full().flex_none().child(rows).child(bar)
    }
}

/// A part that holds rows, by the name of the table's part it stands on.
macro_rules! rows {
    ($name:ident, $base:ty) => {
        part!($name, styled);

        impl $name {
            /// Without rows.
            pub fn new(id: impl Into<ElementId>) -> Self {
                Self {
                    base: <$base>::new(id),
                    rows: Vec::new(),
                }
            }

            /// One more row.
            pub fn row(mut self, row: TableRow) -> Self {
                self.rows.push(row);
                self
            }

            /// More rows.
            pub fn rows(mut self, rows: impl IntoIterator<Item = TableRow>) -> Self {
                self.rows.extend(rows);
                self
            }
        }
    };
}

/// The names of a table's columns.
///
/// shadcn: `TableHeader`.
#[derive(IntoElement)]
pub struct TableHeader {
    base: BaseHeader,
    rows: Vec<TableRow>,
}
rows!(TableHeader, BaseHeader);

impl RenderOnce for TableHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `[&_tr]:border-b`
        dressed(self.base, |base| base.flex().flex_col()).children(self.rows)
    }
}

/// A table's rows.
///
/// shadcn: `TableBody`.
#[derive(IntoElement)]
pub struct TableBody {
    base: BaseBody,
    rows: Vec<TableRow>,
}
rows!(TableBody, BaseBody);

impl RenderOnce for TableBody {
    fn render(mut self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `[&_tr:last-child]:border-0`
        if let Some(last) = self.rows.last_mut() {
            last.lined = false;
        }
        dressed(self.base, |base| base.flex().flex_col()).children(self.rows)
    }
}

/// What a table's rows come to.
///
/// shadcn: `TableFooter`.
#[derive(IntoElement)]
pub struct TableFooter {
    base: BaseBody,
    rows: Vec<TableRow>,
}
rows!(TableFooter, BaseBody);

impl RenderOnce for TableFooter {
    fn render(mut self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        // `[&>tr]:last:border-b-0`
        if let Some(last) = self.rows.last_mut() {
            last.lined = false;
        }
        // `border-t bg-muted/50 font-medium`
        dressed(self.base, |base| {
            base.flex()
                .flex_col()
                .border_t(LINE)
                .border_color(c.border)
                .bg(c.muted.opacity(0.5))
                .font_weight(FontWeight::MEDIUM)
        })
        // The line is in the first row, as `border-collapse` has it.
        .child(div().flex().flex_col().mt(-LINE).children(self.rows))
    }
}

/// A row of cells.
///
/// shadcn: `TableRow`.
#[derive(IntoElement)]
pub struct TableRow {
    base: BaseRow,
    selected: bool,
    /// Whether there is a line under it.
    lined: bool,
}
part!(TableRow);
impl gpui_kit::StatefulInteractiveElement for TableRow {}

impl TableRow {
    /// An empty row, the `row`th of the table for assistive technology: the names of the columns
    /// are the first.
    pub fn new(id: impl Into<ElementId>, row: usize) -> Self {
        Self {
            base: BaseRow::new(id, row),
            selected: false,
            lined: true,
        }
    }

    /// `data-state="selected"`
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

impl RenderOnce for TableRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (muted, line) = (c.muted, c.border);
        // `hover:bg-muted/50 data-[state=selected]:bg-muted`, and the line under it
        dressed(self.base, |base| {
            base.flex()
                .w_full()
                .border_b(LINE)
                .border_color(if self.lined {
                    line
                } else {
                    transparent_black()
                })
                .when(self.selected, |row| row.bg(muted))
        })
        // In CSS too a selected row under the pointer has its own fill: the rule stands later.
        .when(!self.selected, |row| {
            row.hover(move |style| style.bg(muted.opacity(0.5)))
        })
    }
}

/// A cell: as wide as it is told, or as wide as the others that are told nothing.
fn cell<E: gpui_kit::Styled>(mut base: E, classes: impl FnOnce(E) -> E) -> E {
    let told = base.style().size.width.is_some();
    dressed(base, |base| {
        // `align-middle whitespace-nowrap`
        let base = base.flex().items_center().whitespace_nowrap().mb(-LINE);
        classes(if told {
            base.flex_none()
        } else {
            base.flex_1().min_w_0()
        })
    })
}

/// The name of a column.
///
/// shadcn: `TableHead`.
#[derive(IntoElement)]
pub struct TableHead {
    base: BaseHead,
}
part!(TableHead);

impl TableHead {
    /// The name of the `column`th column, the first being 1.
    pub fn new(column: usize) -> Self {
        Self {
            base: BaseHead::new(("head", column), column),
        }
    }
}

impl RenderOnce for TableHead {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = colors(cx).foreground;
        // `h-10 px-2 text-left font-medium text-foreground`
        cell(self.base, |base| {
            base.h(rem(2.5))
                .px(rem(0.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
        })
    }
}

/// What a row says about a column.
///
/// shadcn: `TableCell`.
#[derive(IntoElement)]
pub struct TableCell {
    base: BaseCell,
}
part!(TableCell);

impl TableCell {
    /// An empty cell of the `column`th column, the first being 1.
    pub fn new(column: usize) -> Self {
        Self {
            base: BaseCell::new(("cell", column), column),
        }
    }
}

impl RenderOnce for TableCell {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `p-2`
        cell(self.base, |base| base.p(rem(0.5)).pb(rem(0.5) + LINE))
    }
}

/// What a table is about, under it.
///
/// shadcn: `TableCaption`.
#[derive(IntoElement)]
pub struct TableCaption {
    base: BaseCaption,
}
part!(TableCaption);

impl TableCaption {
    /// Without words.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BaseCaption::new(id),
        }
    }
}

impl RenderOnce for TableCaption {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `mt-4 text-sm text-muted-foreground`, in the middle as the browser puts a caption
        dressed(self.base, |base| {
            base.flex()
                .justify_center()
                .mt(rem(1.))
                .text_size(TEXT_SM.0)
                .line_height(TEXT_SM.1)
                .text_color(colors(cx).muted_foreground)
        })
    }
}
