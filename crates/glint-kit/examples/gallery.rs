//! The gallery of the kit: a window with every component, alive, to look at and to try.
//!
//!   cargo run -p glint-kit --example gallery
//!
//! With a folder it writes pictures instead, each case of `shadcn/nova.json` dark and light: the
//! original at the left, the kit at the right.
//!
//!   cargo run -p glint-kit --example gallery -- .glint/shots/kit [case]
//!
//! The original's pictures are taken by `shadcn/measure.cjs`, and git does not keep them: without
//! them the kit's stand alone. No window is shown then (macOS and Linux).

#[expect(dead_code, reason = "the test reads the boxes")]
#[path = "../tests/cases.rs"]
mod cases;

use std::borrow::Cow;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cases::Ink;
use glint_kit::Icon;
use glint_kit::accordion::{Accordion, AccordionContent, AccordionItem, AccordionTrigger};
use glint_kit::alert::{Alert, AlertDescription, AlertTitle, AlertVariant};
use glint_kit::alert_dialog::{
    AlertDialog, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader,
    AlertDialogTitle, alert_dialog_action, alert_dialog_cancel,
};
use glint_kit::aspect_ratio::AspectRatio;
use glint_kit::attachment::{
    Attachment, AttachmentActions, AttachmentContent, AttachmentDescription, AttachmentGroup,
    AttachmentMedia, AttachmentTitle, attachment_action,
};
use glint_kit::avatar::{Avatar, AvatarBadge, AvatarFallback, AvatarGroup, AvatarGroupCount};
use glint_kit::badge::{Badge, BadgeVariant};
use glint_kit::bubble::{Bubble, BubbleAlign, BubbleContent, BubbleGroup, BubbleVariant};
use glint_kit::button::{Button, ButtonSize, ButtonVariant};
use glint_kit::button_group::ButtonGroup;
use glint_kit::calendar::{Calendar, CalendarCaption, CalendarMode, CalendarSelection};
use glint_kit::card::{Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle};
use glint_kit::carousel::{
    Carousel, CarouselContent, CarouselItem, CarouselNext, CarouselPrevious,
};
use glint_kit::chart::{
    Area, Bar, CartesianChart, CartesianGrid, ChartAxis, ChartColor, ChartConfig, ChartContainer,
    ChartCurve, ChartEntry, ChartLegend, ChartRow, ChartTooltip, ChartTooltipContent, ChartWords,
    Pie, PieChart, PolarAngleAxis, PolarGrid, Radar, RadarChart, RadialBar, RadialBarChart,
};
use glint_kit::checkbox::Checkbox;
use glint_kit::code_block::{
    CodeBlock, CodeBlockActions, CodeBlockContent, CodeBlockCopyButton, CodeBlockHeader,
    CodeBlockTitle,
};
use glint_kit::combobox::{Combobox, ComboboxOption};
use glint_kit::command::{
    Command, CommandGroup, CommandInput, CommandItem, CommandList, CommandSeparator,
};
use glint_kit::context_menu::ContextMenuExt as _;
use glint_kit::dialog::{
    Dialog, DialogContent, DialogDescription, DialogFooter, DialogHandle, DialogHeader, DialogTitle,
};
use glint_kit::drawer::{
    Drawer, DrawerClose, DrawerContent, DrawerDescription, DrawerDirection, DrawerFooter,
    DrawerHeader, DrawerTitle, DrawerTrigger,
};
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle};
use glint_kit::field::{Field, FieldDescription, FieldError, FieldGroup, FieldLabel};
use glint_kit::hover_card::{HoverCard, HoverCardContent};
use glint_kit::input::Input;
use glint_kit::input_otp::{InputOtp, InputOtpGroup, InputOtpSeparator, InputOtpSlot};
use glint_kit::item::{
    Item, ItemActions, ItemContent, ItemDescription, ItemGroup, ItemMedia, ItemTitle, ItemVariant,
};
use glint_kit::kbd::{Kbd, KbdGroup};
use glint_kit::link::Link;
use glint_kit::menu::{PopupMenu, PopupMenuItem};
use glint_kit::menubar::{Menubar, MenubarMenu};
use glint_kit::native_select::{NativeSelect, NativeSelectOption};
use glint_kit::navigation_menu::{
    NavigationMenu, NavigationMenuContent, NavigationMenuItem, NavigationMenuLink,
    NavigationMenuList, NavigationMenuTrigger,
};
use glint_kit::pagination::{
    Pagination, PaginationContent, PaginationEllipsis, PaginationItem, PaginationLink,
    PaginationNext, PaginationPrevious,
};
use glint_kit::popover::{
    Popover, PopoverContent, PopoverDescription, PopoverHeader, PopoverTitle,
};
use glint_kit::progress::{Progress, ProgressLabel};
use glint_kit::questionnaire::{
    Questionnaire, QuestionnaireActions, QuestionnaireChoice, QuestionnaireChoiceDefinition,
    QuestionnaireChoices, QuestionnaireItem, QuestionnaireItemDefinition, QuestionnaireProgress,
    QuestionnaireShortcutMode, QuestionnaireState, QuestionnaireTitle, questionnaire_next,
    questionnaire_previous, questionnaire_submit,
};
use glint_kit::radio_group::{RadioGroup, RadioGroupItem};
use glint_kit::resizable::{ResizableHandle, ResizablePanel, ResizablePanelGroup};
use glint_kit::select::{Select, SelectOption};
use glint_kit::separator::Separator;
use glint_kit::sheet::{
    Sheet, SheetClose, SheetContent, SheetDescription, SheetFooter, SheetHeader, SheetSide,
    SheetTitle, SheetTrigger,
};
use glint_kit::sidebar::{
    Sidebar, SidebarCollapsible, SidebarContent, SidebarFooter, SidebarGroup, SidebarGroupLabel,
    SidebarInset, SidebarMenu, SidebarMenuBadge, SidebarMenuButton, SidebarMenuItem,
    SidebarProvider, SidebarRail, SidebarTrigger,
};
use glint_kit::skeleton::Skeleton;
use glint_kit::slider::Slider;
use glint_kit::sonner;
use glint_kit::spinner::Spinner;
use glint_kit::switch::Switch;
use glint_kit::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use glint_kit::textarea::Textarea;
use glint_kit::toast::{TOAST_WIDTH, ToastOptions, ToastType, Toaster, toast_action};
use glint_kit::toggle::{Toggle, ToggleVariant};
use glint_kit::toggle_group::{ToggleGroup, ToggleGroupItem};
use glint_kit::tokens::{self, colors, rem};
use glint_kit::tooltip::{Tooltip as Says, TooltipTrigger as _};
use glint_kit::trace::{
    Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription,
    TraceIcon, TraceLine, TraceStatus, TraceTitle,
};
use glint_theme::{Theme, theme};
use gpui_kit::assets::IconName;
use gpui_kit::base::Placement;
use gpui_kit::base::input::{InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, Focusable as _,
    HeadlessAppContext, InteractiveElement as _, IntoElement, MouseMoveEvent, ParentElement as _,
    Pixels, PlatformInput, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, WindowBounds, WindowOptions, black, div, point, px, relative, size,
};
use image::RgbaImage;
use serde_json::Value;

