//! Markdown views that fetch nothing.
//!
//! Most of the Markdown Glint draws was written by somebody else: an agent's reply, what a tool
//! returned, a language server's note. Such text can name any address, and the kit's text view
//! asks for a picture the moment it draws one. An agent that read a poisoned file could be made
//! to write what it knows into a picture's address, and drawing its reply would send that away,
//! with no click. So Glint makes its Markdown views here:
//!
//! - [`view`] and [`view_of`] draw a picture only when it is written into the text itself
//!   (`data:`), which asks nobody for anything. Resting the pointer on a link shows its address:
//!   what a link says is the text's word, where it goes is not;
//! - [`for_view`] writes every other picture as a link with its description. It wraps, is found,
//!   copied and opened as the text's other links are. [`Growing`] does the same for a reply that
//!   is still being written.
//!
//! `clippy.toml` forbids the kit's own constructors, so a view that does load pictures says so
//! where it is made, next to a rule of its own for them (the Markdown preview and an extension's
//! page load `https` ones).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use ::markdown::mdast::Node;
use ::markdown::{ParseOptions, to_mdast};
use data_url::DataUrl;
use glint_platform::crash;
use gpui_kit::base::text::TextViewState;

pub use crate::code_frame::{text_style, with_code_blocks};
use gpui_kit::base::TextView;
use gpui_kit::{
    AnyView, App, AppContext as _, Asset, Context, ElementId, Entity, Image, ImageCacheError,
    ImageFormat, ImageSource, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    RenderImage, SharedString, SharedUri, Task, Window, div,
};

use crate::tooltip_element;

/// How many characters of an address a tooltip shows: enough for the host and the path, not for
/// all that can be packed into a query.
const ADDRESS_SHOWN: usize = 200;

/// How long the pointer rests on a link before its address shows, as at GPUI's own tooltips.
const RESTS: Duration = Duration::from_millis(500);

/// How many texts with pictures [`view`] keeps the links of: more than a window shows at once.
const KEPT: usize = 32;

/// The tags that draw a picture: a browser, and so the kit, reads the second as the first.
const PICTURE_TAGS: [&str; 2] = ["img", "image"];

/// Which addresses a click in the view can open, and so which pictures become links. One at any
/// other address stays a picture that is not there: its description beside a crossed-out frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opens {
    /// Addresses on the web: `https://` and `http://`.
    Web,
    /// Files as well: any address.
    WebAndFiles,
}

impl Opens {
    fn opens(self, address: &str) -> bool {
        match self {
            Self::Web => has_scheme(address, "https://") || has_scheme(address, "http://"),
            Self::WebAndFiles => !address.trim().is_empty(),
        }
    }
}

/// A view of the Markdown `text`, its pictures as links (see the module).
#[expect(
    clippy::disallowed_methods,
    reason = "made here so that it fetches nothing"
)]
pub fn view(id: impl Into<ElementId>, text: impl Into<SharedString>, opens: Opens) -> TextView {
    fetching_nothing(TextView::markdown(id, lately_drawn(text.into(), opens)))
}

/// A view of the Markdown that `state` holds. The text given to `state` goes through [`for_view`]
/// first; a picture left in it is not fetched, but is no link either.
#[expect(
    clippy::disallowed_methods,
    reason = "made here so that it fetches nothing"
)]
pub fn view_of(state: &Entity<TextViewState>) -> TextView {
    fetching_nothing(TextView::new(state))
}

fn fetching_nothing(view: TextView) -> TextView {
    view.image_source(written_in_the_text)
        // One that goes nowhere is the words it says.
        .link(|link, _| {
            let address = as_opened(&link.url);
            (!address.is_empty()).then(|| link.clone().url(address))
        })
        .link_tooltip(|address, _, cx| {
            cx.new(|_| Destination(shown_address(address).into()))
                .into()
        })
}

/// `address` as a browser reads it: without the line breaks and tabs in it, which would hide where
/// it goes from the person who reads it.
fn as_opened(address: &SharedString) -> SharedString {
    if address.trim().len() == address.len() && !address.contains(char::is_control) {
        return address.clone();
    }
    let read: String = address.chars().filter(|c| !c.is_control()).collect();
    read.trim().to_string().into()
}

/// The tooltip of a link: where it goes, once the pointer has rested there. The kit shows what it
/// gets at once, and an address would flash at every link the pointer passes.
struct Destination(SharedString);

/// How long the pointer has been on a link: long enough or not.
struct Rest {
    is_over: bool,
    shown: Option<AnyView>,
    _wait: Task<()>,
}

