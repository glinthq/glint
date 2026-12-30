//! A block of code in Markdown as the kit's `CodeBlock`: its frame, its language at the start and
//! its buttons at the end.
//!
//! The text view draws the code itself, so that a selection goes on through it and the find bar
//! marks it. It takes a style for the block and one element for its corner; the header is drawn
//! from there over the block's whole width ([`Header`]).

use glint_kit::code_block::{
    CodeBlockActions, CodeBlockCopyButton, CodeBlockHeader, CodeBlockTitle, CodeBlockVariant,
    code_block_colors,
};
use glint_kit::tokens::{self, TEXT_SM, rem};
use glint_theme::Appearance;
use gpui_kit::base::{TextView, TextViewStyle};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, HighlightStyle,
    Hsla, InspectorElementId, InteractiveElement as _, IntoElement, LayoutId, ParentElement as _,
    Pixels, Style, StyleRefinement, Styled as _, Window, point, px, relative, size,
    transparent_black,
};

/// `leading-relaxed`
const LINE: f32 = 1.625;

/// The height of the header: its room above and a line of its words.
const HEADER: Pixels = px(28.);

/// `view` in the style `style`, each block of code in it as the kit's `CodeBlock`. `buttons` says
/// what stands before Copy, by the block's language and its code.
///
/// `copy` is the id of the button that copies, by which a test presses it.
pub fn with_code_blocks(
    view: TextView,
    style: TextViewStyle,
    copy: &'static str,
    buttons: impl Fn(Option<&str>, &str, &mut App) -> Vec<AnyElement> + Send + Sync + 'static,
    cx: &App,
) -> TextView {
    view.style(
        style
            // What is behind the buttons is the block's own ground, which may be see-through.
            .with_code_background(transparent_black())
            .with_code_block(frame(cx)),
    )
    .code_block_actions(move |block, _, cx| {
        let code = block.code();
        let language = block.lang().filter(|language| !language.is_empty());
        let before = buttons(language.as_deref(), &code, cx);
        let locale = crate::locale(cx);
        let copy = CodeBlockCopyButton::new(copy, code).words(
            glint_l10n::tr!(locale, "Copy"),
            glint_l10n::tr!(locale, "Copied"),
        );
        let actions = before
            .into_iter()
            .fold(CodeBlockActions::new(), CodeBlockActions::button)
            .button(copy.debug_selector(|| "copy".into()));
        let header = CodeBlockHeader::new()
            .w_full()
            .when_some(language, |header, language| {
                header.title(CodeBlockTitle::new().child(language))
            })
            .actions(actions);
        Header(header.into_any_element()).into_any_element()
    })
}

/// The style of Markdown that is read as a text of its own: the theme's colors and round tables,
/// with the words in `foreground`. Its blocks of code are [`with_code_blocks`]'s.
pub fn text_style(foreground: Hsla, cx: &App) -> TextViewStyle {
    let t = glint_theme::theme(cx);
    TextViewStyle::default()
        .with_foreground(foreground)
        .with_muted_foreground(t.text.muted)
        .with_link(t.accent.primary)
        .with_link_hover(t.accent.secondary)
        .with_selection(t.editor.selection)
        .with_border(t.border.subtle)
        .with_table(StyleRefinement::default().rounded(tokens::rounded_lg(cx)))
        .with_table_head(
            StyleRefinement::default()
                .bg(t.surface.panel)
                .text_color(t.text.muted),
        )
        .with_table_row_hover(t.surface.hover)
        .with_inline_code(HighlightStyle {
            background_color: Some(t.surface.selected),
            ..HighlightStyle::default()
        })
        .with_dark(t.appearance == Appearance::Dark)
}

/// The size of the code in a block: shadcn's `text-sm` where the settings' code is as large as it is
/// out of the box, and larger or smaller with it (`editor.fontSize`).
pub fn code_size(cx: &App) -> Pixels {
    /// `editor.fontSize` when nobody set it.
    const USUAL: f32 = 13.;
    TEXT_SM.0 * (glint_theme::theme(cx).font.code_size.as_f32() / USUAL)
}

/// The block without its header: `rounded-lg border border-input dark:bg-input/30`, and the room
/// around the code under a header, `px-3 pt-2 pb-3`.
fn frame(cx: &App) -> StyleRefinement {
    let (border, ground) = code_block_colors(CodeBlockVariant::Default, cx);
    StyleRefinement::default()
        .rounded(tokens::rounded_lg(cx))
        .border_1()
        .border_color(border)
        .bg(ground)
        .px(rem(0.75))
        .pt(HEADER + rem(0.5))
        .pb(rem(0.75))
        .text_size(code_size(cx))
        .line_height(relative(LINE))
}

/// The header of a block, drawn from the block's corner over its whole width.
///
/// The text view puts what it is given into a box that hangs `0.5rem` from the block's top and end
/// and is as wide as what is in it. This asks for all the width there is, which is the block's, and
/// lays the header out from the block's own corner.
struct Header(AnyElement);

impl Element for Header {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        // A little at the end is enough for the box: the header is drawn past it.
        let layout = window.request_measured_layout(Style::default(), |known, available, _, _| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => width,
                AvailableSpace::MinContent | AvailableSpace::MaxContent => px(0.),
            });
            size(width, px(1.))
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let inset = window.rem_size() * 0.5;
        // The room it was offered is the block's, less the box's own way from the end.
        let block = bounds.size.width + inset;
        let corner = point(bounds.right() + inset - block, bounds.top() - inset);
        let space = size(
            AvailableSpace::Definite(block),
            AvailableSpace::Definite(HEADER),
        );
        self.0.prepaint_as_root(corner, space, window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(window, cx);
    }
}