/// What a picture shows around a case, as `measure.cjs` cuts the original's.
const AROUND: f32 = 24.;

/// How much there is around a case, and how much of that is the case's own margin. The buttons of a
/// carousel stand beside it.
fn around(name: &str) -> (f32, f32) {
    if name.starts_with("carousel") {
        (AROUND + 42., 60.)
    } else {
        (AROUND, 0.)
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1);
    match arguments.next() {
        Some(folder) => write_pictures(Path::new(&folder), arguments.next().as_deref()),
        None => {
            open_window();
            Ok(())
        }
    }
}

fn kit() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn init(cx: &mut App) -> Result<(), Box<dyn Error>> {
    gpui_kit::init(cx);
    cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/JetBrainsMono-Medium.ttf").as_slice()),
    ])?;
    glint_theme::init(cx);
    glint_kit::init(cx);
    Ok(())
}

/// What shadcn's `body` is: its ground, its text, and a rem of 14 px.
fn page(window: &mut Window, cx: &App) -> Div {
    window.set_rem_size(rem(1.));
    // The original's page is `text-sm` on a page of the web: 14 px in lines of 21.
    let (text, line) = (px(14.), px(21.));
    div()
        .size_full()
        .bg(colors(cx).background)
        .font_family(theme(cx).font.ui_family.clone())
        .text_size(text)
        .line_height(line)
        .text_color(colors(cx).foreground)
}

// ------------------------------------------------------------- pictures ----

/// A case, drawn in a window of its size.
struct Case {
    name: String,
    /// Where the submenu stands, and how wide it is.
    submenu: Option<[f32; 3]>,
    /// The toasts of a stack, which is alive: it hangs down, where the original stands up.
    toaster: Option<Entity<Toaster>>,
}

impl Render for Case {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let submenu = self.submenu.map(|[x, y, width]| {
            div()
                .absolute()
                .left(px(AROUND + x))
                .top(px(AROUND + y))
                .child(cases::submenu(px(width), Ink::Shown))
        });
        let (around, margin) = around(&self.name);
        page(window, cx)
            // The original's page is under shadcn's overlay, and the kit's here under the same:
            // the pictures are of what lies on it.
            .when(
                ["dialog", "sheet", "drawer"]
                    .iter()
                    .any(|name| self.name.contains(name)),
                |page| page.child(div().absolute().size_full().bg(black().opacity(0.1))),
            )
            .child(
                div()
                    .absolute()
                    .left(px(around - margin))
                    .top(px(around - margin))
                    .w(px(cases::ROOM.0))
                    .flex()
                    .flex_col()
                    .children(cases::draw(&self.name, Ink::Shown, cx)),
            )
            .children(submenu)
            .children(self.toaster.clone().map(|toaster| {
                div()
                    .absolute()
                    .left(px(AROUND) + TOAST_WIDTH)
                    .top(px(AROUND))
                    .child(toaster)
            }))
    }
}

/// The measured box of a part: left, top, width and height.
fn place(part: &Value) -> [f32; 4] {
    let mut place = [0.; 4];
    for (at, n) in place
        .iter_mut()
        .zip(part["box"].as_array().into_iter().flatten())
    {
        // A place in a picture of a few hundred pixels.
        #[allow(clippy::cast_possible_truncation)]
        let n = n.as_f64().map_or(0., |n| n as f32);
        *at = n;
    }
    place
}

fn write_pictures(folder: &Path, only: Option<&str>) -> Result<(), Box<dyn Error>> {
    std::fs::create_dir_all(folder)?;
    let nova = std::fs::read_to_string(kit().join("shadcn/nova.json"))?;
    let nova: Value = serde_json::from_str(&nova)?;
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(gpui_kit::assets::AllAssets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(init)?;
    let mut alone = 0;
    for (name, looks) in nova["cases"].as_object().into_iter().flatten() {
        if only.is_some_and(|only| !name.contains(only)) {
            continue;
        }
        for look in ["dark", "light"] {
            cx.update(|cx| {
                let mut theme = if look == "dark" {
                    Theme::dark()
                } else {
                    Theme::light()
                };
                theme.motion.animations = false;
                cx.set_reduce_motion(true);
                glint_theme::set_theme(theme, cx);
            });
            let kits = draw_case(&mut cx, name, &looks[look])?;
            let file = format!("{}-{look}.png", name.replace('/', "-"));
            let original = kit().join("shadcn/pictures").join(&file);
            let picture = if original.exists() {
                side_by_side(&image::open(original)?.to_rgba8(), &kits)
            } else {
                alone += 1;
                kits
            };
            picture.save(folder.join(file))?;
        }
    }
    if alone > 0 {
        eprintln!("{alone} pictures without the original: shadcn/measure.cjs takes them");
    }
    Ok(())
}

fn draw_case(
    cx: &mut HeadlessAppContext,
    name: &str,
    parts: &Value,
) -> Result<RgbaImage, Box<dyn Error>> {
    let mut room = [0_f32; 2];
    for (_, part) in parts
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, part)| *name != "trigger" && place(part)[2] > 0.)
    {
        let [x, y, width, height] = place(part);
        // What the original has over a stack is under the kit's.
        let y = if name.starts_with("toast/stack") {
            y.abs()
        } else {
            y
        };
        room = [room[0].max(x + width), room[1].max(y + height)];
    }
    let submenu = parts.get("sub-content").map(|part| {
        let [x, y, width, _] = place(part);
        [x, y, width]
    });
    let case = Case {
        name: name.to_owned(),
        submenu,
        toaster: name.starts_with("toast/stack").then(|| cx.update(stack)),
    };
    // What stands along the edges of a page is as wide as its window says, so it gets one as large as
    // the original's, and the picture is cut to it after.
    let on_page = ["sheet", "drawer", "sidebar", "calendar/two"]
        .iter()
        .any(|part| name.starts_with(part));
    let pages = if on_page { [800., 600.] } else { room };
    let (around, _) = around(name);
    let window = cx.open_window(
        size(
            px(pages[0].max(room[0]) + around * 2.),
            px(pages[1].max(room[1]) + around * 2.),
        ),
        |_, cx| cx.new(|_| case),
    )?;
    let window = window.into();
    let frame = |cx: &mut HeadlessAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.render_frame(cx);
        })
    };
    // The second frame has what the first one loaded.
    frame(cx)?;
    cx.run_until_parked();
    frame(cx)?;
    let over = if name.ends_with("hover") {
        // Of the days of a calendar the one that is measured.
        let day = parts
            .as_object()
            .and_then(|parts| parts.keys().find(|part| part.starts_with("calendar-day ")));
        Some(day.map_or("rest", String::as_str))
    } else {
        name.ends_with("stack-open").then_some("content")
    };
    let chart = cases::charts::pointer(name);
    let at = chart.or_else(|| {
        let [x, y, width, height] = place(&parts[over?]);
        Some([x + width / 2., y + height / 2.])
    });
    if let Some([x, y]) = at {
        cx.update_window(window, |_, window, cx| {
            let over = MouseMoveEvent {
                position: point(px(AROUND + x), px(AROUND + y)),
                ..Default::default()
            };
            window.dispatch_event(PlatformInput::MouseMove(over), cx);
        })?;
        frame(cx)?;
    }
    if name == "chart/area-keyboard" {
        for key in ["right", "right"] {
            cx.update_window(window, |_, window, cx| -> Result<(), Box<dyn Error>> {
                window.focus_next(cx);
                window.dispatch_keystroke(gpui_kit::Keystroke::parse(key)?, cx);
                Ok(())
            })??;
            frame(cx)?;
        }
    }
    if name.ends_with("focus") {
        // The ring is for the keyboard: a key comes first.
        cx.update_window(window, |_, window, cx| -> Result<(), Box<dyn Error>> {
            window.dispatch_keystroke(gpui_kit::Keystroke::parse("tab")?, cx);
            window.focus_next(cx);
            Ok(())
        })??;
        frame(cx)?;
    }
    let picture = cx.capture_screenshot(window)?;
    cx.update_window(window, |_, window, _| window.remove_window())?;
    if on_page {
        let whole = pages.map(|side| side + AROUND * 2.);
        // A share of a picture, which is as many times larger as its screen says.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let cut = |side: u32, of: usize| {
            (side as f32 * (room[of] + AROUND * 2.) / whole[of]).round() as u32
        };
        let (width, height) = (cut(picture.width(), 0), cut(picture.height(), 1));
        return Ok(image::imageops::crop_imm(&picture, 0, 0, width, height).to_image());
    }
    Ok(picture)
}