impl Render for Destination {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Begins anew when this was off the screen: the kit gives the same tooltip again when the
        // pointer comes back to the link.
        let rest = window.use_state(cx, |_, cx| {
            let wait = cx.background_executor().timer(RESTS);
            Rest {
                is_over: false,
                shown: None,
                _wait: cx.spawn(async move |this, cx| {
                    wait.await;
                    this.update(cx, |this: &mut Rest, cx| {
                        this.is_over = true;
                        cx.notify();
                    })
                    .ok();
                }),
            }
        });
        let address = self.0.clone();
        let shown = rest.update(cx, |rest, cx| {
            if rest.is_over && rest.shown.is_none() {
                let tooltip = tooltip_element(move |_, _| {
                    let shown = address.clone();
                    div()
                        .debug_selector(move || format!("link-address-{shown}"))
                        .child(address.clone())
                });
                rest.shown = Some(tooltip.at_pointer(window).build(window, cx));
            }
            rest.shown.clone()
        });
        div().children(shown)
    }
}

/// The one picture such a view draws: that written into the text.
fn written_in_the_text(address: &SharedUri) -> ImageSource {
    let address = address.clone();
    ImageSource::from(move |window: &mut Window, cx: &mut App| {
        if is_written_in(&address) {
            window.use_asset::<WrittenIn>(&address, cx)
        } else {
            Some(Err(ImageCacheError::Asset(
                "a picture that has to be fetched is not drawn here".into(),
            )))
        }
    })
}

/// Reads the picture out of its `data:` address, once for the app's life.
enum WrittenIn {}

impl Asset for WrittenIn {
    type Source = SharedUri;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        address: SharedUri,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let svg = cx.svg_renderer();
        async move {
            let image = image_in(&address).ok_or_else(|| {
                ImageCacheError::Asset("the address holds no picture Glint can read".into())
            })?;
            image.to_image_data(svg).map_err(Into::into)
        }
    }
}

/// The picture in a `data:` address.
fn image_in(address: &str) -> Option<Image> {
    let url = DataUrl::process(address).ok()?;
    let kind = url.mime_type();
    let format = ImageFormat::from_mime_type(&format!("{}/{}", kind.type_, kind.subtype))?;
    let (bytes, _) = url.decode_to_vec().ok()?;
    Some(Image::from_bytes(format, bytes))
}

/// Whether `address` starts with `scheme`, whatever its case.
fn has_scheme(address: &str, scheme: &str) -> bool {
    address
        .trim_start()
        .get(..scheme.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
}

/// Whether the picture is in the address itself.
fn is_written_in(address: &str) -> bool {
    has_scheme(address, "data:")
}

/// `address` as a tooltip shows it, cut when it is long, but never at its host: that says where
/// a click goes. A name and a password in front of the host, which could pass for one, are left
/// out, and so is the beginning of a host longer than any there is.
fn shown_address(address: &str) -> String {
    let (mut shown, host, rest) = parts(address);
    let name = host.rfind('@').map_or(0, |at| at + 1);
    let too_long = host.char_indices().rev().nth(ADDRESS_SHOWN - 1);
    let from = too_long.map_or(name, |(at, _)| at.max(name));
    if from > 0 {
        shown.push('…');
    }
    shown.push_str(&host[from..]);
    let left = ADDRESS_SHOWN.saturating_sub(shown.chars().count());
    match rest.char_indices().nth(left) {
        Some((end, _)) => {
            shown.push_str(&rest[..end]);
            shown.push('…');
        }
        None => shown.push_str(rest),
    }
    shown
}

/// What `address` has before its host, the host, with a name and a password if there are any, and
/// what comes after it. All is after it when it has none.
fn parts(address: &str) -> (String, &str, &str) {
    let web = has_scheme(address, "https:") || has_scheme(address, "http:");
    let found = address.split_once(':').and_then(|(scheme, after)| {
        // A browser finds the host after any number of slashes, and reads `\` as one.
        let host = if web {
            Some(after.trim_start_matches(['/', '\\']))
        } else {
            after.strip_prefix("//").filter(|_| scheme.len() < 32)
        };
        Some((scheme, host?))
    });
    let Some((scheme, host)) = found else {
        return (String::new(), "", address);
    };
    let end = host.find(['/', '\\', '?', '#']).unwrap_or(host.len());
    let (host, rest) = host.split_at(end);
    (format!("{scheme}://"), host, rest)
}

/// [`for_view`] for a view that is made anew every frame, nearly always of the text it had: what
/// the last few texts became is kept.
fn lately_drawn(text: SharedString, opens: Opens) -> SharedString {
    thread_local! {
        static LATELY: RefCell<VecDeque<(SharedString, Opens, SharedString)>> =
            const { RefCell::new(VecDeque::new()) };
    }
    if !may_change(&text) {
        return text;
    }
    LATELY.with_borrow_mut(|lately| {
        let known = lately
            .iter()
            .find(|(source, opened, _)| *opened == opens && *source == text);
        if let Some((_, _, shown)) = known {
            return shown.clone();
        }
        let shown = match for_view(&text, opens) {
            Cow::Borrowed(_) => text.clone(),
            Cow::Owned(shown) => shown.into(),
        };
        lately.truncate(KEPT - 1);
        lately.push_front((text, opens, shown.clone()));
        shown
    })
}

/// Whether [`for_view`] may have something to write in `text`, a picture or a link by name: a
/// cheap look before the text is parsed.
fn may_change(text: &str) -> bool {
    may_name_pictures(text) || may_give_names(text)
}

fn may_name_pictures(text: &str) -> bool {
    // The address is in the same paragraph: `vec![` in a block of code has none after it.
    let with_address = |paragraph: &str| {
        let picture = paragraph.split_once("![");
        picture.is_some_and(|(_, rest)| rest.contains("]("))
    };
    let tag = |(at, _)| {
        PICTURE_TAGS.iter().any(|name| {
            let there = text.get(at + 1..at + 1 + name.len());
            there.is_some_and(|there| there.eq_ignore_ascii_case(name))
        })
    };
    text.split("\n\n").any(with_address) || text.match_indices('<').any(tag)
}

fn may_give_names(text: &str) -> bool {
    // `[name]: address` starts its line, but for the marks of a quote or a list.
    let mut from = 0;
    text.split_inclusive(['\n', '\r']).any(|line| {
        let marks = line.find(|c: char| c.is_alphabetic() || matches!(c, '[' | '\\'));
        let start = from + marks.unwrap_or(0);
        from += line.len();
        text[start..].strip_prefix('[').is_some_and(ends_a_name)
    })
}

/// Whether the name that `text` starts with, after its `[`, is given an address: whether its `]`
/// has a `:` after it. A name can go on over the next line, and holds no other bracket.
fn ends_a_name(text: &str) -> bool {
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => return false,
            ']' => return text[at + 1..].starts_with(':'),
            _ => {}
        }
    }
    false
}