/// Three toasts, as the measured page has them.
fn stack(cx: &mut App) -> Entity<Toaster> {
    cx.new(|cx| {
        let mut toaster = Toaster::new(cx);
        for id in 1..=3 {
            let toast = ToastOptions::new("Words")
                .kind(ToastType::Info)
                .description("Words")
                .action(|_, _| toast_action("action").child("Words"));
            toaster.show(id, toast, cx);
        }
        toaster
    })
}

fn side_by_side(original: &RgbaImage, kits: &RgbaImage) -> RgbaImage {
    let gap = 16;
    let mut both = RgbaImage::from_pixel(
        original.width() + gap + kits.width(),
        original.height().max(kits.height()),
        image::Rgba([128, 128, 128, 255]),
    );
    image::imageops::replace(&mut both, original, 0, 0);
    image::imageops::replace(&mut both, kits, i64::from(original.width() + gap), 0);
    both
}

// --------------------------------------------------------------- window ----

/// Every component, alive.
struct Gallery {
    dark: bool,
    tab: usize,
    picked: usize,
    wraps: bool,
    said: SharedString,
    dialog: DialogHandle,
    question: DialogHandle,
    toaster: Entity<Toaster>,
    /// The other kind of toasts.
    sonner: Entity<Toaster>,
    /// Whether the checkbox, the switch and the toggle are on.
    on: bool,
    name: Entity<InputState>,
    words: Entity<TextareaState>,
    asks: Entity<QuestionnaireState>,
    /// How many toasts were shown.
    toasts: u64,
}

/// What the list of the `command` offers.
const FOUND: [(&str, &str); 4] = [
    ("Open File", "⌘O"),
    ("Save All", "⌥⌘S"),
    ("Go to Line", "⌃G"),
    ("Toggle Terminal", "⌃`"),
];

/// What the `code-block` shows.
const CODE: &str = "let glide = 1.0;\npaint(caret, glide);";
/// What the `questionnaire` asks: a name, the words and the answers.
const ASKED: [(&str, &str, [&str; 2]); 2] = [
    ("place", "Where should it go?", ["Here", "There"]),
    ("time", "When?", ["Now", "Later"]),
];

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            dark: true,
            tab: 0,
            picked: 0,
            wraps: true,
            said: "Nothing chosen yet".into(),
            dialog: DialogHandle::new(false),
            question: DialogHandle::new(false),
            toaster: cx.new(Toaster::new),
            sonner: cx.new(sonner::toaster),
            on: true,
            name: cx.new(|cx| InputState::new(window, cx).placeholder("A name")),
            words: cx.new(|cx| TextareaState::new(window, cx).placeholder("What it is for")),
            asks: cx.new(|cx| {
                let asks = ASKED.map(|(name, words, answers)| {
                    let answers =
                        answers.map(|words| QuestionnaireChoiceDefinition::new(words, words));
                    QuestionnaireItemDefinition::new(name, words).with_choices(answers)
                });
                QuestionnaireState::new(asks.into(), cx)
                    .expect("no two have one name")
                    .with_shortcuts(QuestionnaireShortcutMode::Numbers)
            }),
            toasts: 0,
        }
    }

    fn say(&mut self, said: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.said = said.into();
        cx.notify();
    }

    /// A button with a border.
    fn button(id: &'static str, label: &'static str) -> Button {
        Button::new(id).variant(ButtonVariant::Outline).child(label)
    }

    /// A menu with every kind of row.
    fn fill(
        menu: PopupMenu,
        gallery: &gpui_kit::Entity<Self>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let wraps = gallery.read(cx).wraps;
        let said = |what: &'static str| {
            let gallery = gallery.clone();
            move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                gallery.update(cx, |gallery, cx| gallery.say(what, cx));
            }
        };
        let toggle = {
            let gallery = gallery.clone();
            move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                gallery.update(cx, |gallery, cx| {
                    gallery.wraps = !gallery.wraps;
                    cx.notify();
                });
            }
        };
        let (left, right) = (said("Moved left"), said("Moved right"));
        menu.label("Edit")
            .item(
                PopupMenuItem::new("Copy")
                    .icon(IconName::Copy)
                    .shortcut("⌘C")
                    .on_click(said("Copied")),
            )
            .item(PopupMenuItem::new("Paste").shortcut("⌘V").disabled(true))
            .submenu("Move to", window, cx, move |menu, _, _| {
                menu.item(PopupMenuItem::new("Left").on_click(left))
                    .item(PopupMenuItem::new("Right").on_click(right))
            })
            .separator()
            .item(
                PopupMenuItem::new("Wrap Lines")
                    .checked(wraps)
                    .on_click(toggle),
            )
            .separator()
            .item(
                PopupMenuItem::new("Delete")
                    .icon(IconName::Trash)
                    .danger()
                    .on_click(said("Deleted")),
            )
    }

    fn section(title: &'static str, content: impl IntoElement, cx: &App) -> Div {
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(rem(0.5))
            .child(div().text_color(colors(cx).muted_foreground).child(title))
            .child(content)
    }

    fn menus(cx: &mut Context<Self>) -> AnyElement {
        let gallery = cx.entity();
        let at_pointer = gallery.clone();
        div()
            .flex()
            .gap(rem(1.))
            .child(
                Self::button("menu", "Open a menu")
                    .dropdown_menu(move |menu, window, cx| Self::fill(menu, &gallery, window, cx)),
            )
            .child(
                div()
                    .id("area")
                    .px(rem(2.))
                    .py(rem(1.))
                    .rounded(tokens::rounded_lg(cx))
                    .border_1()
                    .border_dashed()
                    .border_color(colors(cx).border)
                    .child("Right click here")
                    .context_menu(move |menu, window, cx| {
                        Self::fill(menu, &at_pointer, window, cx)
                    }),
            )
            .into_any_element()
    }

    fn command(&self, cx: &mut Context<Self>) -> AnyElement {
        let row = |ix: usize, cx: &mut Context<Self>| {
            let (name, key) = FOUND[ix];
            CommandItem::new(ix)
                .selected(self.picked == ix)
                .child(name)
                .shortcut(key)
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if *over {
                        this.picked = ix;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.say(name, cx)))
        };
        let (first, second) = ([row(0, cx), row(1, cx)], [row(2, cx), row(3, cx)]);
        let hint = div()
            .text_color(colors(cx).muted_foreground)
            .child("Type a command…");
        Command::new()
            .w(rem(24.))
            .h_auto()
            .border_1()
            .border_color(colors(cx).border)
            .child(CommandInput::new().child(hint))
            .child(
                CommandList::new("found")
                    .child(CommandGroup::new().heading("Files").children(first))
                    .child(CommandSeparator::new())
                    .child(CommandGroup::new().heading("Go to").children(second)),
            )
            .into_any_element()
    }

    fn tabs(&self, variant: TabsVariant, id: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let names = ["Files", "Actions", "Text"];
        let tabs = names.iter().enumerate().map(|(ix, name)| {
            TabsTrigger::new((id, ix))
                .active(self.tab == ix)
                .child(*name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = ix;
                    cx.notify();
                }))
        });
        Tabs::new()
            .child(
                TabsList::new(id)
                    .variant(variant)
                    .children(tabs)
                    .child(TabsTrigger::new("dimmed").disabled(true).child("Dimmed")),
            )
            .child(TabsContent::new().child(format!("The page “{}”", names[self.tab])))
            .into_any_element()
    }
}

/// What opens when it is pressed or pointed at.
impl Gallery {
    fn buttons() -> AnyElement {
        let variants = [
            ("Default", ButtonVariant::Default),
            ("Outline", ButtonVariant::Outline),
            ("Secondary", ButtonVariant::Secondary),
            ("Ghost", ButtonVariant::Ghost),
            ("Destructive", ButtonVariant::Destructive),
            ("Link", ButtonVariant::Link),
        ];
        div()
            .flex()
            .gap(rem(0.5))
            .children(
                variants.map(|(name, variant)| Button::new(name).variant(variant).child(name)),
            )
            .into_any_element()
    }

    fn dialogs(&self, cx: &mut Context<Self>) -> AnyElement {
        let opens = |handle: &DialogHandle| {
            let handle = handle.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                handle.open(window, cx);
            }
        };
        let closes = |handle: &DialogHandle| {
            let handle = handle.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                handle.close(window, cx);
            }
        };
        let content = DialogContent::new()
            .child(
                DialogHeader::new()
                    .child(DialogTitle::new().child("Rename Tab"))
                    .child(DialogDescription::new().child("The name shows in the tab.")),
            )
            .child(
                DialogFooter::new()
                    .child(Self::button("rename-no", "Cancel").on_click(closes(&self.dialog)))
                    .child(
                        Button::new("rename")
                            .child("Rename")
                            .on_click(closes(&self.dialog)),
                    ),
            );
        let question = AlertDialogContent::new()
            .child(
                AlertDialogHeader::new()
                    .child(AlertDialogTitle::new().child("Delete “notes.md”?"))
                    .child(AlertDialogDescription::new().child("It goes to the trash.")),
            )
            .child(
                AlertDialogFooter::new()
                    .child(
                        alert_dialog_cancel("keep")
                            .child("Cancel")
                            .on_click(closes(&self.question)),
                    )
                    .child(
                        alert_dialog_action("delete")
                            .variant(ButtonVariant::Destructive)
                            .child("Delete")
                            .on_click(closes(&self.question)),
                    ),
            );
        div()
            .flex()
            .gap(rem(0.5))
            .child(Self::button("dialog", "Open a dialog").on_click(opens(&self.dialog)))
            .child(Self::button("question", "Ask a question").on_click(opens(&self.question)))
            .child(Dialog::new(cx).handle(self.dialog.clone()).content(content))
            .child(
                AlertDialog::new(cx)
                    .handle(self.question.clone())
                    .content(question),
            )
            .into_any_element()
    }

    fn toasts(cx: &mut Context<Self>) -> AnyElement {
        let kinds = [
            ("Plain", None),
            ("Success", Some(ToastType::Success)),
            ("Info", Some(ToastType::Info)),
            ("Warning", Some(ToastType::Warning)),
            ("Error", Some(ToastType::Error)),
            ("Loading", Some(ToastType::Loading)),
        ];
        let shows = |(name, kind): (&'static str, Option<ToastType>)| {
            Self::button(name, name).on_click(cx.listener(move |this, _, _, cx| {
                this.toasts += 1;
                let mut toast = ToastOptions::new(format!("{name}, number {}", this.toasts))
                    .description("It closes by itself in five seconds.")
                    .action(|_, _| toast_action("undo").child("Undo"));
                if let Some(kind) = kind {
                    toast = toast.kind(kind);
                }
                let id = this.toasts;
                this.toaster
                    .update(cx, |toaster, cx| toaster.show(id, toast, cx));
            }))
        };
        div()
            .flex()
            .gap(rem(0.5))
            .children(kinds.map(shows))
            .into_any_element()
    }

    fn pointed_at() -> AnyElement {
        let sides = [
            ("Top", Placement::Top),
            ("Bottom", Placement::Bottom),
            ("Left", Placement::Left),
            ("Right", Placement::Right),
        ];
        let popover = Popover::new("popover")
            .trigger(Self::button("popover-trigger", "Popover"))
            .content(|_, _, _| {
                PopoverContent::new().child(
                    PopoverHeader::new()
                        .child(PopoverTitle::new().child("Limits"))
                        .child(PopoverDescription::new().child("What is left this week.")),
                )
            });
        let card = HoverCard::new("hover-card")
            .trigger(
                Button::new("hover-card-trigger")
                    .variant(ButtonVariant::Link)
                    .child("Hover card"),
            )
            .content(|_, _| HoverCardContent::new().child("Shows while the pointer rests here."));
        div()
            .flex()
            .gap(rem(0.5))
            .children(sides.map(|(name, side)| {
                Self::button(name, name).tip(move |_, _| Says::new("What it does").side(side))
            }))
            .child(
                Button::new("icon")
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Icon)
                    .icon(IconName::Copy)
                    .accessibility_label("Copy")
                    .tip(|_, _| Says::new("Copy")),
            )
            .child(popover)
            .child(card)
            .into_any_element()
    }
}