/// The blocks of `text` as the kit's view reads it. `None` when the parser fails: it panics on some
/// texts (wooorm/markdown-rs#275), and the kit shows such a text as it is.
fn parsed(text: &str, formulas: bool) -> Option<Vec<Node>> {
    let mut options = ParseOptions::gfm();
    options.constructs.math_text = formulas;
    options.constructs.math_flow = formulas;
    match crash::catching(|| to_mdast(text, &options))? {
        Ok(Node::Root(root)) => Some(root.children),
        _ => None,
    }
}

/// `text`, which is Markdown, as [`view_of`] is to show it.
///
/// Each picture that would have to be fetched is a link to it: the picture's description, or the
/// end of its address when it has none. Inside a link (a badge) it is that link's words, wherever
/// it is itself. Any other stays that is written into the text (`data:`), or is at an address
/// `opens` says a click cannot open.
///
/// A link by name (`[text][name]`) gets the address the name stands for: the kit's view forgets
/// it (gpui-base 0.13.0), and a click would open nothing.
///
/// ```
/// # use glint_ui::markdown::{Opens, for_view};
/// let reply = "See ![the plan](https://docs.example/plan.png).";
/// let shown = for_view(reply, Opens::Web);
/// assert_eq!(shown, "See [the plan](<https://docs.example/plan.png>).");
/// ```
pub fn for_view(text: &str, opens: Opens) -> Cow<'_, str> {
    if !may_change(text) {
        return Cow::Borrowed(text);
    }
    match parsed(text, true) {
        Some(blocks) => shown(text, 0, &blocks, Some(opens), Place::default()),
        None => Cow::Borrowed(text),
    }
}

/// `text`, which is Markdown, its links by name given the address the name stands for, as
/// [`for_view`] does it. Its pictures stay: for a view with a rule of its own for them.
///
/// ```
/// # use glint_ui::markdown::links_by_name;
/// let page = "See ![the plan][1] in [the docs][1].\n\n[1]: https://docs.example/plan";
/// assert!(links_by_name(page).starts_with("See ![the plan][1] in [the docs](<https://docs.example/plan>)."));
/// ```
pub fn links_by_name(text: &str) -> Cow<'_, str> {
    if !may_give_names(text) {
        return Cow::Borrowed(text);
    }
    match parsed(text, true) {
        Some(blocks) => shown(text, 0, &blocks, None, Place::default()),
        None => Cow::Borrowed(text),
    }
}