/// What is ticked, and what only shows.
impl Gallery {
    fn fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let empty = self.name.read(cx).value().is_empty();
        let mut name = Field::new()
            .invalid(empty)
            .label(
                FieldLabel::new()
                    .names(&self.name.focus_handle(cx))
                    .child("Name"),
            )
            .child(
                Input::new(&self.name)
                    .prefix(Icon::new(IconName::Search))
                    .cleanable(true)
                    .invalid(empty),
            );
        if empty {
            name = name.error(FieldError::new().messages(["It needs a name."]));
        }
        let words = Field::new()
            .label(
                FieldLabel::new()
                    .names(&self.words.focus_handle(cx))
                    .child("Description"),
            )
            .child(Textarea::new(&self.words))
            .description(FieldDescription::new().child("One line or many."));
        let picked = Field::new().label(FieldLabel::new().child("Mode")).child(
            Select::new("mode")
                .accessibility_label("Mode")
                .heading("Modes")
                .options(["Files", "Actions", "Text"].map(SelectOption::new))
                .selected(self.tab)
                .on_change(cx.listener(|this, ix: &usize, _, cx| {
                    this.tab = *ix;
                    cx.notify();
                })),
        );
        FieldGroup::new()
            .w(rem(20.))
            .child(name)
            .child(words)
            .child(picked)
            .into_any_element()
    }

    /// What a chat is made of.
    fn chat(&self, cx: &App) -> AnyElement {
        let line = |icon: IconName, words: &'static str| {
            TraceLine::new()
                .icon(TraceIcon::new(icon))
                .title(TraceTitle::text(words))
        };
        let steps = Trace::new()
            .child(
                TraceCollapsible::new("steps")
                    .default_open(true)
                    .trigger(
                        TraceCollapsibleTrigger::new().line(
                            line(IconName::Layers, "Read two files")
                                .description(TraceDescription::new().child("2 steps")),
                        ),
                    )
                    .content(
                        TraceCollapsibleContent::new()
                            .child(line(IconName::File, "Read caret.rs"))
                            .child(line(IconName::File, "Read element.rs")),
                    ),
            )
            .child(
                line(IconName::SquareTerminal, "Running the tests").status(TraceStatus::Running),
            );
        let code = CodeBlock::new("code")
            .header(
                CodeBlockHeader::new()
                    .title(CodeBlockTitle::new().child("rust"))
                    .actions(
                        CodeBlockActions::new().button(CodeBlockCopyButton::new("copy", CODE)),
                    ),
            )
            .content(CodeBlockContent::new().text(CODE));
        let files = ["caret.rs", "element.rs", "a long name of a file.rs"].map(|name| {
            Attachment::new(name)
                .media(AttachmentMedia::new().icon(IconName::File))
                .content(
                    AttachmentContent::new()
                        .title(AttachmentTitle::text(name))
                        .description(AttachmentDescription::new().child("Rust")),
                )
                .actions(
                    AttachmentActions::new()
                        .child(attachment_action(format!("remove {name}")).icon(IconName::X)),
                )
        });
        let asks = &self.asks;
        let (at, of) = (asks.read(cx).current_ix().unwrap_or_default(), ASKED.len());
        let (name, words, answers) = ASKED[at];
        let answers =
            answers.map(|answer| QuestionnaireChoice::new(asks, name, answer).child(answer));
        let questions = Questionnaire::new(asks)
            .child(QuestionnaireProgress::new().child(format!("Question {} of {of}", at + 1)))
            .child(
                QuestionnaireItem::new(asks, name)
                    .title(QuestionnaireTitle::new().child(words))
                    .child(QuestionnaireChoices::new().children(answers)),
            )
            .child(
                QuestionnaireActions::new(asks)
                    .previous(questionnaire_previous(asks).label("Previous"))
                    .next(questionnaire_next(asks).label("Next"))
                    .submit(questionnaire_submit(asks).label("Submit")),
            );
        div()
            .w(rem(28.))
            .flex()
            .flex_col()
            .gap(rem(1.))
            .child(
                BubbleGroup::new()
                    .child(
                        Bubble::new()
                            .align(BubbleAlign::End)
                            .variant(BubbleVariant::Muted)
                            .content(BubbleContent::new().child("Make the caret glide.")),
                    )
                    .child(
                        Bubble::new()
                            .variant(BubbleVariant::Ghost)
                            .content(BubbleContent::new().child("It does now.")),
                    ),
            )
            .child(steps)
            .child(code)
            .child(AttachmentGroup::new("files").children(files))
            .child(questions)
            .into_any_element()
    }

    fn controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let turns = || {
            cx.listener(|this: &mut Self, on: &bool, _, cx| {
                this.on = *on;
                cx.notify();
            })
        };
        let radio = ["Files", "Actions", "Text"].iter().enumerate();
        let radio = radio.map(|(ix, name)| {
            RadioGroupItem::new(("radio", ix))
                .checked(self.tab == ix)
                .label(*name)
                .on_change(cx.listener(move |this, _, _, cx| {
                    this.tab = ix;
                    cx.notify();
                }))
        });
        div()
            .flex()
            .gap(rem(2.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(rem(0.75))
                    .child(
                        Checkbox::new("checkbox")
                            .checked(self.on)
                            .label("Wrap lines")
                            .description("Long lines go on below.")
                            .on_change(turns()),
                    )
                    .child(
                        Switch::new("switch")
                            .checked(self.on)
                            .label("Wrap lines")
                            .on_change(turns()),
                    )
                    .child(
                        Toggle::new("toggle")
                            .outline()
                            .pressed(self.on)
                            .icon_start(IconName::Check)
                            .child("Wrap lines")
                            .on_change(turns()),
                    ),
            )
            .child(RadioGroup::new("radio-group").children(radio))
            .child(
                ButtonGroup::new("button-group")
                    .child(Self::button("undo", "Undo"))
                    .child(Self::button("redo", "Redo")),
            )
            .into_any_element()
    }

    fn marks(cx: &App) -> AnyElement {
        let badges = [
            ("Default", BadgeVariant::Default),
            ("Secondary", BadgeVariant::Secondary),
            ("Outline", BadgeVariant::Outline),
            ("Destructive", BadgeVariant::Destructive),
        ];
        let initials =
            |words: &'static str| Avatar::new().fallback(AvatarFallback::new().child(words));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(rem(0.75))
            .children(badges.map(|(name, variant)| Badge::new().variant(variant).child(name)))
            .child(
                KbdGroup::new()
                    .child(Kbd::new().child("⌘"))
                    .child(Kbd::new().child("P")),
            )
            .child(Spinner::new())
            .child(initials("AB").badge(AvatarBadge::new()))
            .child(
                AvatarGroup::new()
                    .child(initials("CD"))
                    .child(initials("EF"))
                    .count(AvatarGroupCount::new().child("+3")),
            )
            .child(
                div()
                    .flex()
                    .text_color(colors(cx).muted_foreground)
                    .child("Read ")
                    .child(
                        Link::new("link")
                            .inline(true)
                            .href("https://ui.shadcn.com")
                            .child("the original"),
                    ),
            )
            .into_any_element()
    }

    fn surfaces() -> AnyElement {
        div()
            .w(rem(28.))
            .flex()
            .flex_col()
            .gap(rem(1.))
            .child(
                Alert::new("alert")
                    .icon(IconName::Info)
                    .title(AlertTitle::new().child("The branch moved"))
                    .description(AlertDescription::new().child("Pull before you push.")),
            )
            .child(
                Alert::new("alert-destructive")
                    .variant(AlertVariant::Destructive)
                    .icon(IconName::CircleAlert)
                    .title(AlertTitle::new().child("The push was refused")),
            )
            .child(
                Card::new()
                    .header(
                        CardHeader::new()
                            .title(CardTitle::new().child("Update"))
                            .description(CardDescription::new().child("Version 2 is ready.")),
                    )
                    .child(CardContent::new().child("It takes a minute."))
                    .footer(CardFooter::new().child(Self::button("later", "Later"))),
            )
            .child(
                Progress::new("progress")
                    .value(40.)
                    .label(ProgressLabel::new().child("Download")),
            )
            .child(Separator::new())
            .child(
                Empty::new().child(
                    EmptyHeader::new()
                        .child(EmptyMedia::new().icon(IconName::Search))
                        .child(EmptyTitle::new().child("Nothing found"))
                        .child(EmptyDescription::new().child("Try other words.")),
                ),
            )
            .into_any_element()
    }
}

/// What the charts show: a month, and how many came by each of two ways.
const CAME: [(&str, i32, i32); 6] = [
    ("January", 186, 80),
    ("February", 305, 200),
    ("March", 237, 120),
    ("April", 73, 190),
    ("May", 209, 130),
    ("June", 214, 140),
];

/// Days, slides and numbers.
impl Gallery {
    fn dates_and_charts(cx: &Context<Self>) -> Div {
        let month = Calendar::new("day")
            .caption_layout(CalendarCaption::Dropdown)
            .on_select(Self::says::<CalendarSelection>(cx));
        let away = Calendar::new("away")
            .mode(CalendarMode::Range)
            .number_of_months(2)
            .on_select(Self::says::<CalendarSelection>(cx));
        let slides = (1..=5).map(|ix| {
            let card = Card::new().child(
                CardContent::new()
                    .flex()
                    .justify_center()
                    .child(ix.to_string()),
            );
            CarouselItem::new().basis(0.5).child(card)
        });
        let slides = Carousel::new("slides")
            .w(rem(20.))
            .mx(rem(3.))
            .child(CarouselContent::new().children(slides))
            .child(CarouselPrevious::new())
            .child(CarouselNext::new());

        let rows = || {
            CAME.into_iter()
                .zip(1..)
                .map(|((month, desktop, mobile), color)| {
                    ChartRow::new()
                        .with("month", month)
                        .with("desktop", desktop)
                        .with("mobile", mobile)
                        .fill(ChartColor::Chart(color))
                })
        };
        let named =
            |name: &'static str, color| ChartEntry::new(name).color(ChartColor::Chart(color));
        let contained = |id: &'static str, chart: AnyElement| {
            let config = ChartConfig::new()
                .with("desktop", named("Desktop", 1))
                .with("mobile", named("Mobile", 2));
            ChartContainer::new(id, config)
                .aria_label("Visitors by month")
                .w(rem(22.))
                .child(chart)
        };
        let plot = || {
            CartesianChart::new(rows())
                .grid(CartesianGrid::new().vertical(false))
                .x_axis(
                    ChartAxis::of("month")
                        .tick_line(false)
                        .axis_line(false)
                        .tick_margin(8.),
                )
                .tooltip(ChartTooltip::new())
                .legend(ChartLegend::new())
        };
        let area = |key: &'static str| {
            Area::new(key)
                .curve(ChartCurve::Natural)
                .fill_opacity(0.4)
                .stack("all")
        };
        let said = || ChartTooltip::new().content(ChartTooltipContent::new().hide_label());
        let ring = Pie::new(rows(), "desktop")
            .name_key("month")
            .inner_radius(50.)
            .middle(
                ChartWords::new("1,224")
                    .color(ChartColor::Foreground)
                    .size(rem(1.5)),
            );
        let net = RadarChart::new(rows())
            .grid(PolarGrid::new())
            .angle_axis(PolarAngleAxis::of("month"))
            .radar(Radar::new("desktop").fill_opacity(0.6))
            .tooltip(ChartTooltip::new());
        let rings = RadialBarChart::new(rows())
            .name_key("month")
            .inner_radius(25.)
            .outer_radius(90.)
            .bar(RadialBar::new("mobile").background())
            .tooltip(said());
        let charts = [
            contained(
                "areas",
                plot()
                    .area(area("mobile"))
                    .area(area("desktop"))
                    .into_any_element(),
            ),
            contained(
                "bars",
                plot()
                    .bar(Bar::new("desktop").radius(4.))
                    .bar(Bar::new("mobile").radius(4.))
                    .into_any_element(),
            ),
            contained(
                "pie",
                PieChart::new().pie(ring).tooltip(said()).into_any_element(),
            ),
            contained("radar", net.into_any_element()),
            contained("rings", rings.into_any_element()),
        ];
        let row = || div().flex().flex_wrap().items_start().gap(rem(1.));
        div()
            .flex()
            .flex_col()
            .gap(rem(1.))
            .child(row().child(month).child(away))
            .child(slides)
            .child(row().children(charts))
    }
}