/// What [`for_view`] makes of a text that grows at its end, as a reply does while it is written.
/// A block that is finished is not parsed again, so a word more costs about the same in a long
/// text as in a short one. (Only a text that gives names to addresses is parsed whole: a name can
/// be used before it is given.)
#[derive(Debug, Default)]
pub struct Growing {
    /// The finished blocks that were read, and what they became.
    read: String,
    shown: String,
}

impl Growing {
    /// `text`, all that there is of it by now, as [`for_view`] writes it.
    pub fn for_view<'a>(&mut self, text: &'a str, opens: Opens) -> Cow<'a, str> {
        if !text.starts_with(&self.read) {
            *self = Self::default();
        }
        let rest = &text[self.read.len()..];
        let blocks = may_change(rest).then(|| parsed(rest, true)).flatten();
        let blocks = blocks.unwrap_or_default();
        let names = !definitions(&blocks).is_empty();
        if names && !self.read.is_empty() {
            *self = Self::default();
            return for_view(text, opens);
        }
        let (count, end) = if names {
            (0, 0)
        } else {
            finished(rest, &blocks)
        };
        let (done, last) = blocks.split_at(count);
        let read = &rest[..end];
        self.read.push_str(read);
        self.shown
            .push_str(&shown(read, 0, done, Some(opens), Place::default()));
        let last = shown(rest, end, last, Some(opens), Place::default());
        if self.read.is_empty() {
            last
        } else {
            Cow::Owned(format!("{}{last}", self.shown))
        }
    }
}

/// How many of `blocks`, the blocks of `text`, stay what they are whatever follows, and where the
/// next one starts: the last that has a blank line before it. One without could be read otherwise
/// when it stands alone.
fn finished(text: &str, blocks: &[Node]) -> (usize, usize) {
    let last = blocks.iter().enumerate().rev().find_map(|(at, block)| {
        let before = text.get(..range_of(block)?.start)?;
        let (before, after) = text.split_at(before.rfind(['\n', '\r'])? + 1);
        let blank = before.lines().next_back()?.trim().is_empty();
        // At the start of a text this one is a mark of its encoding, and is not read.
        (blank && !after.starts_with('\u{feff}')).then_some((at, before.len()))
    });
    last.unwrap_or_default()
}

/// `text` from `from` on, where `blocks` are, with its pictures and links as [`for_view`] writes
/// them. With no `opens` the pictures stay. `place` is where the text itself is.
fn shown<'a>(
    text: &'a str,
    from: usize,
    blocks: &[Node],
    opens: Option<Opens>,
    place: Place,
) -> Cow<'a, str> {
    let mut shown = Shown {
        text,
        opens,
        out: String::new(),
        copied: from,
    };
    shown.write(blocks, place);
    if shown.copied == from {
        return Cow::Borrowed(&text[from..]);
    }
    shown.out.push_str(&text[shown.copied..]);
    Cow::Owned(shown.out)
}

/// Where a node of the text is.
#[derive(Clone, Copy, Default)]
struct Place {
    /// Among the words of a link.
    in_link: bool,
    /// In a block with the tag of a link in it. The kit takes more for a link than `in_link` does:
    /// a tag `<a-b>`, or one whose `</a>` is on the other side of a dollar sign.
    by_link: bool,
    /// In a line of text, and not a block of its own.
    in_line: bool,
    /// Right after words, and right before them, whatever marks are around those.
    after_words: bool,
    before_words: bool,
}

/// What is next in a text being gone through.
enum Step<'a> {
    /// A node, with what is in it.
    Node(&'a Node, Place),
    /// The end of a link by name, from its words on, and the address the name stands for.
    Name(Range<usize>, &'a str),
}

/// A text being written again with its pictures as links.
struct Shown<'a> {
    text: &'a str,
    opens: Option<Opens>,
    out: String,
    /// How much of `text` is in `out`, as it was or replaced.
    copied: usize,
}