/// The parts that Glint itself has no place for yet.
impl Gallery {
    /// Says in the window what a part has said.
    fn says<T: std::fmt::Debug + 'static>(
        cx: &Context<Self>,
    ) -> impl Fn(&T, &mut Window, &mut App) + 'static {
        cx.listener(|this, what: &T, _, cx| {
            this.said = format!("{what:?}").into();
            cx.notify();
        })
    }

    fn small_parts(cx: &Context<Self>) -> Div {
        let answer = |value: &'static str, words: &'static str, more: &'static str| {
            AccordionItem::new(value)
                .trigger(AccordionTrigger::new().child(words))
                .content(AccordionContent::new().child(more))
        };
        let align = |value: &'static str, icon| {
            ToggleGroupItem::new(value)
                .icon(icon)
                .accessibility_label(value)
        };
        let page = |ix: usize| {
            PaginationItem::new().child(
                PaginationLink::new(("page", ix))
                    .active(ix == 2)
                    .label(ix.to_string()),
            )
        };
        let words = |words: &'static str| {
            ResizablePanel::new()
                .flex()
                .items_center()
                .justify_center()
                .child(words)
        };
        let item = |name: &'static str, icon| {
            Item::new()
                .variant(ItemVariant::Outline)
                .child(ItemMedia::new().icon(icon))
                .child(
                    ItemContent::new()
                        .child(ItemTitle::new().child(name))
                        .child(
                            ItemDescription::new().child("More about it, in two lines at most."),
                        ),
                )
                .child(ItemActions::new().child(Self::button(name, "Open")))
        };
        div()
            .flex()
            .flex_wrap()
            .gap(rem(2.))
            .child(
                Accordion::new("accordion")
                    .w(rem(20.))
                    .default_value(["what"])
                    .child(answer("what", "What is it?", "A kit of parts."))
                    .child(answer("whose", "Whose is it?", "Glint's own.")),
            )
            .child(
                ItemGroup::new()
                    .w(rem(24.))
                    .child(item("Notifications", IconName::Bell))
                    .child(item("Files", IconName::File)),
            )
            .child(
                div()
                    .w(rem(20.))
                    .flex()
                    .flex_col()
                    .gap(rem(1.5))
                    .child(
                        ToggleGroup::new("align")
                            .variant(ToggleVariant::Outline)
                            .spacing(0.)
                            .default_value(["Copy"])
                            .child(align("Copy", IconName::Copy))
                            .child(align("File", IconName::File))
                            .child(align("Search", IconName::Search)),
                    )
                    .child(
                        Slider::new("one")
                            .default_value(40.)
                            .on_change(Self::says(cx)),
                    )
                    .child(
                        Slider::new("two")
                            .default_value((20., 70.))
                            .on_change(Self::says(cx)),
                    )
                    .child(
                        InputOtp::new("code")
                            .max_length(6)
                            .child(InputOtpGroup::new().children((0..3).map(InputOtpSlot::new)))
                            .child(InputOtpSeparator::new())
                            .child(InputOtpGroup::new().children((3..6).map(InputOtpSlot::new)))
                            .on_complete(Self::says(cx)),
                    )
                    .child(
                        div().flex().child(
                            NativeSelect::new("status")
                                .option(NativeSelectOption::new("todo", "To do"))
                                .option(NativeSelectOption::new("done", "Done"))
                                .on_change(Self::says(cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .w(rem(24.))
                    .h(rem(8.))
                    .border_1()
                    .border_color(colors(cx).border)
                    .child(
                        ResizablePanelGroup::new("split")
                            .panel(
                                words("List")
                                    .default_size(relative(0.3))
                                    .min_size(relative(0.2)),
                            )
                            .handle(ResizableHandle::new().with_handle(true))
                            .panel(words("Text").min_size(relative(0.2)))
                            .on_resize(Self::says(cx)),
                    ),
            )
            .child(
                Pagination::new().w(rem(24.)).child(
                    PaginationContent::new()
                        .child(PaginationItem::new().child(PaginationPrevious::new("previous")))
                        .children((1..4).map(page))
                        .child(PaginationItem::new().child(PaginationEllipsis::new()))
                        .child(PaginationItem::new().child(PaginationNext::new("next"))),
                ),
            )
            .child(
                div()
                    .flex()
                    .gap(rem(1.))
                    .child(Skeleton::new().size(rem(2.5)).rounded_full())
                    .child(
                        AspectRatio::new(16. / 9.)
                            .w(rem(10.))
                            .child(Skeleton::new().size_full()),
                    ),
            )
    }
}

/// What a sidebar leads to.
const PLACES: [(&str, IconName, Option<&str>); 3] = [
    ("Search", IconName::Search, None),
    ("Files", IconName::File, Some("12")),
    ("Info", IconName::Info, None),
];

/// What the comboboxes find.
fn fruit(id: &'static str) -> Combobox {
    let names = ["Apple", "Banana", "Blackberry", "Orange", "Pear"];
    Combobox::new(id)
        .placeholder("Fruit")
        .empty("No fruit found")
        .options(names.map(ComboboxOption::new))
}

impl Gallery {
    fn panels(cx: &mut Context<Self>) -> Div {
        let gallery = cx.entity();
        let menu = |name: &'static str| {
            let gallery = gallery.clone();
            MenubarMenu::new(name, move |menu, window, cx| {
                Self::fill(menu, &gallery, window, cx)
            })
        };
        let place = |name: &'static str, width: f32, links: &'static [&'static str]| {
            NavigationMenuItem::new(name)
                .trigger(NavigationMenuTrigger::new().child(name))
                .content(move |_, _| {
                    NavigationMenuContent::new().w(rem(width)).children(
                        links
                            .iter()
                            .map(|link| NavigationMenuLink::new(*link).child(*link)),
                    )
                })
        };
        let row = || div().flex().flex_wrap().items_center().gap(rem(1.));
        row()
            .flex_col()
            .items_start()
            .child(
                row()
                    .child(
                        fruit("one")
                            .w(rem(14.))
                            .show_clear(true)
                            .on_value_change(Self::hears(cx)),
                    )
                    .child(
                        fruit("many")
                            .w(rem(18.))
                            .multiple(true)
                            .chips()
                            .default_value(["Apple", "Pear"])
                            .on_value_change(Self::hears(cx)),
                    )
                    .child(
                        fruit("button")
                            .trigger(Self::button("fruit", "").w(rem(10.)))
                            .search_placeholder("Search")
                            .on_value_change(Self::hears(cx)),
                    ),
            )
            .child(
                row()
                    .child(
                        Menubar::new("bar")
                            .menu(menu("File"))
                            .menu(menu("Edit"))
                            .menu(menu("View").disabled(true))
                            .menu(menu("Help")),
                    )
                    .child(
                        NavigationMenu::new("places").list(
                            NavigationMenuList::new()
                                .item(place("Start", 16., &["Introduction", "Installation"]))
                                .item(place("Parts", 24., &["Button", "Card", "Dialog", "Table"]))
                                .item(
                                    NavigationMenuItem::new("docs").link(
                                        NavigationMenuLink::new("docs")
                                            .trigger_style()
                                            .child("Docs"),
                                    ),
                                ),
                        ),
                    ),
            )
            .child(
                row()
                    .children(
                        [("Top", SheetSide::Top), ("Right", SheetSide::Right)]
                            .into_iter()
                            .chain([("Bottom", SheetSide::Bottom), ("Left", SheetSide::Left)])
                            .map(|(name, side)| Self::sheet(name, side)),
                    )
                    .children(
                        [("Up", DrawerDirection::Up), ("Down", DrawerDirection::Down)]
                            .into_iter()
                            .map(|(name, direction)| Self::drawer(name, direction)),
                    )
                    .child(Self::button("sonner", "Sonner").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.toasts += 1;
                            let id = this.toasts;
                            let toast = sonner::toast("The file is saved")
                                .description("Pull it away with the mouse")
                                .kind(ToastType::Success)
                                .action(|_, cx| sonner::action("undo", cx).child("Undo"));
                            this.sonner
                                .update(cx, |sonner, cx| sonner.show(id, toast, cx));
                        },
                    ))),
            )
            .child(Self::sidebar())
    }

    /// Says what was chosen of many.
    fn hears(cx: &Context<Self>) -> impl Fn(&[SharedString], &mut Window, &mut App) + 'static {
        let gallery = cx.entity().downgrade();
        move |values, _, cx| {
            let said = values.join(", ");
            gallery.update(cx, |gallery, cx| gallery.say(said, cx)).ok();
        }
    }

    fn sheet(name: &'static str, side: SheetSide) -> Sheet {
        Sheet::new(name)
            .trigger(SheetTrigger::new(Self::button(name, name)))
            .content(
                SheetContent::new()
                    .side(side)
                    .child(
                        SheetHeader::new()
                            .child(SheetTitle::new().child("A sheet"))
                            .child(
                                SheetDescription::new().child("Esc, a press beside it or its ×"),
                            ),
                    )
                    .child(
                        SheetFooter::new()
                            .child(SheetClose::new(Button::new("done").child("Done"))),
                    ),
            )
    }

    fn drawer(name: &'static str, direction: DrawerDirection) -> Drawer {
        Drawer::new(name)
            .swipe_direction(direction)
            .show_swipe_handle(true)
            .trigger(DrawerTrigger::new(Self::button(name, name)))
            .content(
                DrawerContent::new()
                    .child(
                        DrawerHeader::new()
                            .child(DrawerTitle::new().child("A drawer"))
                            .child(
                                DrawerDescription::new().child("Drag it back where it came from"),
                            ),
                    )
                    .child(div().h(rem(8.)))
                    .child(
                        DrawerFooter::new()
                            .child(DrawerClose::new(Button::new("done").child("Done"))),
                    ),
            )
    }

    fn sidebar() -> Div {
        let rows = PLACES.map(|(name, icon, count)| {
            SidebarMenuItem::new()
                .button(
                    SidebarMenuButton::new(name)
                        .icon(icon)
                        .label(name)
                        .tooltip(name)
                        .active(name == "Files"),
                )
                .when_some(count, |row, count| {
                    row.badge(SidebarMenuBadge::new().child(count))
                })
        });
        div().w_full().h(rem(20.)).child(
            SidebarProvider::new("page")
                .sidebar(
                    Sidebar::new("sidebar")
                        .collapsible(SidebarCollapsible::Icon)
                        .rail(SidebarRail::new())
                        .child(
                            SidebarContent::new().child(
                                SidebarGroup::new()
                                    .child(SidebarGroupLabel::new().child("Places"))
                                    .child(SidebarMenu::new().children(rows)),
                            ),
                        )
                        .child(
                            SidebarFooter::new().child(
                                SidebarMenu::new().child(
                                    SidebarMenuItem::new().button(
                                        SidebarMenuButton::new("copy")
                                            .icon(IconName::Copy)
                                            .label("Copy"),
                                    ),
                                ),
                            ),
                        ),
                )
                .child(
                    SidebarInset::new().child(div().flex().child(SidebarTrigger::new("toggle"))),
                ),
        )
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Self::button("look", if self.dark { "Light" } else { "Dark" }).on_click(
            cx.listener(|this, _, _, cx| {
                this.dark = !this.dark;
                let theme = if this.dark {
                    Theme::dark()
                } else {
                    Theme::light()
                };
                glint_theme::set_theme(theme, cx);
            }),
        );
        let menus = Self::menus(cx);
        let command = self.command(cx);
        let raised = self.tabs(TabsVariant::Default, "raised", cx);
        let lined = self.tabs(TabsVariant::Line, "lined", cx);
        let dialogs = self.dialogs(cx);
        let toasts = Self::toasts(cx);
        let controls = self.controls(cx);
        let fields = self.fields(cx);
        let chat = self.chat(cx);
        let marks = Self::marks(cx);
        let panels = Self::panels(cx);
        let page = page(window, cx)
            .id("page")
            .overflow_y_scroll()
            .p(rem(2.))
            .flex()
            .flex_col()
            .gap(rem(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rem(1.))
                    .child(look)
                    .child(self.said.clone()),
            )
            .child(Self::section("dropdown-menu, context-menu", menus, cx))
            .child(Self::section("command", command, cx))
            .child(Self::section("tabs", raised, cx))
            .child(Self::section("tabs, line", lined, cx))
            .child(Self::section("button", Self::buttons(), cx))
            .child(Self::section(
                "checkbox, switch, toggle, radio-group, button-group",
                controls,
                cx,
            ))
            .child(Self::section(
                "field, label, input, input-group, textarea, select",
                fields,
                cx,
            ))
            .child(Self::section(
                "badge, kbd, spinner, avatar, link",
                marks,
                cx,
            ))
            .child(Self::section(
                "alert, card, progress, separator, empty",
                Self::surfaces(),
                cx,
            ))
            .child(Self::section(
                "bubble, trace, code-block, attachment, questionnaire",
                chat,
                cx,
            ))
            .child(Self::section(
                "accordion, item, pagination, toggle-group, slider, input-otp, native-select, \
                 resizable, aspect-ratio, skeleton",
                Self::small_parts(cx),
                cx,
            ))
            .child(Self::section(
                "combobox, menubar, navigation-menu, sheet, drawer, sonner, sidebar",
                panels,
                cx,
            ))
            .child(Self::section(
                "calendar, carousel, chart",
                Self::dates_and_charts(cx),
                cx,
            ))
            .child(Self::section("dialog, alert-dialog", dialogs, cx))
            .child(Self::section("toast", toasts, cx))
            .child(Self::section(
                "tooltip, popover, hover-card",
                Self::pointed_at(),
                cx,
            ));
        div().relative().size_full().child(page).child(
            div()
                .absolute()
                .top(rem(1.))
                .right(rem(1.))
                .child(self.toaster.clone())
                .child(self.sonner.clone()),
        )
    }
}

fn open_window() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            if let Err(error) = init(cx) {
                eprintln!("{error}");
                cx.quit();
                return;
            }
            let room: Bounds<Pixels> = Bounds::centered(None, size(px(760.), px(960.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(room)),
                ..Default::default()
            };
            let opening = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Gallery::new(window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(error) = opening.await {
                    eprintln!("cannot open a window: {error}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });
}