impl Shown<'_> {
    /// Goes through `blocks` and all in them in the order of the text. On a stack of its own: a text
    /// can nest deeper than the thread's stack goes.
    fn write(&mut self, blocks: &[Node], place: Place) {
        let definitions = definitions(blocks);
        let blocks = blocks.iter().rev();
        let mut steps: Vec<_> = blocks.map(|block| Step::Node(block, place)).collect();
        while let Some(step) = steps.pop() {
            let (node, mut place) = match step {
                Step::Node(node, place) => (node, place),
                Step::Name(at, address) => {
                    // A name over two lines leaves its line break: the preview counts lines.
                    let end = match self.text[at.clone()].matches('\n').count() {
                        0 => ")",
                        1 => "\n)",
                        _ => continue,
                    };
                    if self.copy_up_to(&at) {
                        let address = escaped_address(address, "&");
                        self.out.push_str(&format!("](<{address}>{end}"));
                    }
                    continue;
                }
            };
            match node {
                Node::Image(picture) => self.picture(node, &picture.alt, &picture.url, place),
                Node::ImageReference(picture) => {
                    if let Some(address) = definitions.get(picture.identifier.as_str()) {
                        self.picture(node, &picture.alt, address, place);
                    }
                }
                Node::Html(html) => self.html(node, &html.value, place),
                Node::InlineMath(_) => self.prose(node, place),
                Node::Link(_) => place.in_link = true,
                Node::LinkReference(link) => {
                    place.in_link = true;
                    let address = definitions.get(link.identifier.as_str()).copied();
                    if let (Some(at), Some(address)) = (range_of(node), address) {
                        let words = link.children.last().and_then(range_of);
                        let end = words.map_or(at.start + 1, |words| words.end);
                        steps.push(Step::Name(end..at.end, address));
                    }
                }
                Node::Paragraph(_) | Node::Heading(_) | Node::TableCell(_) => {
                    let line = range_of(node).and_then(|at| self.text.get(at));
                    place.by_link |= line.is_some_and(has_link_tag);
                    place.in_line = true;
                }
                _ => {}
            }
            let children = node.children().map_or(&[][..], Vec::as_slice);
            let in_tags = if place.in_line {
                between_link_tags(children)
            } else {
                Vec::new()
            };
            // The first and the last of a link's words are next to what the link is next to.
            let is_link = matches!(node, Node::Link(_) | Node::LinkReference(_));
            let first = steps.len();
            for (at, child) in children.iter().enumerate() {
                let before = at.checked_sub(1).map(|at| &children[at]);
                let after = children.get(at + 1);
                let place = Place {
                    in_link: place.in_link || in_tags.get(at).copied().unwrap_or_default(),
                    after_words: before.map_or(is_link && place.after_words, ends_in_words),
                    before_words: after.map_or(is_link && place.before_words, starts_with_words),
                    ..place
                };
                steps.push(Step::Node(child, place));
            }
            steps[first..].reverse();
        }
    }

    /// The picture `node` in Markdown.
    fn picture(&mut self, node: &Node, description: &str, address: &str, place: Place) {
        let Some(at) = range_of(node) else {
            return;
        };
        let Some(is_link) = self.becomes_link(address, place) else {
            return;
        };
        let words = escaped(&words(description, address), "");
        let link = if is_link {
            format!("[{words}](<{}>)", escaped_address(address, "&"))
        } else {
            words
        };
        self.put(at, &link, place);
    }

    /// What `node` has between two dollar signs. No view of these draws formulas, and the kit
    /// then reads that as a text of its own.
    fn prose(&mut self, node: &Node, place: Place) {
        let Some((at, text)) = range_of(node).and_then(|at| Some((at.clone(), self.text.get(at)?)))
        else {
            return;
        };
        if !may_name_pictures(text) {
            return;
        }
        let Some(blocks) = parsed(text, false) else {
            return;
        };
        let place = Place {
            in_link: place.in_link,
            by_link: place.by_link,
            ..Place::default()
        };
        if matches!(blocks[..], [Node::Paragraph(_)])
            && let Cow::Owned(prose) = shown(text, 0, &blocks, self.opens, place)
            && self.copy_up_to(&at)
        {
            self.out.push_str(&prose);
        }
    }

    /// The pictures in `node`, whose HTML is `value`: one tag in a line of text, a whole block
    /// otherwise.
    fn html(&mut self, node: &Node, value: &str, mut place: Place) {
        let Some((at, html)) = range_of(node).and_then(|at| Some((at.clone(), self.text.get(at)?)))
        else {
            return;
        };
        let html = without_marks(html, value);
        place.by_link |= has_link_tag(&html);
        let mut from = 0;
        while let Some(tag) = next_tag(&html, from) {
            from = tag.at.end;
            match tag.name.to_ascii_lowercase().as_str() {
                "a" => place.in_link = tag.opens_link(),
                "/a" => place.in_link = false,
                name if PICTURE_TAGS.contains(&name) => {
                    let address = tag.attribute("src").unwrap_or_default().trim();
                    let Some(is_link) = self.becomes_link(address, place) else {
                        continue;
                    };
                    let words = words(tag.attribute("alt").unwrap_or_default(), address);
                    // Entities (`&amp;`) stay: Markdown reads them as HTML does.
                    let link = match (place.in_line, is_link) {
                        (true, false) => escaped(&words, "&#;"),
                        (true, true) => format!(
                            "[{}](<{}>)",
                            escaped(&words, "&#;"),
                            escaped_address(address, "")
                        ),
                        (false, false) => in_html(&words),
                        (false, true) => {
                            let link =
                                format!("<a href=\"{}\">{}</a>", in_html(address), in_html(&words));
                            // A tag alone on its line starts a block of HTML; one with words
                            // after it does not, and what follows would be read as Markdown.
                            if html[..tag.at.start].trim().is_empty() {
                                format!("<p>{link}</p>")
                            } else {
                                link
                            }
                        }
                    };
                    let at = at.start + tag.at.start..at.start + tag.at.end;
                    self.put(at, &link, place);
                }
                _ => {}
            }
        }
    }

    /// Whether the picture at `address` becomes a link of its own, or only words, as one among a
    /// link's words does. `None` when it stays: when it is in the text itself, or a click could not
    /// open it. No picture stays where the kit may see a link around it: a view shows where words
    /// go, and not where a picture does.
    fn becomes_link(&self, address: &str, place: Place) -> Option<bool> {
        let opens = self.opens?;
        let is_link = !place.in_link && !is_written_in(address) && opens.opens(address);
        (is_link || place.in_link || place.by_link).then_some(is_link)
    }

    /// Puts `words`, which the picture at `at` became, in its place. They stand apart from the
    /// words next to them, as the picture did; right after a `!`, a `]` or an address Markdown
    /// would even read a link as something else.
    fn put(&mut self, at: Range<usize>, words: &str, place: Place) {
        if !self.copy_up_to(&at) {
            return;
        }
        let start = if place.in_link {
            link_start(&self.out)
        } else {
            self.out.len()
        };
        let before = &self.out[..start];
        if place.after_words || before.ends_with(ends_words) || before.ends_with("</a>") {
            self.out.insert(start, ' ');
        }
        self.out.push_str(words);
        if place.before_words || self.text[at.end..].starts_with(char::is_alphanumeric) {
            self.out.push(' ');
        }
    }

    /// Copies the text up to `at` and passes over what is there. Says no, and does nothing, when
    /// `at` is no place in the text after all that was copied.
    fn copy_up_to(&mut self, at: &Range<usize>) -> bool {
        let before = self.text.get(self.copied..at.start);
        let (Some(before), Some(_)) = (before, self.text.get(at.clone())) else {
            return false;
        };
        self.out.push_str(before);
        self.copied = at.end;
        true
    }
}

/// Whether `node`, in a line of text, starts with words, inside its marks. (Not with a picture: one
/// that becomes words sees to what is before it.)
fn starts_with_words(node: &Node) -> bool {
    match innermost(node, <[Node]>::first) {
        Node::Text(text) => text.value.starts_with(char::is_alphanumeric),
        Node::InlineCode(_) => true,
        _ => false,
    }
}

/// Whether `node`, in a line of text, ends in words, or in a picture, inside its marks.
fn ends_in_words(node: &Node) -> bool {
    match innermost(node, <[Node]>::last) {
        Node::Text(text) => text.value.ends_with(ends_words),
        Node::InlineCode(_) | Node::Image(_) | Node::ImageReference(_) => true,
        _ => false,
    }
}

/// The node that `pick` finds in `node`, in what it finds there, and so on.
fn innermost(mut node: &Node, pick: fn(&[Node]) -> Option<&Node>) -> &Node {
    while let Some(inner) = node.children().and_then(|children| pick(children)) {
        node = inner;
    }
    node
}

/// Whether words end in `c`, so that others right after it need a space.
fn ends_words(c: char) -> bool {
    c.is_alphanumeric() || "!?.,:;)]/…".contains(c)
}

/// Where the link starts that `out` has just opened, or its end when it has opened none.
fn link_start(out: &str) -> usize {
    if let Some(before) = out.strip_suffix('[') {
        return before.len();
    }
    let tag = out.rfind('<').filter(|_| out.ends_with('>'));
    tag.filter(|&at| tag_name(&out[at..]).eq_ignore_ascii_case("a"))
        .unwrap_or(out.len())
}

/// Whether `text` has a tag that the kit could take for a link's. It reads letters and numbers as
/// the name, so `<a-b>` is one, and `<abbr>` is not.
fn has_link_tag(text: &str) -> bool {
    text.match_indices('<').any(|(at, _)| {
        let name = text[at + 1..].split(|c: char| !c.is_ascii_alphanumeric());
        name.into_iter()
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("a"))
    })
}

/// Which of `line`, the nodes in a line of text, are between an `<a href>` and the `</a>` that
/// ends it.
fn between_link_tags(line: &[Node]) -> Vec<bool> {
    let mut between = Vec::new();
    let mut open = Vec::new();
    for (at, node) in line.iter().enumerate() {
        let Node::Html(html) = node else {
            continue;
        };
        let written = html.value.trim();
        let Some(tag) = next_tag(written, 0) else {
            continue;
        };
        match tag.name.to_ascii_lowercase().as_str() {
            "a" if !written.ends_with("/>") => open.push((at, tag.opens_link())),
            "/a" => {
                if let Some((start, true)) = open.pop() {
                    between.resize(line.len(), false);
                    between[start..at].fill(true);
                }
            }
            _ => {}
        }
    }
    between
}

/// `html` with spaces for the marks of the quote or the list it is in, at the start of its lines:
/// a quote's `>` would end a tag. `value` is the same HTML as the parser gives it, without them.
fn without_marks<'a>(html: &'a str, value: &str) -> Cow<'a, str> {
    if html == value {
        return Cow::Borrowed(html);
    }
    let mut out = String::with_capacity(html.len());
    let mut values = value.split_inclusive('\n');
    for line in html.split_inclusive('\n') {
        let read = values.next().unwrap_or(line);
        let marks = line.strip_suffix(read).map_or(0, str::len);
        out.extend(std::iter::repeat_n(' ', marks));
        out.push_str(&line[marks..]);
    }
    Cow::Owned(out)
}

/// The address behind each name that `[name]: address` gives one; the first counts.
fn definitions(blocks: &[Node]) -> HashMap<&str, &str> {
    let mut definitions = HashMap::new();
    let mut nodes: Vec<_> = blocks.iter().rev().collect();
    while let Some(node) = nodes.pop() {
        if let Node::Definition(definition) = node {
            definitions
                .entry(definition.identifier.as_str())
                .or_insert(definition.url.as_str());
        }
        nodes.extend(node.children().into_iter().flatten().rev());
    }
    definitions
}

fn range_of(node: &Node) -> Option<Range<usize>> {
    let position = node.position()?;
    Some(position.start.offset..position.end.offset)
}

/// What the link of a picture says: its description on one line, or the end of its address.
fn words(description: &str, address: &str) -> String {
    let description = description.split_whitespace().collect::<Vec<_>>().join(" ");
    if description.is_empty() {
        last_part(address).to_string()
    } else {
        description
    }
}

/// The end of `address`: a file's name, else the host. Of a picture in the text itself, its kind.
fn last_part(address: &str) -> &str {
    if is_written_in(address) {
        let kind = address.split([':', ';', ',']).nth(1);
        return kind.filter(|kind| !kind.is_empty()).unwrap_or("data:");
    }
    // The query and the fragment are left out. In HTML, `&#` starts a character, not a fragment.
    let query = address
        .match_indices(['?', '#'])
        .find(|&(at, mark)| mark == "?" || !address[..at].ends_with('&'));
    query
        .map_or(address, |(at, _)| &address[..at])
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(address)
}

/// `words` as Markdown that shows them as they are, whatever is around: every character that
/// could mean something is escaped, but those in `left`.
fn escaped(words: &str, left: &str) -> String {
    let mut out = String::with_capacity(words.len() + 8);
    for c in words.chars() {
        if c.is_ascii_punctuation() && !left.contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `address` for the angle brackets of a Markdown link, the characters in `also` escaped too. A
/// `|` would end a table's cell, and a line break the link; a browser passes over that one.
fn escaped_address(address: &str, also: &str) -> String {
    let mut out = String::with_capacity(address.len() + 2);
    for c in address.chars().filter(|c| !c.is_control()) {
        if matches!(c, '\\' | '<' | '>' | '|') || also.contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A value of an HTML attribute, its entities as they were, for a place in HTML.
fn in_html(value: &str) -> String {
    value
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A tag of HTML, read as a browser reads it.
struct Tag<'a> {
    at: Range<usize>,
    /// A closing one's has its slash (`/a`).
    name: &'a str,
    /// The names and the values as they are written, entities and all.
    attributes: Vec<(&'a str, &'a str)>,
}

impl<'a> Tag<'a> {
    /// The tag at `start` of `html`. `None` when nothing ends it.
    fn read(html: &'a str, start: usize) -> Option<Self> {
        let name = tag_name(&html[start..]);
        let mut rest = &html[start + 1 + name.len()..];
        let mut attributes = Vec::new();
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
            if let Some(after) = rest.strip_prefix('>') {
                return Some(Self {
                    at: start..html.len() - after.len(),
                    name,
                    attributes,
                });
            }
            // A name takes in all up to the next of these, a quote or a `<` too, and its first
            // character whatever it is.
            let ends_name = |c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>' | '=');
            let first = rest.chars().next()?.len_utf8();
            let (key, after) = rest.split_at(first + rest[first..].find(ends_name)?);
            rest = after.trim_ascii_start();
            let mut value = "";
            if let Some(after) = rest.strip_prefix('=') {
                let after = after.trim_ascii_start();
                (value, rest) = match after.chars().next()? {
                    quote @ ('"' | '\'') => after[1..].split_once(quote)?,
                    _ => {
                        let ends = |c: char| c.is_ascii_whitespace() || c == '>';
                        after.split_at(after.find(ends)?)
                    }
                };
            }
            attributes.push((key, value));
        }
    }

    /// The value of the attribute `name`: the first counts.
    fn attribute(&self, name: &str) -> Option<&'a str> {
        let mut attributes = self.attributes.iter();
        let found = attributes.find(|(key, _)| key.eq_ignore_ascii_case(name));
        found.map(|&(_, value)| value)
    }

    /// Whether this tag, an `<a>`, goes anywhere.
    fn opens_link(&self) -> bool {
        self.attribute("href").is_some_and(|to| !to.is_empty())
    }
}

/// The next tag of `html`, from `from` on. Comments are passed over, and so is a `<` that starts
/// no tag.
fn next_tag(html: &str, mut from: usize) -> Option<Tag<'_>> {
    loop {
        let start = from + html[from..].find('<')?;
        let rest = &html[start..];
        from = if let Some(comment) = rest.strip_prefix("<!--") {
            html.len() - comment.len() + comment_end(comment)?
        } else if !tag_name(rest).is_empty() {
            return Tag::read(html, start);
        } else if ["<!", "<?", "</"].iter().any(|mark| rest.starts_with(mark)) {
            // A comment too, to a browser.
            start + rest.find('>')? + 1
        } else {
            start + 1
        };
    }
}

/// Where the comment ends whose text, after its `<!--`, `comment` starts with.
fn comment_end(comment: &str) -> Option<usize> {
    let empty = [">", "->"].iter().find(|end| comment.starts_with(**end));
    if let Some(end) = empty {
        return Some(end.len());
    }
    let ends = ["-->", "--!>"].iter();
    ends.filter_map(|end| Some(comment.find(end)? + end.len()))
        .min()
}

/// The name of the tag `tag` starts with, a closing one's with its slash (`/a`). Empty when it
/// starts with none.
fn tag_name(tag: &str) -> &str {
    let name = tag.strip_prefix('<').unwrap_or_default();
    let slash = usize::from(name.starts_with('/'));
    if !name[slash..].starts_with(|c: char| c.is_ascii_alphabetic()) {
        return "";
    }
    let end = name[slash..]
        .find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
        .map_or(name.len(), |at| slash + at);
    &name[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of a long address a tooltip shows the beginning, and the host whole: that is what says who
    /// gets the click.
    #[test]
    fn an_address_is_shown_with_its_host_whole() {
        let many = "a".repeat(400);
        #[rustfmt::skip]
        let cases = [
            ("https://other.example/docs".into(), "https://other.example/docs".into()),
            ("https://other.example".into(), "https://other.example".into()),
            (format!("https://pictures.example/{many}"), format!("https://pictures.example/{}…", &many[..175])),
            // A name in front of the host can look like one.
            (format!("https://bank.example:{many}@other.example/docs"), "https://…other.example/docs".into()),
            ("HTTP:/bank.example@other.example?docs".into(), "HTTP://…other.example?docs".into()),
            ("ssh://git@other.example/app".into(), "ssh://…other.example/app".into()),
            // A browser takes any number of slashes, and reads `\` as `/`: the host ends there.
            (format!("https:{}other.example/docs", "/".repeat(400)), "https://other.example/docs".into()),
            ("https://other.example\\@bank.example/docs".into(), "https://other.example\\@bank.example/docs".into()),
            // The end of a host says whose it is.
            (format!("https://bank.example.{many}.example/docs"), format!("https://…{}.example…", &many[..192])),
            // No host at all.
            (format!("out/plan.md?{many}"), format!("out/plan.md?{}…", &many[..188])),
            (format!("mailto:help@bank.example?body={many}https://other.example"),
             format!("mailto:help@bank.example?body={}…", &many[..170])),
        ];
        for (address, shown) in cases {
            let shown: String = shown;
            assert_eq!(shown_address(&address), shown, "{address}");
        }
    }
}
